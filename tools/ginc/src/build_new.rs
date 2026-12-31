//! Native executables from a checked package: one object per Gin module, joined by the
//! system linker. Nothing here consults the legacy typed AST or its backend entry points.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use backend::{NativeCompiler, Profile};
use package::CheckedPackage;

use crate::build_output::CompilationTimings;
use crate::compile::{CompileEmitStage, CompileFailure};

/// What a native build is told beyond the package.
pub(crate) struct BuildOptions {
    pub profile: Profile,
    /// No MLIR optimization and `-O0`, whatever the profile.
    pub fast_llvm: bool,
    /// A foreign target triple; the host is the object compiler's and linker's default.
    pub target: Option<String>,
}

/// A program as MLIR.
pub(crate) struct LoweredProgram {
    /// The text of every module, `(module name, text)` in checking order.
    pub(crate) texts: Vec<(String, String)>,
    /// The link names of everything the program calls across modules, and where it starts.
    called: BTreeSet<String>,
}

pub(crate) fn lower_package(checked: &CheckedPackage) -> Result<LoweredProgram, CompileFailure> {
    let capsules = checked.capsules.iter().collect::<Vec<_>>();
    lower_capsules(&capsules, checked.graph.root)
}

/// Lower what the program calls, from its `#entry` on. Without an `#entry` every function of the
/// root is a start, and without a root every function of every module is.
pub(crate) fn lower_capsules(
    capsules: &[&typecheck::CheckedSourceModule],
    root: Option<usize>,
) -> Result<LoweredProgram, CompileFailure> {
    if root.is_some_and(|index| index >= capsules.len()) {
        return Err(CompileFailure::InvalidOptions(
            "the root module is outside the capsule inventory".to_owned(),
        ));
    }
    let mut called = BTreeSet::new();
    for (index, module) in capsules.iter().enumerate() {
        if root.is_some_and(|root| root != index) {
            continue;
        }
        let functions = &module.checked().functions;
        let entry = module.checked().entry.filter(|_| root.is_some());
        let starts = match entry {
            Some(entry) => &functions[entry as usize..=entry as usize],
            None => &functions[..],
        };
        let starts = starts.iter().filter(|function| lower::is_lowered(function));
        called.extend(starts.map(|function| lower::link_name(module.name(), function)));
    }
    let program = analysis::mono::Program::new(capsules.iter().copied());
    let mut texts = Vec::with_capacity(capsules.len());
    // A module is called only by those after it, so all its callers are lowered before it is.
    for module in capsules.iter().rev() {
        let lowered = lower::lower_module(&program, module, &called)
            .map_err(|error| CompileFailure::Lowering(error.to_string()))?;
        called.extend(lowered.calls);
        texts.push((module.name().to_owned(), lowered.text));
    }
    texts.reverse();
    Ok(LoweredProgram { texts, called })
}

/// The object file of each code binding `called` names, as `(module.name, bytes)`:
/// the memory image of the value it worked out while compiling, which the linker is given as it
/// is.
fn code_objects(checked: &CheckedPackage, called: &BTreeSet<String>) -> Vec<(String, Vec<u8>)> {
    let mut objects = Vec::new();
    for module in &checked.capsules {
        for function in &module.checked().functions {
            let Some(code) = &function.code else {
                continue;
            };
            if !called.contains(&lower::link_name(module.name(), function)) {
                continue;
            }
            let name = format!("{}.{}", module.name(), function.name);
            let unit = usize::from(code.unit);
            let bytes = code
                .units
                .iter()
                .flat_map(|number| number.to_le_bytes().into_iter().take(unit))
                .collect();
            objects.push((name, bytes));
        }
    }
    objects
}

/// The symbol of the root module's `#entry` function, where the system starts the program.
fn entry_symbol(checked: &CheckedPackage) -> Option<String> {
    // TODO(compiler-knowledge): ginc finds the `#entry` function only to hand its symbol to ld;
    // drop this once the program names its own entry.
    let module = checked.capsules.get(checked.graph.root?)?;
    let function = module
        .checked()
        .functions
        .get(module.checked().entry? as usize)?;
    Some(format!("{}.{}", module.name(), function.name))
}

