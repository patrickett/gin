//! Checking a whole package: each module's files through the recovering checker, in dependency
//! order, against the capsules of the modules it imports. The strict entry points stop at the
//! first flaw; the collecting ones check every module they can and report every flaw.

use std::path::PathBuf;

use typecheck::{CheckedSourceModule, Limits, SourceCheckFailure};

use crate::recover::{Removal, check_recovering};
use crate::{
    GraphError, GraphLimits, LoadError, Package, PackageGraph, REMOVALS_MODULE_MAX,
    REMOVALS_PACKAGE_MAX, SyntaxFailure,
};

#[derive(Debug, thiserror::Error)]
pub enum PackageError {
    #[error(transparent)]
    Graph(#[from] GraphError),
    #[error("module `{module}` failed to check: {failure:?}")]
    Check {
        module: String,
        /// The file the failure is in, when it is located.
        path: Option<PathBuf>,
        failure: SourceCheckFailure,
    },
    #[error("module `{module}` marks an `#entry`; only the root module may")]
    EntryOutsideRoot { module: String },
    #[error("module `{module}` was not checked: {reason}")]
    Skipped { module: String, reason: String },
}

/// A package whose modules all checked; `capsules[i]` belongs to `graph.modules[i]`.
#[derive(Debug)]
pub struct CheckedPackage {
    pub graph: PackageGraph,
    pub capsules: Vec<CheckedSourceModule>,
}

impl CheckedPackage {
    /// The root module's `#entry` function as an index into its checked `functions`.
    pub fn entry(&self) -> Option<u32> {
        self.capsules.get(self.graph.root?)?.checked().entry
    }
}

/// One problem found while checking a package, located in a file when it is in one.
#[derive(Debug)]
pub struct ModuleFlaw {
    /// Index into the graph's modules.
    pub module: usize,
    /// Index into the module's files, when the problem is in one file.
    pub file: Option<usize>,
    pub path: Option<PathBuf>,
    pub kind: FlawKind,
    /// Declarations set aside before this flaw surfaced, qualified by module.
    pub knock_on_of: Vec<Removal>,
}

#[derive(Debug)]
pub enum FlawKind {
    /// A type check failure, in the module's file it is located in.
    Check(SourceCheckFailure),
    /// A file that does not parse.
    Syntax(SyntaxFailure),
    /// A module that marks `#entry` without being the root.
    EntryOutsideRoot,
    /// A module that was not checked, and why. Its dependents are not checked either.
    Skipped(String),
}

/// Everything a collecting check found. `capsules[i]` belongs to `graph.modules[i]` and is
/// `None` where that module was not checked.
#[derive(Debug)]
pub struct PackageReport {
    pub graph: PackageGraph,
    pub capsules: Vec<Option<CheckedSourceModule>>,
    pub flaws: Vec<ModuleFlaw>,
}

impl Package {
    pub fn check(
        &self,
        graph_limits: GraphLimits,
        limits: Limits,
    ) -> Result<CheckedPackage, PackageError> {
        let graph = self.load_graph(graph_limits)?;
        self.check_graph(graph, limits)
    }

    /// Check the module at `segments` below the root as the package's root module.
    pub fn check_at(
        &self,
        segments: &[String],
        graph_limits: GraphLimits,
        limits: Limits,
    ) -> Result<CheckedPackage, PackageError> {
        let graph = self.load_graph_at(segments, graph_limits)?;
        self.check_graph(graph, limits)
    }

    /// Check every module of a library that has nothing at its root.
    pub fn check_all(
        &self,
        graph_limits: GraphLimits,
        limits: Limits,
    ) -> Result<CheckedPackage, PackageError> {
        let graph = self.load_graph_all(graph_limits)?;
        self.check_graph(graph, limits)
    }

