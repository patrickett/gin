use diagnostic::Diagnostic;
use diagnostic::code::CodegenCode;
use melior::{
    Context,
    dialect::DialectHandle,
    ir::{
        Module,
        operation::{OperationLike, OperationMutLike, WalkOrder, WalkResult},
    },
    pass,
};
use std::cell::OnceCell;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use strum::Display;

// AArch64 GlobalISel and its fallback disagree on stack slots for byte-array arguments.

/// Build profile for optimization levels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Display)]
pub enum Profile {
    #[default]
    #[strum(to_string = "debug")]
    Debug,
    #[strum(to_string = "release")]
    Release,
}

pub(crate) fn codegen_internal(message: impl Into<String>) -> Diagnostic {
    // codegen-internal
    Diagnostic::new(CodegenCode::Internal, message.into())
        .with_help("an internal compiler error occurred")
        .at_span(diagnostic::Span::new(0, 0))
}

fn run_tool(
    command: &mut Command,
    input: Option<&[u8]>,
    spawn_label: &str,
    status_message: impl FnOnce(&std::process::Output) -> String,
    symptoms: &mut Vec<Diagnostic>,
) -> Option<std::process::Output> {
    let result = match input {
        Some(input) => crate::process::run_with_input(command, input),
        None => command.output(),
    };
    let output = match result {
        Ok(output) => output,
        Err(error) => {
            symptoms.push(codegen_internal(format!("{spawn_label}: {error}")));
            return None;
        }
    };
    if output.status.success() {
        return Some(output);
    }
    symptoms.push(codegen_internal(status_message(&output)));
    None
}

impl Profile {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Debug => "debug",
            Self::Release => "release",
        }
    }
}

impl std::str::FromStr for Profile {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "debug" => Ok(Self::Debug),
            "release" => Ok(Self::Release),
            _ => Err(format!(
                "unknown build profile '{s}', expected 'debug' or 'release'"
            )),
        }
    }
}

/// A native compiler that owns an MLIR context and manages the compilation pipeline.
pub struct NativeCompiler {
    context: Context,
    mlir_translate: OnceCell<PathBuf>,
}

/// Backend timings for the MLIR->object pipeline.
#[derive(Default, Debug, Clone, Copy)]
pub struct NativeCodegenTimings {
    pub optimization: std::time::Duration,
    pub lowering: std::time::Duration,
    pub object_emission: std::time::Duration,
}

impl Default for NativeCompiler {
    fn default() -> Self {
        Self {
            context: Self::create_context(),
            mlir_translate: OnceCell::new(),
        }
    }
}

/// The purity attributes (`nounwind`, `memory(none)`, `willreturn`) ride on each `func.func` as
/// `llvm.passthrough`, the only way to hand LLVM a function attribute MLIR has no field for.
/// They let LLVM drop, hoist and merge calls and inline across modules. MLIR 22 keeps the
/// attribute's `llvm.` prefix when it converts the function to an `llvm.func`, which reads only
/// `passthrough`, so without this rename LLVM never sees them. It renames the attribute on the
/// functions themselves: the printed module holds other text too, such as a literal's bytes.
fn rename_passthrough(module: &mut Module) {
    module
        .as_operation_mut()
        .walk_mut(WalkOrder::PreOrder, |mut operation| {
            if operation.name().as_string_ref().as_str() == Ok("llvm.func")
                && let Ok(attribute) = operation.attribute("llvm.passthrough")
            {
                operation.set_attribute("passthrough", attribute);
                let _ = operation.remove_attribute("llvm.passthrough");
            }
            WalkResult::Advance
        });
}

impl NativeCompiler {
    /// Compile MLIR text (already verified by the caller) to a native object file.
    ///
    /// Each call is independent, so modules lowered separately can be emitted separately
    /// and joined by [`Self::link_executables`].
    pub fn native_from_mlir_text(
        &self,
        text: &str,
        obj_path: &Path,
        profile: Profile,
        target: Option<&str>,
    ) -> (bool, Vec<Diagnostic>) {
        self.native_from_mlir_text_with(text, obj_path, profile, false, target)
    }

    /// As [`Self::native_from_mlir_text`]; `fast` skips the MLIR optimization pipeline and
    /// compiles the LLVM IR with `-O0`, whatever the profile.
    pub fn native_from_mlir_text_with(
        &self,
        text: &str,
        obj_path: &Path,
        profile: Profile,
        fast: bool,
        target: Option<&str>,
    ) -> (bool, Vec<Diagnostic>) {
        let Some(module) = Module::parse(&self.context, text) else {
            return (
                false,
                vec![codegen_internal(
                    "Failed to parse MLIR text for native emission",
                )],
            );
        };
        let (ok, symptoms, _) = self
            .native_from_module_with_timings_for_target(&module, obj_path, profile, fast, target);
        (ok, symptoms)
    }

