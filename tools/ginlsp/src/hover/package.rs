use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use ast::{Item, SourceFile};
use ginterpreter::check::{Checked, package_checked};
use ginterpreter::inspect::{QueryScope, inspect_module, value_in_program};
use ginterpreter::source::{Decl, declarations};
use interpreter::Program;
use serde_json::Value as Json;
use typecheck::CheckedSourceModule;

use super::{Card, Union, Written, declared, inspect_card, unions};
use crate::analysis::package_root;
use crate::at::doc_comment;

pub(super) struct PackageHover {
    program: Program,
    modules: Vec<ModuleSource>,
    /// Each name the document sees: the module it is declared in, by index into `modules`,
    /// and the name it is declared by there.
    names: BTreeMap<String, (usize, String)>,
    /// What `inspect` says about each declaration of each module, built on first hover.
    inspections: BTreeMap<(usize, String), OnceLock<Json>>,
    /// The document's own module, by index into `modules`: only its files are named by a path.
    home: Option<usize>,
    limits: typecheck::Limits,
}

/// A checked module's files, as written, and the modules it imports, by index into `program`.
struct ModuleSource {
    files: Vec<FileSource>,
    dependencies: Vec<usize>,
    roots: Vec<String>,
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
        let visible = visible_names(
            syntax,
            &report.graph.modules[root_index].files,
            &module_name,
        );
        let mut original = package_checked(file, &report);
        original.flaws.retain(|flaw| flaw.file == file);
        original.warnings.retain(|flaw| flaw.file == file);
        original.holes.retain(|hole| hole.span.file == file);
        let imports = report.graph.imports;
        let mut position = vec![None; imports.len()];
        let mut capsules = Vec::new();
        let mut modules = Vec::new();
        let mut names = BTreeMap::new();
        let mut inspections = BTreeMap::new();
        let loaded = report.graph.modules.into_iter().zip(report.capsules);
        let mut home = None;
        for (graph_index, (loaded, capsule)) in loaded.enumerate() {
            let Some(capsule) = capsule else { continue };
            if graph_index == root_index {
                home = Some(capsules.len());
            }
            for (name, (home, declared)) in &visible {
                if *home == loaded.name {
                    names.insert(name.clone(), (capsules.len(), declared.clone()));
                }
            }
            let dependencies = imports[graph_index]
                .iter()
                .filter_map(|&d| position[d])
                .collect();
            position[graph_index] = Some(capsules.len());
            let files: Vec<FileSource> = loaded.files.into_iter().map(FileSource::new).collect();
            for decl in files.iter().flat_map(|file| &file.decls) {
                let members = decl.members.iter().map(|member| &member.name);
                for name in std::iter::once(&decl.name).chain(members) {
                    inspections.insert((capsules.len(), name.clone()), OnceLock::new());
                }
            }
            modules.push(ModuleSource {
                files,
                dependencies,
                roots: loaded.roots,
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
                inspections,
                home,
                limits,
            },
        ))
    }

    /// What `inspect` says about the name the document sees as `name`.
    pub(super) fn inspect(&self, name: &str) -> Option<&Json> {
        let (index, declared) = self.names.get(name)?;
        self.inspect_in(*index, declared)
    }

    /// What `inspect` says about `name`, declared in module `index`.
    fn inspect_in(&self, index: usize, name: &str) -> Option<&Json> {
        let cached = self.inspections.get(&(index, name.to_owned()))?;
        Some(cached.get_or_init(|| {
            let capsules = self.program.as_ref();
            let module = &capsules[index];
            let source = &self.modules[index];
            let files: Vec<&str> = source
                .files
                .iter()
                .map(|f| f.syntax.text.as_ref())
                .collect();
            let names: Vec<Option<String>> =
                source.files.iter().map(|f| f.syntax.name.clone()).collect();
            let decls: Vec<Decl> = source
                .files
                .iter()
                .flat_map(|f| f.decls.iter().cloned())
                .collect();
            let dependencies: Vec<&CheckedSourceModule> =
                source.dependencies.iter().map(|&d| &capsules[d]).collect();
            let roots: Vec<&str> = source.roots.iter().map(String::as_str).collect();
            let scope = QueryScope {
                module: module.name(),
                files: &files,
                names: &names,
                dependencies: &dependencies,
                roots: &roots,
                limits: self.limits.clone(),
            };
            let mut json = inspect_module(module, &decls, &scope, name);
            if json["found"] == true {
                json["defined_in"] = module.name().into();
            }
            if json["found"] == true
                && json["kind"] == "function"
                && let Some(value) = value_in_program(&self.program, index, name)
            {
                json["value"] = value;
            }
            json
        }))
    }

    /// `name` as written in the module it is imported from, for what the checker does not
    /// describe (a trait, say).
    pub(super) fn declared(&self, name: &str) -> Option<Card> {
        let (index, declared) = self.names.get(name)?;
        self.declared_in(*index, declared)
    }

    fn declared_in(&self, index: usize, name: &str) -> Option<Card> {
        let file = self.modules[index]
            .files
            .iter()
            .find(|f| f.decls.iter().any(|d| d.name == name))?;
        let mut card = declared(&file.written(), name)?;
        let decl = file.decls.iter().find(|d| d.name == name)?;
        card.container = Some(self.program.as_ref()[index].name().to_owned());
        card.docs = doc_comment(&file.syntax, decl.start);
        Some(card)
    }

    /// What the names of a path into a package name, `lib.util.five` or `app.math`: a
    /// declaration, a file of a module, a module, or a folder of modules. `None` when the
    /// path goes on past a declaration, as into a method.
    pub(super) fn path_card(&self, path: &[&str]) -> Option<Card> {
        let capsules = self.program.as_ref();
        let module = |dotted: &str| capsules.iter().position(|m| m.name() == dotted);
        let dotted = path.join(".");
        if let Some(index) = module(&dotted) {
            let stems: Vec<&str> = self.modules[index]
                .files
                .iter()
                .filter_map(|file| file.syntax.name.as_deref())
                .collect();
            let mut card = Card::new(dotted);
            card.notes
                .push(format!("A module of the files `{}`.", stems.join("`, `")));
            return Some(card);
        }
        let inside = format!("{dotted}.");
        if capsules.iter().any(|m| m.name().starts_with(&inside)) {
            let mut card = Card::new(dotted);
            card.notes.push(if path.len() == 1 {
                "A package.".to_owned()
            } else {
                "A folder of modules.".to_owned()
            });
            return Some(card);
        }
        let (name, parent) = path.split_last()?;
        let own_file = |index: usize, stem: &str| {
            let files = &self.modules[index].files;
            let file = files
                .iter()
                .find(|file| file.syntax.name.as_deref() == Some(stem));
            file.filter(|_| self.home == Some(index))
        };
        if let Some(index) = module(&parent.join(".")) {
            if let Some(card) = self.declaration_card(index, name) {
                return Some(card);
            }
            own_file(index, name)?;
            let mut card = Card::new(dotted);
            card.notes.push(format!(
                "The file `{name}.gin` of this module, `{}`.",
                parent.join(".")
            ));
            return Some(card);
        }
        let (stem, home) = parent.split_last()?;
        let index = module(&home.join("."))?;
        own_file(index, stem)?
            .decls
            .iter()
            .find(|d| d.name == *name)?;
        self.declaration_card(index, name)
    }

    fn declaration_card(&self, index: usize, name: &str) -> Option<Card> {
        let checked = self
            .inspect_in(index, name)
            .filter(|json| json["found"] == true)
            .map(|json| {
                let file = self.modules[index]
                    .files
                    .iter()
                    .find(|f| f.decls.iter().any(|d| d.name == name));
                let union =
                    file.and_then(|f| f.unions.iter().find(|u| u.name == name).map(|u| (f, u)));
                let mut card = inspect_card(json);
                if let Some((file, union)) = union.filter(|_| json["kind"] == "type") {
                    card.definition = union.definition(&file.syntax.text);
                }
                card
            });
        let written = self.declared_in(index, name)?;
        let mut card = checked.unwrap_or_else(|| Card::new(written.definition.clone()));
        card.container = written.container;
        card.docs = written.docs;
        Some(card)
    }
}

