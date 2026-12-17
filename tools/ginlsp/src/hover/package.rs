use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use ast::{ImportSource, Item, SourceFile};
use ginterpreter::check::{Checked, package_checked};
use ginterpreter::inspect::{QueryScope, inspect_module, value_in_program};
use ginterpreter::source::{Decl, declarations};
use interpreter::Program;
use serde_json::Value as Json;
use typecheck::CheckedSourceModule;

use super::{Card, Union, Written, declared, doc_comment, unions};
use crate::analysis::package_root;

pub(super) struct PackageHover {
    program: Program,
    modules: Vec<ModuleSource>,
    names: BTreeMap<String, (usize, OnceLock<Json>)>,
    limits: typecheck::Limits,
}

/// A checked module's files, as written, and the modules it imports, by index into `program`.
struct ModuleSource {
    files: Vec<FileSource>,
    dependencies: Vec<usize>,
}

struct FileSource {
    syntax: SourceFile,
    decls: Vec<Decl>,
    unions: Vec<Union>,
}

impl FileSource {
    fn new(syntax: SourceFile) -> Self {
        let decls = declarations(&syntax);
        let unions = unions(&syntax, &decls);
        Self {
            syntax,
            decls,
            unions,
        }
    }

    fn written(&self) -> Written<'_> {
        Written {
            text: &self.syntax.text,
            syntax: Some(&self.syntax),
            decls: &self.decls,
            unions: &self.unions,
        }
    }
}

impl PackageHover {
    pub(super) fn load(
        file: &str,
        text: &str,
        buffers: &BTreeMap<PathBuf, String>,
    ) -> Option<(Checked, Self)> {
        let path = Path::new(file);
        let root = package_root(path)?;
        let segments: Vec<_> = path
            .parent()?
            .strip_prefix(&root)
            .ok()?
            .components()
            .map(|part| part.as_os_str().to_string_lossy().into_owned())
            .collect();
        let mut overlay = buffers.clone();
        overlay.insert(path.to_owned(), text.to_owned());
        let package = package::Package::open(&root)
            .ok()?
            .with_overlay(Arc::new(overlay));
        let defaults = typecheck::Limits::default();
        let limits = typecheck::Limits {
            work_max: defaults.work_max * 10,
            target: package.target_triple(),
            ..defaults
        };
        let report = package
            .check_at_collecting(&segments, Default::default(), limits.clone())
            .ok()?;
        let root_index = report.graph.root?;
        let module_name = report.graph.modules[root_index].name.clone();
        let syntax = report.graph.modules[root_index]
            .paths
            .iter()
            .position(|other| other == path)
            .map(|index| &report.graph.modules[root_index].files[index])?;
        let visible = visible_names(syntax, &module_name);
        let mut original = package_checked(file, &report);
        original.flaws.retain(|flaw| flaw.file == file);
        original.warnings.retain(|flaw| flaw.file == file);
        original.holes.retain(|hole| hole.span.file == file);
        let imports = report.graph.imports;
        let mut position = vec![None; imports.len()];
        let mut capsules = Vec::new();
        let mut modules = Vec::new();
        let mut names = BTreeMap::new();
        let loaded = report.graph.modules.into_iter().zip(report.capsules);
        for (graph_index, (loaded, capsule)) in loaded.enumerate() {
            let Some(capsule) = capsule else { continue };
            for (name, home) in &visible {
                if *home == loaded.name {
                    names.insert(name.clone(), (capsules.len(), OnceLock::new()));
                }
            }
            let dependencies = imports[graph_index]
                .iter()
                .filter_map(|&d| position[d])
                .collect();
            position[graph_index] = Some(capsules.len());
            modules.push(ModuleSource {
                files: loaded.files.into_iter().map(FileSource::new).collect(),
                dependencies,
            });
            capsules.push(capsule);
        }
        assert_eq!(capsules.len(), modules.len());
        Some((
            original,
            Self {
                program: Program::from_modules(capsules),
                modules,
                names,
                limits,
            },
        ))
    }

    pub(super) fn inspect(&self, name: &str) -> Option<&Json> {
        let (index, cached) = self.names.get(name)?;
        Some(cached.get_or_init(|| {
            let capsules = self.program.as_ref();
            let module = &capsules[*index];
            let source = &self.modules[*index];
            let files: Vec<&str> = source
                .files
                .iter()
                .map(|f| f.syntax.text.as_ref())
                .collect();
            let decls: Vec<Decl> = source
                .files
                .iter()
                .flat_map(|f| f.decls.iter().cloned())
                .collect();
            let dependencies: Vec<&CheckedSourceModule> =
                source.dependencies.iter().map(|&d| &capsules[d]).collect();
            let scope = QueryScope {
                module: module.name(),
                files: &files,
                dependencies: &dependencies,
                limits: self.limits.clone(),
            };
            let mut json = inspect_module(module, &decls, &scope, name);
            if json["found"] == true {
                json["defined_in"] = module.name().into();
            }
            if json["found"] == true
                && json["kind"] == "function"
                && let Some(value) = value_in_program(&self.program, *index, name)
            {
                json["value"] = value;
            }
            json
        }))
    }

    /// `name` as written in the module it is imported from, for what the checker does not
    /// describe (a trait, say).
    pub(super) fn declared(&self, name: &str) -> Option<Card> {
        let (index, _) = self.names.get(name)?;
        let file = self.modules[*index]
            .files
            .iter()
            .find(|f| f.decls.iter().any(|d| d.name == name))?;
        let mut card = declared(&file.written(), name)?;
        let decl = file.decls.iter().find(|d| d.name == name)?;
        card.container = Some(self.program.as_ref()[*index].name().to_owned());
        card.docs = doc_comment(&file.syntax.text, decl.start);
        Some(card)
    }
}

fn visible_names(syntax: &ast::SourceFile, module_name: &str) -> BTreeMap<String, String> {
    let mut visible = BTreeMap::new();
    for declaration in declarations(syntax) {
        visible.insert(declaration.name.clone(), module_name.to_owned());
        for member in declaration.members {
            visible.insert(member.name, module_name.to_owned());
        }
    }
    for item in &syntax.items {
        let Item::Import(import) = &item.value else {
            continue;
        };
        for entry in &import.entries {
            match &entry.source.value {
                ImportSource::Path => {}
                ImportSource::Current(name) => {
                    visible.insert(name.value.clone(), module_name.to_owned());
                }
                ImportSource::Module(path) => {
                    let home = path
                        .iter()
                        .map(|name| name.value.as_str())
                        .collect::<Vec<_>>()
                        .join(".");
                    for member in &entry.members {
                        if member.alias.is_none() && member.path.len() == 1 {
                            visible.insert(member.path[0].value.clone(), home.clone());
                        }
                    }
                }
            }
        }
    }
    visible
}