    /// Compile a pre-built MLIR `Module` to a native object file and return phase timings.
    pub fn native_from_module_with_timings_for_target(
        &self,
        module: &Module,
        obj_path: &Path,
        profile: Profile,
        fast: bool,
        target: Option<&str>,
    ) -> (bool, Vec<Diagnostic>, NativeCodegenTimings) {
        let _profile = compiler_profile::span(compiler_profile::Phase::NativeEmission);
        let mut symptoms = Vec::new();
        let mut timings = NativeCodegenTimings::default();
        let Some(lowered_mlir) =
            self.prepare_module(module, profile, fast, &mut symptoms, &mut timings)
        else {
            return (false, symptoms, timings);
        };
        let lowering_profile = compiler_profile::span(compiler_profile::Phase::LlvmLowering);
        let start = std::time::Instant::now();
        let Some(llvm_ir) = self.mlir_to_llvm_ir(&lowered_mlir, None, &mut symptoms) else {
            timings.lowering += start.elapsed();
            return (false, symptoms, timings);
        };
        timings.lowering += start.elapsed();
        drop(lowering_profile);

        let _emission_profile = compiler_profile::span(compiler_profile::Phase::ObjectEmission);
        let start = std::time::Instant::now();
        let ok = Self::compile_llvm_ir_to_object(
            &llvm_ir,
            obj_path,
            profile,
            fast,
            target,
            &mut symptoms,
        );
        timings.object_emission = start.elapsed();
        (ok, symptoms, timings)
    }

    pub(crate) fn prepare_mlir_text(
        &self,
        text: &str,
        profile: Profile,
        fast: bool,
        symptoms: &mut Vec<Diagnostic>,
    ) -> Option<String> {
        let Some(module) = Module::parse(&self.context, text) else {
            symptoms.push(codegen_internal(
                "Failed to parse MLIR text for native emission",
            ));
            return None;
        };
        self.prepare_module(
            &module,
            profile,
            fast,
            symptoms,
            &mut NativeCodegenTimings::default(),
        )
    }

    fn prepare_module(
        &self,
        module: &Module,
        profile: Profile,
        fast: bool,
        symptoms: &mut Vec<Diagnostic>,
        timings: &mut NativeCodegenTimings,
    ) -> Option<String> {
        let mut fixed_module = match self.reparse_for_backend(module) {
            Ok(module) => module,
            Err(diagnostic) => {
                symptoms.push(*diagnostic);
                return None;
            }
        };

        let optimization_profile =
            compiler_profile::span(compiler_profile::Phase::MlirOptimization);
        let start = std::time::Instant::now();
        if !self.optimize(&mut fixed_module, profile, fast, symptoms) {
            timings.optimization = start.elapsed();
            return None;
        }
        timings.optimization = start.elapsed();
        drop(optimization_profile);

        let lowering_profile = compiler_profile::span(compiler_profile::Phase::LlvmLowering);
        let start = std::time::Instant::now();
        if !self.lower_to_llvm(&mut fixed_module, symptoms) {
            timings.lowering = start.elapsed();
            return None;
        }
        timings.lowering = start.elapsed();

        let start = std::time::Instant::now();
        rename_passthrough(&mut fixed_module);
        let text = fixed_module.as_operation().to_string();
        timings.lowering += start.elapsed();
        drop(lowering_profile);
        Some(text)
    }

    /// Run MLIR optimization passes appropriate for the build profile.
    ///
    /// Release: canonicalize (constant folding, dead code) + CSE (common subexpression elimination).
    /// Debug: no-op.
    fn optimize(
        &self,
        module: &mut Module,
        profile: Profile,
        fast: bool,
        symptoms: &mut Vec<Diagnostic>,
    ) -> bool {
        if !matches!(profile, Profile::Release) || fast {
            return true;
        }

        let pm = pass::PassManager::new(&self.context);
        pm.add_pass(pass::transform::create_canonicalizer());
        pm.add_pass(pass::transform::create_cse());

        match pm.run(module) {
            Ok(()) => true,
            Err(e) => {
                symptoms.push(codegen_internal(format!("Optimization pass failed: {e}")));
                false
            }
        }
    }

