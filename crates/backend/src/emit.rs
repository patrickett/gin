use crate::llvm::{self, LlvmModule, TargetMachine};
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
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use strum::Display;

/// Build profile for optimization levels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Display)]
pub enum Profile {
    #[default]
    #[strum(to_string = "debug")]
    Debug,
    #[strum(to_string = "release")]
    Release,
}

pub(crate) const INTERNAL: &str =
    "an internal compiler error occurred: the fault is in ginc, so please report it";

pub(crate) fn codegen_internal(message: impl Into<String>) -> Diagnostic {
    // compiler-bug
    let support = diagnostic::Support::Fix(INTERNAL.to_owned());
    Diagnostic::new(CodegenCode::Internal, message.into(), support)
        .at_span(diagnostic::Span::new(0, 0))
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
}

impl Default for NativeCompiler {
    fn default() -> Self {
        let context = Self::create_context();
        llvm::register_translations(&context);
        Self { context }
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
    /// Lower a module's text to LLVM's own form.
    pub(crate) fn lower_text(
        &self,
        text: &str,
        profile: Profile,
        fast: bool,
        symptoms: &mut Vec<Diagnostic>,
    ) -> Option<LlvmModule> {
        let Some(mut module) = Module::parse(&self.context, text) else {
            symptoms.push(codegen_internal(
                "Failed to parse MLIR text for native emission",
            ));
            return None;
        };
        if let Err(diagnostic) = crate::stack::verify_stack_storage(&module) {
            symptoms.push(diagnostic);
            return None;
        }

        let optimization_profile =
            compiler_profile::span(compiler_profile::Phase::MlirOptimization);
        if !self.optimize(&mut module, profile, fast, symptoms) {
            return None;
        }
        drop(optimization_profile);

        let _lowering_profile = compiler_profile::span(compiler_profile::Phase::LlvmLowering);
        if !self.lower_to_llvm(&mut module, symptoms) {
            return None;
        }
        rename_passthrough(&mut module);
        LlvmModule::translate(&self.context, &module)
            .map_err(|error| {
                symptoms.push(codegen_internal(format!(
                    "Translating to LLVM IR failed: {error}"
                )));
            })
            .ok()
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

    /// Link several object files, one per source module, into an executable with mold when it is
    /// on `PATH`, and the system's linker otherwise: no C compiler and no C runtime. A library
    /// the program needs is asked for by the objects that call into it, except libSystem: `ld`
    /// refuses a program that does not load it, even one that calls nothing there. The program starts at `entry`, a symbol as Gin names it,
    /// or at the linker's own default, `main`. The linker reads the architecture and platform from
    /// the objects.
    pub fn link_executables(
        objects: &[&Path],
        output: &Path,
        entry: Option<&str>,
        target: Option<&str>,
    ) -> (bool, Vec<Diagnostic>) {
        assert!(!objects.is_empty(), "linking needs at least one object");
        let mut symptoms = Vec::new();
        let triple = target.map_or_else(llvm::host_triple, str::to_owned);
        if !darwin(&triple) {
            symptoms.push(codegen_internal(format!(
                "linking for '{triple}' is not supported: only Darwin targets link today"
            )));
            return (false, symptoms);
        }
        let Some(tools) = darwin_tools() else {
            symptoms.push(codegen_internal(
                "the linker and the Darwin SDK were not found: install the Xcode command line tools",
            ));
            return (false, symptoms);
        };
        // TODO(compiler-knowledge): ld, its Darwin flags, libSystem, the SDK root and the
        // Darwin-only check are known to the compiler; link from Gin code instead, so ginc runs no
        // linker itself.
        let mut command = Command::new(&tools.linker);
        command.arg("-syslibroot").arg(&tools.sdk);
        // TODO(compiler-knowledge): `#entry` reaches ld as `-e _<module>.<entry>`; let the
        // program's startup code name its own entry so the compiler need not know it.
        if let Some(entry) = entry {
            command.arg("-e").arg(format!("_{entry}"));
        }
        command
            .args(["-dead_strip", "-o"])
            .arg(output)
            .args(objects)
            .arg("-lSystem");
        let failure = match command.output() {
            Ok(result) if result.status.success() => return (true, symptoms),
            Ok(result) => format!(
                "Linking failed (exit {}):\n{}",
                result.status.code().unwrap_or(-1),
                String::from_utf8_lossy(&result.stderr)
            ),
            Err(error) => format!("Failed to run linker '{}': {error}", tools.linker.display()),
        };
        symptoms.push(codegen_internal(failure));
        (false, symptoms)
    }
}

/// The linker and the SDK it finds libSystem in.
struct DarwinTools {
    linker: PathBuf,
    sdk: PathBuf,
}

/// Found once: mold's `ld64.mold` on `PATH`, else `ld` in the selected developer directory.
/// Asking `xcrun`, or running the `ld` of `/usr/bin`, which asks it, costs about 10 ms a time, so
/// `xcrun` is asked only when the directory is not laid out as Xcode or the command line tools
/// lay it out.
fn darwin_tools() -> Option<&'static DarwinTools> {
    static TOOLS: OnceLock<Option<DarwinTools>> = OnceLock::new();
    TOOLS
        .get_or_init(|| {
            let developer = std::env::var_os("DEVELOPER_DIR")
                .map(PathBuf::from)
                .or_else(|| std::fs::read_link("/var/db/xcode_select_link").ok())
                .unwrap_or_else(|| PathBuf::from("/Library/Developer/CommandLineTools"));
            let found = |paths: [&str; 2]| {
                paths
                    .iter()
                    .map(|path| developer.join(path))
                    .find(|path| path.exists())
            };
            let linker = on_path("ld64.mold")
                .or_else(|| {
                    found([
                        "Toolchains/XcodeDefault.xctoolchain/usr/bin/ld",
                        "usr/bin/ld",
                    ])
                })
                .or_else(|| xcrun(&["-f", "ld"]))?;
            let sdk = std::env::var_os("SDKROOT")
                .map(PathBuf::from)
                .or_else(|| {
                    found([
                        "Platforms/MacOSX.platform/Developer/SDKs/MacOSX.sdk",
                        "SDKs/MacOSX.sdk",
                    ])
                })
                .or_else(|| xcrun(&["--show-sdk-path"]))?;
            Some(DarwinTools { linker, sdk })
        })
        .as_ref()
}

fn on_path(program: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|directory| directory.join(program))
        .find(|path| path.is_file())
}