/// Each name `syntax` sees: the module it is declared in and the name it is declared by.
fn visible_names(
    syntax: &ast::SourceFile,
    files: &[ast::SourceFile],
    module_name: &str,
) -> BTreeMap<String, (String, String)> {
    let mut visible = BTreeMap::new();
    let own = |name: &str| (name.to_owned(), (module_name.to_owned(), name.to_owned()));
    for declaration in declarations(syntax) {
        visible.extend([own(&declaration.name)]);
        for member in declaration.members {
            visible.extend([own(&member.name)]);
        }
    }
    for item in &syntax.items {
        let Item::Destructure(destructure) = &item.value else {
            continue;
        };
        let (Some(path), Some(fields)) = (destructure.path(), destructure.pattern.value.fields())
        else {
            continue;
        };
        let home = path
            .iter()
            .map(|name| name.value.as_str())
            .collect::<Vec<_>>()
            .join(".");
        let own_file = home
            .strip_prefix(module_name)
            .and_then(|rest| rest.strip_prefix('.'))
            .is_some_and(|stem| files.iter().any(|file| file.name.as_deref() == Some(stem)));
        let home = if own_file {
            module_name.to_owned()
        } else {
            home
        };
        for (binder, field) in fields.named() {
            visible.insert(binder.value.clone(), (home.clone(), field.value.clone()));
        }
    }
    visible
}