    /// Lower a module in-place: SCF → CF, then everything → LLVM.
    pub(crate) fn lower_to_llvm(
        &self,
        module: &mut Module,
        symptoms: &mut Vec<Diagnostic>,
    ) -> bool {
        let pm = pass::PassManager::new(&self.context);

        // SCF (structured control flow) must be lowered to CF first
        pm.add_pass(pass::conversion::create_scf_to_control_flow());
        // Then lower arith, cf and func to LLVM
        pm.add_pass(pass::conversion::create_arith_to_llvm());
        pm.add_pass(pass::conversion::create_control_flow_to_llvm());
        pm.add_pass(pass::conversion::create_func_to_llvm());
        // Clean up any unrealized casts left over
        pm.add_pass(pass::conversion::create_reconcile_unrealized_casts());

        match pm.run(module) {
            Ok(()) => true,
            Err(e) => {
                symptoms.push(codegen_internal(format!("MLIR pass pipeline failed: {e}")));
                false
            }
        }
    }

    pub(crate) fn reparse_for_backend<'a>(
        &'a self,
        module: &Module,
    ) -> Result<Module<'a>, Box<Diagnostic>> {
        crate::stack::verify_stack_storage(module).map_err(Box::new)?;
        let mlir_text = module.as_operation().to_string();
        Module::parse(&self.context, &mlir_text).ok_or_else(|| {
            Box::new(codegen_internal(
                "Failed to re-parse MLIR module for backend",
            ))
        })
    }

    /// An MLIR context that knows the dialects the lowering writes and those they pass through.
    /// Every other dialect would be linked into the compiler and loaded for each context.
    pub fn create_context() -> Context {
        let context = Context::new();

        for dialect in [
            DialectHandle::arith(),
            DialectHandle::cf(),
            DialectHandle::func(),
            DialectHandle::llvm(),
            DialectHandle::scf(),
        ] {
            dialect.register_dialect(&context);
            dialect.load_dialect(&context);
        }

        context
    }

    /// Link an object file into an executable that starts at `main`.
    pub fn link_executable(
        obj_path: &Path,
        output: &Path,
        target: Option<&str>,
    ) -> (bool, Vec<Diagnostic>) {
        Self::link_executables(&[obj_path], output, None, target)
    }

    /// Link several object files, one per source module, into an executable with the system
    /// linker: no C compiler and no C runtime. A library the program needs, such as libSystem,
    /// which every Darwin program loads, is asked for by the objects that call into it. The program
    /// starts at `entry`, a symbol as Gin names it, or at the linker's own default, `main`. What nothing calls is left out, such as the encoders machine code is worked out
    /// with. The linker reads the architecture and platform from the objects.
    pub fn link_executables(
        objects: &[&Path],
        output: &Path,
        entry: Option<&str>,
        target: Option<&str>,
    ) -> (bool, Vec<Diagnostic>) {
        assert!(!objects.is_empty(), "linking needs at least one object");
        let mut symptoms = Vec::new();
        let triple = target.map_or_else(host_triple, str::to_owned);
        if !darwin(&triple) {
            symptoms.push(codegen_internal(format!(
                "linking for '{triple}' is not supported: only Darwin targets link today"
            )));
            return (false, symptoms);
        }
        let Some(sdk) = Self::darwin_sdk(&mut symptoms) else {
            return (false, symptoms);
        };
        // TODO(compiler-knowledge): ld, its Darwin flags, the SDK root and the Darwin-only check
        // are known to the compiler; link from Gin code instead, so ginc runs no linker itself.
        let mut command = Command::new("ld");
        command.arg("-syslibroot").arg(sdk);
        // TODO(compiler-knowledge): `#entry` reaches ld as `-e _<module>.<entry>`; let the
        // program's startup code name its own entry so the compiler need not know it.
        if let Some(entry) = entry {
            command.arg("-e").arg(format!("_{entry}"));
        }
        command
            .args(["-dead_strip", "-o"])
            .arg(output)
            .args(objects);
        let linked = run_tool(
            &mut command,
            None,
            "Failed to run linker 'ld'",
            |result| {
                format!(
                    "Linking failed (exit {}):\n{}",
                    result.status.code().unwrap_or(-1),
                    String::from_utf8_lossy(&result.stderr)
                )
            },
            &mut symptoms,
        );
        (linked.is_some(), symptoms)
    }

    /// Where the Darwin SDK is, asked of `xcrun` once: libSystem is found inside it.
    fn darwin_sdk(symptoms: &mut Vec<Diagnostic>) -> Option<&'static str> {
        static SDK: OnceLock<Option<String>> = OnceLock::new();
        let sdk = SDK.get_or_init(|| {
            let output = Command::new("xcrun").arg("--show-sdk-path").output().ok()?;
            output
                .status
                .success()
                .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        });
        if sdk.is_none() {
            symptoms.push(codegen_internal(
                "the Darwin SDK was not found: install the Xcode command line tools",
            ));
        }
        sdk.as_deref()
    }

    /// Find an LLVM/MLIR tool on PATH or in common Homebrew locations.
    pub(crate) fn find_tool(name: &str, symptoms: &mut Vec<Diagnostic>) -> Option<PathBuf> {
        // Looked up, not run: starting one of these tools takes longer than its work on a module.
        let path = std::env::var_os("PATH").unwrap_or_default();
        let homebrew = ["/opt/homebrew/opt/llvm/bin", "/usr/local/opt/llvm/bin"];
        let found = std::env::split_paths(&path)
            .chain(homebrew.map(PathBuf::from))
            .map(|directory| directory.join(name))
            .find(|tool| is_executable(tool));
        if let Some(tool) = found {
            return Some(tool);
        }

        symptoms.push(codegen_internal(format!(
            "'{name}' not found. Install LLVM or add it to PATH."
        )));
        None
    }

    /// Translate LLVM-dialect MLIR text to LLVM IR using `mlir-translate`.
    pub(crate) fn mlir_to_llvm_ir(
        &self,
        mlir_text: &str,
        split_marker: Option<&str>,
        symptoms: &mut Vec<Diagnostic>,
    ) -> Option<String> {
        let mlir_translate = match self.mlir_translate.get() {
            Some(tool) => tool,
            None => {
                let tool = Self::find_tool("mlir-translate", symptoms)?;
                self.mlir_translate.get_or_init(|| tool)
            }
        };

        let mut cmd = Command::new(mlir_translate);
        cmd.arg("--mlir-to-llvmir");
        if let Some(marker) = split_marker {
            cmd.arg(format!("--split-input-file={marker}"));
            cmd.arg(format!("--output-split-marker={marker}"));
        }
        let output = run_tool(
            &mut cmd,
            Some(mlir_text.as_bytes()),
            "mlir-translate failed",
            |output| {
                format!(
                    "mlir-translate failed (exit {}):\n{}",
                    output.status.code().unwrap_or(-1),
                    String::from_utf8_lossy(&output.stderr)
                )
            },
            symptoms,
        )?;

        match String::from_utf8(output.stdout) {
            Ok(s) => Some(s),
            Err(e) => {
                symptoms.push(codegen_internal(format!(
                    "mlir-translate output is not UTF-8: {e}"
                )));
                None
            }
        }
    }

    /// Compile LLVM IR text to an object file: `opt` optimizes it, unless optimizing is off, and
    /// `llc` makes machine code of it.
    pub(crate) fn compile_llvm_ir_to_object(
        llvm_ir: &str,
        obj_path: &Path,
        profile: Profile,
        fast: bool,
        target: Option<&str>,
        symptoms: &mut Vec<Diagnostic>,
    ) -> bool {
        static OPT: OnceLock<Option<PathBuf>> = OnceLock::new();
        static LLC: OnceLock<Option<PathBuf>> = OnceLock::new();
        let mut tool = |cell: &'static OnceLock<Option<PathBuf>>, name: &str| {
            let found = cell.get_or_init(|| Self::find_tool(name, &mut Vec::new()));
            if found.is_none() {
                Self::find_tool(name, symptoms);
            }
            found.as_deref()
        };
        let optimize = !fast && profile == Profile::Release;
        let (Some(opt), Some(llc)) = (tool(&OPT, "opt"), tool(&LLC, "llc")) else {
            return false;
        };
        let target = target.map(|target| object_triple(target, default_triple(llc)));
        let failed = |stage: &'static str| {
            move |result: &std::process::Output| {
                format!(
                    "{stage} for {} failed (exit {}):\n{}",
                    obj_path.display(),
                    result.status.code().unwrap_or(-1),
                    String::from_utf8_lossy(&result.stderr)
                )
            }
        };
        let optimized;
        let input = if optimize {
            let mut command = Command::new(opt);
            command.args(["-passes=default<O2>", "-o", "-"]);
            if let Some(triple) = &target {
                command.arg(format!("-mtriple={triple}"));
            }
            let Some(output) = run_tool(
                &mut command,
                Some(llvm_ir.as_bytes()),
                "Failed to run 'opt'",
                failed("Optimizing LLVM IR"),
                symptoms,
            ) else {
                return false;
            };
            optimized = output.stdout;
            optimized.as_slice()
        } else {
            llvm_ir.as_bytes()
        };
        let mut command = Command::new(llc);
        command
            .arg(if optimize { "-O2" } else { "-O0" })
            .args(["--global-isel=false", "--expand-div-rem-bits=64"])
            .args(["-filetype=obj", "-o"])
            .arg(obj_path);
        if let Some(triple) = &target {
            command.arg(format!("-mtriple={triple}"));
        }
        run_tool(
            &mut command,
            Some(input),
            "Failed to run 'llc'",
            failed("Compiling LLVM IR"),
            symptoms,
        )
        .is_some()
    }
}

fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .is_ok_and(|file| file.is_file() && file.permissions().mode() & 0o111 != 0)
}

/// What `llc` compiles for when it is given no target: this machine, with the version of the
/// operating system it runs.
fn default_triple(llc: &Path) -> Option<&'static str> {
    static DEFAULT: OnceLock<Option<String>> = OnceLock::new();
    DEFAULT
        .get_or_init(|| {
            let output = Command::new(llc).arg("--version").output().ok()?;
            String::from_utf8_lossy(&output.stdout)
                .lines()
                .find_map(|line| line.trim().strip_prefix("Default target: "))
                .map(str::to_owned)
        })
        .as_deref()
}

/// The triple `llc` is given for `target`. A target on the operating system this machine runs
/// that names no version of it is compiled for the version this machine runs, as a build for
/// this machine is: the linker reads the platform from the object, and `llc` writes one only
/// for a system whose version it knows.
fn object_triple(target: &str, default: Option<&str>) -> String {
    let versioned = || {
        let (architecture, system) = target.split_once('-')?;
        let (_, running) = default?.split_once('-')?;
        let version = running.strip_prefix(system)?;
        let known = version.starts_with(|first: char| first.is_ascii_digit())
            && version
                .chars()
                .all(|part| part.is_ascii_digit() || part == '.');
        known.then(|| format!("{architecture}-{running}"))
    };
    versioned().unwrap_or_else(|| target.to_owned())
}

