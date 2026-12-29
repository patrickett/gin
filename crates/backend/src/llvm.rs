//! LLVM, called through its C interface: `mlir-sys` links the libraries but declares only MLIR's
//! functions. Everything unsafe in this crate is here.
#![allow(unsafe_code)]

use crate::Profile;
use melior::Context as MlirContext;
use melior::ir::Module as MlirModule;
use std::cell::RefCell;
use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::path::Path;
use std::ptr::{NonNull, null, null_mut};
use std::sync::Once;

type Raw = *mut c_void;

/// `MlirOperation`, passed by value.
#[repr(C)]
struct RawOperation {
    ptr: Raw,
}

const OBJECT_FILE: c_uint = 1;
const RELOCATION_DEFAULT: c_uint = 0;
const CODE_MODEL_DEFAULT: c_uint = 0;
const SEVERITY_ERROR: c_uint = 0;

unsafe extern "C" {
    // MLIR offers these two in C only as part of registering every dialect there is.
    #[link_name = "_ZN4mlir33registerBuiltinDialectTranslationERNS_11MLIRContextE"]
    fn register_builtin_translation(context: Raw);
    #[link_name = "_ZN4mlir30registerLLVMDialectTranslationERNS_11MLIRContextE"]
    fn register_llvm_translation(context: Raw);
    fn mlirTranslateModuleToLLVMIR(module: RawOperation, context: Raw) -> Raw;

    fn LLVMContextCreate() -> Raw;
    fn LLVMContextDispose(context: Raw);
    fn LLVMContextSetDiagnosticHandler(
        context: Raw,
        handler: unsafe extern "C" fn(Raw, Raw),
        data: Raw,
    );
    fn LLVMGetDiagInfoSeverity(info: Raw) -> c_uint;
    fn LLVMGetDiagInfoDescription(info: Raw) -> *mut c_char;
    fn LLVMDisposeModule(module: Raw);
    #[cfg(test)]
    fn LLVMPrintModuleToString(module: Raw) -> *mut c_char;
    fn LLVMSetTarget(module: Raw, triple: *const c_char);
    fn LLVMSetModuleDataLayout(module: Raw, layout: Raw);
    fn LLVMDisposeMessage(message: *mut c_char);
    fn LLVMParseCommandLineOptions(
        count: c_int,
        arguments: *const *const c_char,
        overview: *const c_char,
    );

    fn LLVMGetDefaultTargetTriple() -> *mut c_char;
    fn LLVMGetTargetFromTriple(
        triple: *const c_char,
        target: *mut Raw,
        error: *mut *mut c_char,
    ) -> c_int;
    fn LLVMCreateTargetMachine(
        target: Raw,
        triple: *const c_char,
        cpu: *const c_char,
        features: *const c_char,
        level: c_uint,
        relocation: c_uint,
        code_model: c_uint,
    ) -> Raw;
    fn LLVMDisposeTargetMachine(machine: Raw);
    fn LLVMCreateTargetDataLayout(machine: Raw) -> Raw;
    fn LLVMDisposeTargetData(layout: Raw);
    fn LLVMTargetMachineEmitToFile(
        machine: Raw,
        module: Raw,
        path: *const c_char,
        kind: c_uint,
        error: *mut *mut c_char,
    ) -> c_int;

    fn LLVMCreatePassBuilderOptions() -> Raw;
    fn LLVMDisposePassBuilderOptions(options: Raw);
    fn LLVMRunPasses(module: Raw, passes: *const c_char, machine: Raw, options: Raw) -> Raw;
    fn LLVMGetErrorMessage(error: Raw) -> *mut c_char;
    fn LLVMDisposeErrorMessage(message: *mut c_char);

    fn LLVMInitializeAArch64TargetInfo();
    fn LLVMInitializeAArch64Target();
    fn LLVMInitializeAArch64TargetMC();
    fn LLVMInitializeAArch64AsmPrinter();
    fn LLVMInitializeX86TargetInfo();
    fn LLVMInitializeX86Target();
    fn LLVMInitializeX86TargetMC();
    fn LLVMInitializeX86AsmPrinter();
}

