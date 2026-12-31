//! Checking a source text or a package into structured flaws and warnings.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ast::SourceFile;
use diagnostic::code::Code;
use diagnostic::{Diagnostic, Support};
use package::{FlawKind, LoadedModule, ModuleFlaw, PackageGraph, PackageReport, Removal};
use typecheck::{
    CheckedSourceFile, CheckedSourceModule, SourceCheckFailure, SourceCheckNote, show_type,
};

use crate::flaw::{Flaw, Located, from_diagnostic};
use crate::source::{Decl, declarations, written_names};

pub use package::blank_source_range;

pub const SESSION_FILE: &str = "<session>";

/// The result of checking a text: every flaw that could be found, and the checked module when
/// nothing was wrong.
pub struct Checked {
    pub file: String,
    pub source: Arc<str>,
    pub decls: Vec<Decl>,
    /// Beside each declaration, the names written in it.
    pub names: Vec<BTreeSet<String>>,
    pub flaws: Vec<Flaw>,
    pub warnings: Vec<Flaw>,
    /// Present only when the whole text checked.
    pub module: Option<CheckedSourceModule>,
    /// The tree of one file that `module` was checked from.
    pub tree: Option<SourceFile>,
    /// What did check of a text with flaws: the file with the flawed declarations blanked
    /// (offsets unchanged) and its module.
    pub recovered: Option<(SourceFile, CheckedSourceModule)>,
}

impl Checked {
    pub fn complete(&self) -> bool {
        self.module.is_some()
    }

    pub fn all(&self) -> impl Iterator<Item = &Flaw> {
        self.flaws.iter().chain(&self.warnings)
    }
}

pub fn check_failure_flaw(
    failure: &SourceCheckFailure,
    file: &str,
    source: &Arc<str>,
    decls: &[Decl],
) -> Flaw {
    // The diagnostic itself is the one `ginc` prints. The JSON keeps the
    // enclosing construct as `span` and the exact expression as `culprit`.
    let shared = package::failure_diagnostic(failure);
    let mut by_construct = Diagnostic::new(shared.code, shared.message.as_str(), Support::Missing);
    if let Some(span) = failure.span {
        by_construct = by_construct.at_span(span);
    }
    let mut flaw = from_diagnostic("check", &by_construct, file, source, decls);
    flaw.kind = Some(failure.error);
    flaw.claim = Some(shared.code.entry().summary.to_owned());
    flaw.culprit = failure
        .culprit
        .map(|culprit| Located::new(file, source, culprit));
    flaw.proved = (!failure.facts.is_empty()).then(|| failure.facts.clone());
    flaw.diagnostic = shared;
    flaw
}

fn note_flaw(note: &SourceCheckNote, file: &str, source: &Arc<str>, decls: &[Decl]) -> Flaw {
    let shared = package::note_diagnostic(note);
    let mut flaw = from_diagnostic("check", &shared, file, source, decls);
    flaw.diagnostic = shared;
    flaw
}

/// Check one text, as [`check_tree`] checks its tree once it parses.
pub fn check_text(file: &str, text: &str) -> Checked {
    match parser::parse_strict(text) {
        Ok(parsed) => check_tree(file, parsed),
        Err(diagnostics) => {
            let source: Arc<str> = Arc::from(text);
            let flaws = diagnostics
                .iter()
                .map(|d| from_diagnostic("parse", d, file, &source, &[]))
                .collect();
            Checked {
                file: file.to_owned(),
                source,
                decls: Vec::new(),
                names: Vec::new(),
                flaws,
                warnings: Vec::new(),
                module: None,
                tree: None,
                recovered: None,
            }
        }
    }
}

/// Check one file's tree. After a flaw, the declaration it is in is set aside and the rest checked
/// again, so one run reports every independent flaw (the checker itself stops at the first).
/// Flaws found after a removal say which declarations were set aside: they may be knock-ons.
/// This is the one-file case of `package::check_recovering`.
pub fn check_tree(file: &str, parsed: SourceFile) -> Checked {
    let source = Arc::clone(&parsed.text);
    let decls = declarations(&parsed);
    let names = written_names(&parsed, &decls);
    let recovery = package::check_recovering(
        "main",
        std::slice::from_ref(&parsed),
        &[],
        &[],
        package::file_limits(package::host_target()),
        package::REMOVALS_MODULE_MAX,
        &[],
    );
    let mut flaws: Vec<Flaw> = recovery
        .failures
        .iter()
        .map(|recovered| {
            let mut flaw = check_failure_flaw(&recovered.failure, file, &source, &decls);
            flaw.knock_on_of = recovered
                .knock_on_of
                .iter()
                .map(|removal| removal.name.clone())
                .collect();
            flaw
        })
        .collect();
    let mut warnings = Vec::new();
    let mut module = None;
    let mut recovered = None;
    if let Some(checked) = recovery.checked {
        warnings = checked
            .checked()
            .notes
            .iter()
            .map(|n| note_flaw(n, file, &source, &decls))
            .collect();
        match recovery.blanked {
            Some(files) => {
                let blanked = files.into_iter().next().expect("the one file");
                recovered = Some((blanked, checked));
            }
            None => module = Some(checked),
        }
    }
    flaws.sort_by_key(Flaw::sort_key);
    warnings.sort_by_key(Flaw::sort_key);
    Checked {
        file: file.to_owned(),
        source,
        decls,
        names,
        flaws,
        warnings,
        tree: module.is_some().then_some(parsed),
        module,
        recovered,
    }
}

