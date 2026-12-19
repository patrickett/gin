//! Native executables from a checked package: one object per Gin module, joined by the
//! system linker. Nothing here consults the legacy typed AST or its backend entry points.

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

/// The MLIR text of every module, `(module name, text)` in checking order. The root module is
/// the program: all of it must lower. A library may hold functions the program never calls.
pub(crate) fn lower_package(
    checked: &CheckedPackage,
) -> Result<Vec<(String, String)>, CompileFailure> {
    let capsules = checked.capsules.iter().collect::<Vec<_>>();
    lower_capsules(&capsules, checked.graph.root)
}

pub(crate) fn lower_capsules(
    capsules: &[&typecheck::CheckedSourceModule],
    root: Option<usize>,
) -> Result<Vec<(String, String)>, CompileFailure> {
    if root.is_some_and(|index| index >= capsules.len()) {
        return Err(CompileFailure::InvalidOptions(
            "the root module is outside the capsule inventory".to_owned(),
        ));
    }
    let program = analysis::mono::Program::new(capsules.iter().copied());
    let mut skipped = Vec::new();
    let mut texts = Vec::with_capacity(capsules.len());
    for (index, module) in capsules.iter().enumerate() {
        let lowered = if root == Some(index) {
            lower::lower_program(&program, module)
        } else {
            lower::lower_library(&program, module, &mut skipped)
        };
        let text = lowered.map_err(|error| CompileFailure::Lowering(error.to_string()))?;
        texts.push((module.name().to_owned(), text));
    }
    for left_out in &skipped {
        let called = format!("{}(", left_out.symbol);
        if texts.iter().any(|(_, text)| text.contains(&called)) {
            return Err(CompileFailure::Lowering(left_out.error.clone()));
        }
    }
    Ok(texts)
}

/// The object file of each code binding some module of `texts` calls, and of the root module's
/// `#entry`, which the system enters the program by, as `(module.name, bytes)`: the memory image
/// of the value it worked out while compiling, which the linker is given as it is.
fn code_objects(checked: &CheckedPackage, texts: &[(String, String)]) -> Vec<(String, Vec<u8>)> {
    let root = checked
        .graph
        .root
        .and_then(|root| checked.capsules.get(root));
    let mut objects = Vec::new();
    for module in &checked.capsules {
        for (index, function) in module.checked().functions.iter().enumerate() {
            let Some(code) = &function.code else {
                continue;
            };
            let name = format!("{}.{}", module.name(), function.name);
            let called = format!("@\"{name}\"(");
            let entry = root.is_some_and(|root| {
                std::ptr::eq(root, module) && root.checked().entry == Some(index as u32)
            });
            if !entry && !texts.iter().any(|(_, text)| text.contains(&called)) {
                continue;
            }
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

/// Why the root module's `#entry` cannot start a program, if it cannot: there is none, or it is
/// a function, which an object of the program must enter in its own way.
fn entry_refusal(checked: &CheckedPackage) -> Option<String> {
    let module = checked
        .graph
        .root
        .and_then(|root| checked.capsules.get(root));
    let entry = module.and_then(|module| {
        module
            .checked()
            .functions
            .get(module.checked().entry? as usize)
    });
    match entry {
        None => Some("the root module has no `#entry` to build".to_owned()),
        Some(function) if function.code.is_none() => Some(format!(
            "the `#entry` `{}` is a function: the system enters a program by code, so `#entry` marks the code binding it is entered by",
            function.name
        )),
        Some(_) => None,
    }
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
    if let Some(refusal) = entry_refusal(&checked) {
        return Err(CompileFailure::Package(refusal));
    }
    let texts = timings.run("lower", || lower_package(&checked))?;
    let codes = code_objects(&checked, &texts);
    drop(checked);
    let scratch = tempfile::tempdir().map_err(CompileFailure::ArtifactStorage)?;
    let mut objects = compile_objects(&texts, options, timings, |index, _| {
        scratch.path().join(format!("module{index}.o"))
    })?;
    drop(texts);
    objects.extend(write_code_objects(&codes, scratch.path())?);
    let paths: Vec<&Path> = objects.iter().map(|object| object.as_path()).collect();
    let (linked, diagnostics) = timings.run("link", || {
        NativeCompiler::link_executables(&paths, output, options.target.as_deref())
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
    let texts = timings.run("lower", || lower_package(&checked))?;
    let codes = code_objects(&checked, &texts);
    drop(checked);
    std::fs::create_dir_all(directory).map_err(CompileFailure::ArtifactStorage)?;
    compile_objects(&texts, options, timings, |_, name| {
        directory.join(format!("{name}.o"))
    })?;
    write_code_objects(&codes, directory)?;
    Ok(())
}