/// Takes a message LLVM made, which may be none.
fn message(text: *mut c_char) -> String {
    if text.is_null() {
        return String::new();
    }
    let message = unsafe { CStr::from_ptr(text) }
        .to_string_lossy()
        .into_owned();
    unsafe { LLVMDisposeMessage(text) };
    message
}

/// A module in LLVM's own form, in a context no other module shares.
pub(crate) struct LlvmModule {
    context: NonNull<c_void>,
    module: Raw,
    /// What LLVM reports of this module. Boxed: LLVM keeps its address.
    errors: Box<RefCell<Vec<String>>>,
}

// SAFETY: the context is this module's alone, so whichever thread holds the module is the only
// one that reaches either, and LLVM ties neither to the thread that made it.
unsafe impl Send for LlvmModule {}

impl Drop for LlvmModule {
    fn drop(&mut self) {
        unsafe {
            if !self.module.is_null() {
                LLVMDisposeModule(self.module);
            }
            LLVMContextDispose(self.context.as_ptr());
        }
    }
}

/// Without a handler of its own a context prints an error and ends the process.
unsafe extern "C" fn keep_error(info: Raw, errors: Raw) {
    unsafe {
        let description = message(LLVMGetDiagInfoDescription(info));
        if LLVMGetDiagInfoSeverity(info) == SEVERITY_ERROR {
            let errors = &*errors.cast::<RefCell<Vec<String>>>();
            errors.borrow_mut().push(description);
        }
    }
}

/// Lets modules of `context` be translated (`LlvmModule::translate`).
pub(crate) fn register_translations(context: &MlirContext) {
    let context = context.to_raw().ptr;
    unsafe {
        register_builtin_translation(context);
        register_llvm_translation(context);
    }
}

impl LlvmModule {
    /// `module` holds only what the `llvm` dialect can say.
    pub(crate) fn translate(mlir: &MlirContext, module: &MlirModule) -> Result<Self, String> {
        let reported = RefCell::new(Vec::new());
        let handler = mlir.attach_diagnostic_handler(|diagnostic| {
            reported.borrow_mut().push(diagnostic.to_string());
            true
        });
        let context = NonNull::new(unsafe { LLVMContextCreate() }).expect("LLVM makes a context");
        let mut translated = Self {
            context,
            module: null_mut(),
            errors: Box::default(),
        };
        let operation = RawOperation {
            ptr: module.as_operation().to_raw().ptr,
        };
        unsafe {
            LLVMContextSetDiagnosticHandler(
                context.as_ptr(),
                keep_error,
                std::ptr::from_ref(&*translated.errors).cast_mut().cast(),
            );
            translated.module = mlirTranslateModuleToLLVMIR(operation, context.as_ptr());
        }
        mlir.detach_diagnostic_handler(handler);
        if translated.module.is_null() {
            let mut reported = reported.into_inner();
            reported.append(&mut translated.errors.borrow_mut());
            return Err(reported.join("\n"));
        }
        Ok(translated)
    }

    fn reported(&self) -> Result<(), String> {
        let errors = self.errors.take();
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("\n"))
        }
    }

    /// Optimize for `machine`, as `opt -passes=default<O2>` does.
    pub(crate) fn optimize(&mut self, machine: &TargetMachine) -> Result<(), String> {
        machine.describe(self);
        let error = unsafe {
            let options = LLVMCreatePassBuilderOptions();
            let error = LLVMRunPasses(
                self.module,
                c"default<O2>".as_ptr(),
                machine.machine.as_ptr(),
                options,
            );
            LLVMDisposePassBuilderOptions(options);
            error
        };
        if error.is_null() {
            return self.reported();
        }
        unsafe {
            let text = LLVMGetErrorMessage(error);
            let message = CStr::from_ptr(text).to_string_lossy().into_owned();
            LLVMDisposeErrorMessage(text);
            Err(message)
        }
    }

    /// Making machine code changes the module, so it is given up.
    pub(crate) fn write_object(self, machine: &TargetMachine, path: &Path) -> Result<(), String> {
        machine.describe(&self);
        let path = c_string(path.to_str().ok_or("the path is not UTF-8")?)?;
        let mut error = null_mut();
        let failed = unsafe {
            LLVMTargetMachineEmitToFile(
                machine.machine.as_ptr(),
                self.module,
                path.as_ptr(),
                OBJECT_FILE,
                &raw mut error,
            )
        };
        let error = message(error);
        if failed != 0 {
            return Err(error);
        }
        self.reported()
    }

    #[cfg(test)]
    pub(crate) fn text(&self) -> String {
        message(unsafe { LLVMPrintModuleToString(self.module) })
    }
}