/// Check a package directory. Every flaw of every module is reported, each in its own file;
/// warnings come from every module that checked. See [`check_opened_package`].
pub fn check_package(path: &Path) -> Checked {
    let name = path.display().to_string();
    match package::Package::open(path) {
        Ok(package) => check_opened_package(&name, &package).0,
        Err(error) => check_package_unopened(&name, error.to_string()),
    }
}

fn check_package_unopened(name: &str, message: String) -> Checked {
    checked_of(
        name,
        vec![unlocated(name, "package-load", message)],
        Vec::new(),
    )
}

fn checked_of(name: &str, flaws: Vec<Flaw>, warnings: Vec<Flaw>) -> Checked {
    Checked {
        file: name.to_owned(),
        source: Arc::from(""),
        decls: Vec::new(),
        names: Vec::new(),
        flaws,
        warnings,
        module: None,
        tree: None,
        recovered: None,
    }
}

fn unlocated(name: &str, code: &str, message: String) -> Flaw {
    let empty: Arc<str> = Arc::from("");
    let diagnostic = Diagnostic::new(
        diagnostic::code::SourceCheckCode::MalformedCode,
        message.as_str(),
        Support::Missing,
    );
    let mut flaw = from_diagnostic("check", &diagnostic, name, &empty, &[]);
    flaw.code = code.to_owned();
    flaw
}

/// Check an opened package and report all of it: every flaw of every module, each located in
/// its own file with the declarations set aside before it; every warning of every
/// module that checked, recovered modules included. Flaws read their text from the files the
/// package loaded, which already honour its overlay. Also returns the files the package loaded, empty when loading
/// itself failed.
pub fn check_opened_package(name: &str, package: &package::Package) -> (Checked, Vec<PathBuf>) {
    let graph_limits = package::GraphLimits::default();
    let report = if package.has_sources_at(&[]) {
        package.check_collecting(
            graph_limits,
            package::package_limits(package.target_triple()),
        )
    } else {
        package.check_all_collecting(
            graph_limits,
            package::package_limits(package.target_triple()),
        )
    };
    match report {
        Ok(report) => {
            let loaded = report
                .graph
                .modules
                .iter()
                .flat_map(|m| m.paths.iter().cloned())
                .collect();
            (package_checked(name, &report), loaded)
        }
        Err(error) => (
            checked_of(
                name,
                vec![unlocated(name, "package-load", error.to_string())],
                Vec::new(),
            ),
            Vec::new(),
        ),
    }
}

pub fn package_checked(name: &str, report: &PackageReport) -> Checked {
    let mut warnings = Vec::new();
    for (module, capsule) in report.graph.modules.iter().zip(&report.capsules) {
        let Some(capsule) = capsule else { continue };
        for note in &capsule.checked().notes {
            let (file, source, decls) = file_of(name, module, note.file);
            warnings.push(note_flaw(note, &file, &source, &decls));
        }
    }
    let mut flaws: Vec<Flaw> = report
        .flaws
        .iter()
        .flat_map(|flaw| flaw_of(name, &report.graph, flaw))
        .collect();
    flaws.sort_by_key(|flaw| (flaw.file.clone(), Flaw::sort_key(flaw)));
    warnings.sort_by_key(Flaw::sort_key);
    checked_of(name, flaws, warnings)
}

/// The path, text and declarations of file `index` of `module`; with no file, the package's name
/// and no text.
fn file_of(
    name: &str,
    module: &LoadedModule,
    index: Option<usize>,
) -> (String, Arc<str>, Vec<Decl>) {
    match index {
        Some(index) => {
            let file = &module.files[index];
            (
                module.paths[index].display().to_string(),
                Arc::clone(&file.text),
                declarations(file),
            )
        }
        None => (name.to_owned(), Arc::from(""), Vec::new()),
    }
}

fn flaw_of(name: &str, graph: &PackageGraph, flaw: &ModuleFlaw) -> Vec<Flaw> {
    let module = &graph.modules[flaw.module];
    match &flaw.kind {
        FlawKind::Check(failure) => {
            let (file, source, decls) = file_of(name, module, flaw.file);
            let mut out = check_failure_flaw(failure, &file, &source, &decls);
            out.knock_on_of = flaw.knock_on_of.iter().map(Removal::qualified).collect();
            if flaw.file.is_none() {
                out.message = format!("in module `{}`: {}", module.name, out.message);
            }
            vec![out]
        }
        FlawKind::Syntax(failure) => {
            let file = failure.path.display().to_string();
            failure
                .diagnostics
                .iter()
                .map(|d| from_diagnostic("parse", d, &file, &failure.text, &[]))
                .collect()
        }
        FlawKind::EntryOutsideRoot => vec![unlocated(
            name,
            "package-entry",
            format!(
                "module `{}` marks an `#entry`; only the root module may",
                module.name
            ),
        )],
        FlawKind::Skipped(reason) => vec![unlocated(
            name,
            "package-skipped",
            format!("module `{}` was not checked: {reason}", module.name),
        )],
    }
}

pub fn read_text(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))
}

// ---------------------------------------------------------------------------------------
// types

pub(crate) fn signature(file: &CheckedSourceFile, index: usize) -> String {
    let f = &file.functions[index];
    let params = f
        .parameters
        .iter()
        .map(|t| show_type(file, *t, &f.type_parameters))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "{}({params}) -> {}",
        f.name,
        show_type(file, f.result, &f.type_parameters)
    )
}