/// Write each code object into `directory` as `<module.name>.code.o`.
fn write_code_objects(
    objects: &[(String, Vec<u8>)],
    directory: &Path,
) -> Result<Vec<PathBuf>, CompileFailure> {
    let mut paths = Vec::with_capacity(objects.len());
    for (name, bytes) in objects {
        let path = directory.join(format!("{name}.code.o"));
        std::fs::write(&path, bytes).map_err(CompileFailure::ArtifactStorage)?;
        paths.push(path);
    }
    Ok(paths)
}

/// Compile each module's text to an object file at the path `path_of(index, module name)`.
fn compile_objects(
    texts: &[(String, String)],
    options: &BuildOptions,
    timings: &mut CompilationTimings,
    mut path_of: impl FnMut(usize, &str) -> PathBuf,
) -> Result<Vec<PathBuf>, CompileFailure> {
    let compiler = NativeCompiler::default();
    let objects: Vec<_> = texts
        .iter()
        .enumerate()
        .map(|(index, (name, _))| path_of(index, name))
        .collect();
    let modules: Vec<_> = texts
        .iter()
        .zip(&objects)
        .map(|((_, text), object)| (text.as_str(), object.as_path()))
        .collect();
    // One row for all the modules: how many there are is not what the table is for.
    let start = std::time::Instant::now();
    let (emitted, diagnostics) = compiler.native_from_mlir_texts(
        &modules,
        options.profile,
        options.fast_llvm,
        options.target.as_deref(),
    );
    timings.record("object", start.elapsed());
    if !emitted {
        return Err(CompileFailure::EmissionFailed {
            stage: CompileEmitStage::ObjectEmission,
            diagnostics,
        });
    }
    assert_eq!(objects.len(), texts.len());
    Ok(objects)
}

pub(crate) fn build_executable(
    checked: CheckedPackage,
    output: &Path,
    options: &BuildOptions,
    timings: &mut CompilationTimings,
) -> Result<(), CompileFailure> {
    let Some(entry) = entry_symbol(&checked) else {
        return Err(CompileFailure::Package(
            "the root module has no `#entry` function to build".to_owned(),
        ));
    };
    let LoweredProgram { texts, called } = timings.run("lower", || lower_package(&checked))?;
    let codes = code_objects(&checked, &called);
    drop(checked);
    let scratch = tempfile::tempdir().map_err(CompileFailure::ArtifactStorage)?;
    let mut objects = compile_objects(&texts, options, timings, |index, _| {
        scratch.path().join(format!("module{index}.o"))
    })?;
    drop(texts);
    objects.extend(write_code_objects(&codes, scratch.path())?);
    let paths: Vec<&Path> = objects.iter().map(|object| object.as_path()).collect();
    let (linked, diagnostics) = timings.run("link", || {
        NativeCompiler::link_executables(&paths, output, Some(&entry), options.target.as_deref())
    });
    match linked {
        true => Ok(()),
        false => Err(CompileFailure::EmissionFailed {
            stage: CompileEmitStage::Linking,
            diagnostics,
        }),
    }
}

/// One object per module in `directory`, named `<module>.o`, and one per code binding a module
/// calls, named `<module.name>.code.o`; nothing is linked.
pub(crate) fn build_objects(
    checked: CheckedPackage,
    directory: &Path,
    options: &BuildOptions,
    timings: &mut CompilationTimings,
) -> Result<(), CompileFailure> {
    let LoweredProgram { texts, called } = timings.run("lower", || lower_package(&checked))?;
    let codes = code_objects(&checked, &called);
    drop(checked);
    std::fs::create_dir_all(directory).map_err(CompileFailure::ArtifactStorage)?;
    compile_objects(&texts, options, timings, |_, name| {
        directory.join(format!("{name}.o"))
    })?;
    write_code_objects(&codes, directory)?;
    Ok(())
}