fn c_string(text: &str) -> Result<CString, String> {
    CString::new(text).map_err(|_| format!("{text:?} holds a zero byte"))
}

/// What machine code is made for. Each thread makes its own.
pub(crate) struct TargetMachine {
    machine: NonNull<c_void>,
    triple: CString,
}

impl Drop for TargetMachine {
    fn drop(&mut self) {
        unsafe { LLVMDisposeTargetMachine(self.machine.as_ptr()) };
    }
}

impl TargetMachine {
    pub(crate) fn new(triple: &str, profile: Profile) -> Result<Self, String> {
        set_options();
        set_up_architecture(triple)?;
        let triple = c_string(triple)?;
        let mut target = null_mut();
        let mut error = null_mut();
        let unknown = unsafe {
            LLVMGetTargetFromTriple(triple.as_ptr(), &raw mut target, &raw mut error) != 0
        };
        let error = message(error);
        if unknown {
            return Err(error);
        }
        // LLVM numbers its levels: 0 optimizes nothing, 2 is `-O2`.
        let level = match profile {
            Profile::Debug => 0,
            Profile::Release => 2,
        };
        let machine = unsafe {
            LLVMCreateTargetMachine(
                target,
                triple.as_ptr(),
                c"".as_ptr(),
                c"".as_ptr(),
                level,
                RELOCATION_DEFAULT,
                CODE_MODEL_DEFAULT,
            )
        };
        let machine = NonNull::new(machine)
            .ok_or_else(|| format!("LLVM makes no code for {}", triple.to_string_lossy()))?;
        Ok(Self { machine, triple })
    }

    /// Tell `module` what it is compiled for: its passes ask it, not the machine.
    fn describe(&self, module: &LlvmModule) {
        unsafe {
            LLVMSetTarget(module.module, self.triple.as_ptr());
            let layout = LLVMCreateTargetDataLayout(self.machine.as_ptr());
            LLVMSetModuleDataLayout(module.module, layout);
            LLVMDisposeTargetData(layout);
        }
    }
}

/// The options LLVM takes only as a command line, once for the whole process.
fn set_options() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let arguments = [
            c"ginc",
            // GlobalISel and its fallback disagree on stack slots for byte-array arguments.
            c"--global-isel=false",
            c"--expand-div-rem-bits=64",
        ]
        .map(CStr::as_ptr);
        unsafe {
            LLVMParseCommandLineOptions(arguments.len() as c_int, arguments.as_ptr(), null());
        }
    });
}

/// Set up the code generator for the architecture `triple` names, the first time it is asked for.
fn set_up_architecture(triple: &str) -> Result<(), String> {
    static AARCH64: Once = Once::new();
    static X86_64: Once = Once::new();
    match triple.split('-').next() {
        Some("aarch64" | "arm64") => AARCH64.call_once(|| unsafe {
            LLVMInitializeAArch64TargetInfo();
            LLVMInitializeAArch64Target();
            LLVMInitializeAArch64TargetMC();
            LLVMInitializeAArch64AsmPrinter();
        }),
        Some("x86_64") => X86_64.call_once(|| unsafe {
            LLVMInitializeX86TargetInfo();
            LLVMInitializeX86Target();
            LLVMInitializeX86TargetMC();
            LLVMInitializeX86AsmPrinter();
        }),
        _ => {
            return Err(format!(
                "no code is made for '{triple}': Gin builds for aarch64 and x86_64"
            ));
        }
    }
    Ok(())
}

/// This machine, with the version of the operating system it runs.
pub(crate) fn host_triple() -> String {
    message(unsafe { LLVMGetDefaultTargetTriple() })
}