    /// Check the package as [`Self::check`] does, but keep going past failures: each failing
    /// declaration is set aside and its module checked again, every module that can be checked
    /// is checked, and every flaw, warning and hole is reported. A module that cannot be
    /// checked is skipped with its dependents, and its flaws say why. Only a graph that cannot
    /// be walked at all (a missing module, a cycle, a limit) is an error.
    pub fn check_collecting(
        &self,
        graph_limits: GraphLimits,
        limits: Limits,
    ) -> Result<PackageReport, PackageError> {
        let graph = self.collect_roots(&[Vec::new()], graph_limits)?;
        Ok(check_modules(graph, limits, COLLECTING))
    }

    /// As [`Self::check_collecting`], for the module at `segments` below the root.
    pub fn check_at_collecting(
        &self,
        segments: &[String],
        graph_limits: GraphLimits,
        limits: Limits,
    ) -> Result<PackageReport, PackageError> {
        let graph = self.collect_roots(&[segments.to_vec()], graph_limits)?;
        Ok(check_modules(graph, limits, COLLECTING))
    }

    /// As [`Self::check_collecting`], for a library with nothing at its root.
    pub fn check_all_collecting(
        &self,
        graph_limits: GraphLimits,
        limits: Limits,
    ) -> Result<PackageReport, PackageError> {
        let graph = self.collect_all(graph_limits)?;
        Ok(check_modules(graph, limits, COLLECTING))
    }