/// The path `xcrun` answers with.
fn xcrun(arguments: &[&str]) -> Option<PathBuf> {
    let output = Command::new("xcrun").args(arguments).output().ok()?;
    let path = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (output.status.success() && !path.is_empty()).then(|| PathBuf::from(path))
}

/// Make an object file of `module`, optimized first unless optimizing is off.
pub(crate) fn write_object(
    mut module: LlvmModule,
    path: &Path,
    profile: Profile,
    fast: bool,
    target: Option<&str>,
) -> Result<(), Diagnostic> {
    let profile = if fast { Profile::Debug } else { profile };
    let host = llvm::host_triple();
    let triple = target.map_or_else(|| host.clone(), |target| object_triple(target, &host));
    let compile = || {
        let machine = TargetMachine::new(&triple, profile)?;
        if profile == Profile::Release {
            module.optimize(&machine)?;
        }
        module.write_object(&machine, path)
    };
    compile()
        .map_err(|error| codegen_internal(format!("Compiling {} failed: {error}", path.display())))
}

/// The triple compiled for when `target` is asked for and this machine is `host`. A target on the
/// operating system this machine runs that names no version of it is compiled for the version
/// this machine runs, as a build for this machine is: the linker reads the platform from the
/// object, and LLVM writes one only for a system whose version it knows.
fn object_triple(target: &str, host: &str) -> String {
    let versioned = || {
        let (architecture, system) = target.split_once('-')?;
        let (_, running) = host.split_once('-')?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_target_on_this_machines_system_takes_the_version_it_runs() {
        let mac = "arm64-apple-darwin27.2.0";
        assert_eq!(
            object_triple("x86_64-apple-darwin", mac),
            "x86_64-apple-darwin27.2.0"
        );
        // A version the target names is kept, and so is a target for another system.
        for other in ["x86_64-apple-macosx11.0.0", "x86_64-unknown-linux-gnu"] {
            assert_eq!(object_triple(other, mac), other);
        }
        // A system that names no version gives none.
        let linux = "x86_64-unknown-linux-gnu";
        assert_eq!(
            object_triple("aarch64-unknown-linux-gnu", linux),
            "aarch64-unknown-linux-gnu"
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
        let ir = compiler
            .lower_text(module, Profile::Debug, false, &mut symptoms)
            .unwrap_or_else(|| panic!("{symptoms:?}"))
            .text();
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