/// Whether `triple` names an Apple platform, the only kind `ld` links for today.
fn darwin(triple: &str) -> bool {
    triple.split('-').nth(1) == Some("apple")
}

fn host_triple() -> String {
    let arch = std::env::consts::ARCH;
    match std::env::consts::OS {
        "macos" => format!("{arch}-apple-darwin"),
        os => format!("{arch}-unknown-{os}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_target_on_this_machines_system_takes_the_version_it_runs() {
        let mac = Some("arm64-apple-darwin27.2.0");
        assert_eq!(
            object_triple("x86_64-apple-darwin", mac),
            "x86_64-apple-darwin27.2.0"
        );
        // A version the target names is kept, and so is a target for another system.
        for other in ["x86_64-apple-macosx11.0.0", "x86_64-unknown-linux-gnu"] {
            assert_eq!(object_triple(other, mac), other);
        }
        // A system `llc` knows no version of gives none, and neither does an `llc` that does not
        // say what it compiles for.
        let linux = Some("x86_64-unknown-linux-gnu");
        assert_eq!(
            object_triple("aarch64-unknown-linux-gnu", linux),
            "aarch64-unknown-linux-gnu"
        );
        assert_eq!(
            object_triple("x86_64-apple-darwin", None),
            "x86_64-apple-darwin"
        );
    }

    #[test]
    fn a_functions_purity_attributes_reach_llvm() {
        let compiler = NativeCompiler::default();
        let module = "module {
  func.func @pure(%a: i64) -> i64 attributes {llvm.passthrough = [\"nounwind\", \"willreturn\"]} {
    return %a : i64
  }
}";
        let mut symptoms = Vec::new();
        let lowered = compiler
            .prepare_mlir_text(module, Profile::Debug, false, &mut symptoms)
            .unwrap_or_else(|| panic!("{symptoms:?}"));
        assert!(!lowered.contains("llvm.passthrough"), "{lowered}");
        let ir = compiler
            .mlir_to_llvm_ir(&lowered, None, &mut symptoms)
            .unwrap_or_else(|| panic!("{symptoms:?}"));
        let attributes = ir
            .lines()
            .find(|line| line.starts_with("attributes #"))
            .unwrap_or_else(|| panic!("{ir}"));
        assert!(
            attributes.contains("nounwind") && attributes.contains("willreturn"),
            "{ir}"
        );
    }
}