    /// Check the modules of a loaded graph in order, stopping at the first flaw. Only the
    /// graph's root module may mark an `#entry`.
    pub fn check_graph(
        &self,
        graph: PackageGraph,
        limits: Limits,
    ) -> Result<CheckedPackage, PackageError> {
        strict_result(check_modules(graph, limits, STRICT))
    }
}

/// How a package check treats failures.
#[derive(Clone, Copy)]
struct Policy {
    removals_module_max: usize,
    removals_package_max: usize,
    stop_at_first: bool,
}

/// The strict check: nothing is set aside, and the first flaw ends the check.
const STRICT: Policy = Policy {
    removals_module_max: 0,
    removals_package_max: 0,
    stop_at_first: true,
};

const COLLECTING: Policy = Policy {
    removals_module_max: REMOVALS_MODULE_MAX,
    removals_package_max: REMOVALS_PACKAGE_MAX,
    stop_at_first: false,
};

#[derive(Default)]
struct Progress {
    capsules: Vec<Option<CheckedSourceModule>>,
    /// Declarations set aside in each module.
    set_aside: Vec<Vec<Removal>>,
    /// Declarations set aside in the modules each module imports, transitively.
    visible: Vec<Vec<Removal>>,
    flaws: Vec<ModuleFlaw>,
    removals: usize,
}

fn check_modules(graph: PackageGraph, limits: Limits, policy: Policy) -> PackageReport {
    let mut progress = Progress::default();
    for index in 0..graph.modules.len() {
        if policy.stop_at_first && !progress.flaws.is_empty() {
            break;
        }
        check_module(&graph, index, &mut progress, limits.clone(), policy);
    }
    progress.capsules.resize_with(graph.modules.len(), || None);
    assert_eq!(progress.capsules.len(), graph.modules.len());
    PackageReport {
        graph,
        capsules: progress.capsules,
        flaws: progress.flaws,
    }
}

fn check_module(
    graph: &PackageGraph,
    index: usize,
    progress: &mut Progress,
    limits: Limits,
    policy: Policy,
) {
    assert_eq!(progress.capsules.len(), index);
    let module = &graph.modules[index];
    let visible = visible_removals(graph, index, progress);
    let (capsule, set_aside) = if !module.syntax.is_empty() {
        for failure in &module.syntax {
            progress.flaws.push(ModuleFlaw {
                module: index,
                file: Some(failure.file),
                path: Some(failure.path.clone()),
                kind: FlawKind::Syntax(failure.clone()),
                knock_on_of: Vec::new(),
            });
        }
        skip(progress, index, "it has syntax errors".to_owned());
        (None, Vec::new())
    } else if let Some(reason) = missing_dependency(graph, index, progress) {
        skip(progress, index, reason);
        (None, Vec::new())
    } else {
        let budget = policy.removals_module_max.min(
            policy
                .removals_package_max
                .saturating_sub(progress.removals),
        );
        let recovery = {
            let dependencies: Vec<&CheckedSourceModule> = graph.imports[index]
                .iter()
                .filter_map(|&dependency| progress.capsules[dependency].as_ref())
                .collect();
            let roots: Vec<&str> = module.roots.iter().map(String::as_str).collect();
            check_recovering(
                &module.name,
                &module.files,
                &dependencies,
                &roots,
                limits,
                budget,
                &visible,
            )
        };
        progress.removals += recovery.removed.len();
        for failure in recovery.failures {
            progress.flaws.push(ModuleFlaw {
                module: index,
                file: failure.file,
                path: failure.file.map(|file| module.paths[file].clone()),
                kind: FlawKind::Check(failure.failure),
                knock_on_of: failure.knock_on_of,
            });
        }
        match recovery.checked {
            Some(checked) if graph.root != Some(index) && checked.checked().entry.is_some() => {
                progress.flaws.push(ModuleFlaw {
                    module: index,
                    file: None,
                    path: None,
                    kind: FlawKind::EntryOutsideRoot,
                    knock_on_of: visible.clone(),
                });
                (None, Vec::new())
            }
            Some(checked) => (Some(checked), recovery.removed),
            None => {
                let reason = recovery
                    .stopped
                    .unwrap_or_else(|| "it could not be checked".to_owned());
                skip(progress, index, reason);
                (None, Vec::new())
            }
        }
    };
    progress.capsules.push(capsule);
    progress.set_aside.push(set_aside);
    progress.visible.push(visible);
}

fn skip(progress: &mut Progress, index: usize, reason: String) {
    progress.flaws.push(ModuleFlaw {
        module: index,
        file: None,
        path: None,
        kind: FlawKind::Skipped(reason),
        knock_on_of: Vec::new(),
    });
}

fn missing_dependency(graph: &PackageGraph, index: usize, progress: &Progress) -> Option<String> {
    graph.imports[index]
        .iter()
        .find(|&&dependency| progress.capsules[dependency].is_none())
        .map(|&dependency| {
            format!(
                "it imports `{}`, which was not checked",
                graph.modules[dependency].name
            )
        })
}

fn visible_removals(graph: &PackageGraph, index: usize, progress: &Progress) -> Vec<Removal> {
    let mut visible = Vec::new();
    for &dependency in &graph.imports[index] {
        extend_unique(&mut visible, &progress.visible[dependency]);
        extend_unique(&mut visible, &progress.set_aside[dependency]);
    }
    visible
}

fn extend_unique(into: &mut Vec<Removal>, from: &[Removal]) {
    for removal in from {
        if !into.contains(removal) {
            into.push(removal.clone());
        }
    }
}

/// The first flaw as the strict error, or the capsules of a package that checked.
fn strict_result(report: PackageReport) -> Result<CheckedPackage, PackageError> {
    let PackageReport {
        graph,
        capsules,
        flaws,
    } = report;
    if let Some(flaw) = flaws.into_iter().next() {
        return Err(flaw.into_error(&graph));
    }
    let capsules = capsules
        .into_iter()
        .map(|capsule| capsule.expect("a package without flaws checked every module"))
        .collect();
    Ok(CheckedPackage { graph, capsules })
}

impl ModuleFlaw {
    fn into_error(self, graph: &PackageGraph) -> PackageError {
        let module = graph.modules[self.module].name.clone();
        match self.kind {
            FlawKind::Check(failure) => PackageError::Check {
                module,
                path: self.path,
                failure,
            },
            FlawKind::Syntax(failure) => PackageError::Graph(GraphError::Load(LoadError::Syntax {
                path: failure.path,
                diagnostics: failure.diagnostics,
            })),
            FlawKind::EntryOutsideRoot => PackageError::EntryOutsideRoot { module },
            FlawKind::Skipped(reason) => PackageError::Skipped { module, reason },
        }
    }
}
