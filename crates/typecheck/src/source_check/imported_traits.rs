//! Traits across modules. A capsule keeps no files, but it keeps the tree of each trait
//! declaration it defines (the declaration alone: its required methods, `#infix` markers and
//! default bodies). An importer that names such a trait in a `use` line reads that tree into an
//! extra, non-exported file with its own file slot after the module's real files, so the trait
//! then behaves exactly as one declared in the importer: `Type has Trait` requires the
//! methods, default bodies are re-checked per providing type, and bodiless methods give the
//! `Trait.method` signatures a bound reads. Names a default body mentions resolve in the
//! importer, so it must import them too. A trait the importer does not name stays unknown.
use super::*;
use diagnostics::DiagnosticResult;
use imports::Dependency;
use interface_codec::Node;
use std::sync::Arc;

/// One trait a capsule defines: its name and its declaration.
#[derive(Debug, Clone)]
pub(super) struct ExportedTrait {
    pub(super) name: String,
    /// The declaration's tree (`syntax_nodes.rs`), with every type name that means something in
    /// the module that wrote it replaced by a unique spelling (`StepInCoreIter`), so that it
    /// means the same in any importer whatever the importer has in scope.
    pub(super) declaration: Arc<[Node]>,
    /// Each such spelling and the layout (in the defining module's table) it stands for.
    pub(super) names: Vec<(String, usize)>,
}

/// The module's files followed by one file per imported trait, and the work it took.
/// `None` when no module import names a trait, so the common module copies nothing.
pub(super) fn extend(
    files: &[SourceFile],
    dependencies: &[&modules::CheckedSourceModule],
) -> Result<(Option<Vec<SourceFile>>, usize, Vec<String>)> {
    let mut work = 0usize;
    let mut pulled: Vec<(usize, &ExportedTrait)> = Vec::new();
    for import in files.iter().flat_map(module_imports::module_imports) {
        let (Some(module), Some(fields)) = (import.dotted(), import.fields) else {
            continue;
        };
        work += module.len() + dependencies.len() + 1;
        let Some(index) = dependencies.iter().position(|d| d.name == module) else {
            continue;
        };
        for (_, name) in fields.named() {
            let traits = &dependencies[index].traits;
            work += traits.len() + 1;
            let Some(found) = traits.iter().find(|t| t.name == name.value) else {
                continue;
            };
            if !pulled
                .iter()
                .any(|(d, t)| *d == index && t.name == found.name)
            {
                pulled.push((index, found));
            }
        }
    }
    // A composed trait carries the declarations it composes with. Pull that closure from the
    // same capsule so callers need not enumerate implementation details in their imports.
    let mut read: Vec<SourceFile> = Vec::new();
    while let Some(&(dependency, found)) = pulled.get(read.len()) {
        if files.len() + pulled.len() >= SpanId::FILES_MAX as usize {
            return Err(Flaw::unexplained(SourceCheckError::Budget));
        }
        // Reading costs what the tree weighs, and copying what the files it joins do.
        let slot = files.len() + read.len();
        work += found.declaration.len() + slot;
        let file = syntax_nodes::read(&found.declaration, slot as u32)
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
        let Item::Type(declaration) = &file.items[0].value else {
            return Err(Flaw::unexplained(SourceCheckError::Malformed));
        };
        if let TypeBody::Has(members) = &declaration.body.value {
            for member in members {
                let TypeMember::Provision(name) = &member.value else {
                    continue;
                };
                let traits = &dependencies[dependency].traits;
                work += traits.len() + name.value.len() + 1;
                if let Some(component) = traits.iter().find(|t| t.name == name.value)
                    && !pulled
                        .iter()
                        .any(|(d, t)| *d == dependency && t.name == component.name)
                {
                    pulled.push((dependency, component));
                }
            }
        }
        read.push(file);
    }
    if read.is_empty() {
        // Looking for trait names is a scan of the `use` lines; it costs nothing unless one is found,
        // so a module that imports no trait is charged what it always was.
        return Ok((None, 0, Vec::new()));
    }
    let names = pulled.iter().map(|(_, found)| found.name.clone()).collect();
    let mut all = files.to_vec();
    all.append(&mut read);
    Ok((Some(all), work, names))
}

impl<'a> Checker<'a> {
    /// The tree of each trait this module declares itself (not those it imported), for the
    /// capsule to keep.
    pub(super) fn exported_traits(
        &mut self,
        own_files: usize,
        module: &str,
    ) -> Result<Vec<ExportedTrait>> {
        // `core.iter` -> `CoreIter`.
        let suffix: String = module
            .split(['.', '_'])
            .filter(|part| !part.is_empty())
            .map(|part| {
                let mut chars = part.chars();
                chars.next().map_or_else(String::new, |first| {
                    first.to_ascii_uppercase().to_string() + chars.as_str()
                })
            })
            .collect();
        let mut traits = Vec::new();
        for index in 0..self.module.traits.len() {
            let (declaration, item) = self.module.traits[index];
            if item.file() as usize >= own_files {
                continue;
            }
            let own = &declaration.name.value;
            let mut names: Vec<(String, usize)> = Vec::new();
            let mut looked_up = 0;
            // A name the trait declares itself, a trait, or anything this module does not know is
            // left as written.
            let nodes = syntax_nodes::write(declaration, &mut |name| {
                looked_up += 1;
                if name == own || self.module.traits.iter().any(|(t, _)| t.name.value == name) {
                    return None;
                }
                let (_, layout) = self
                    .module
                    .type_names
                    .iter()
                    .rev()
                    .find(|(known, _)| known == name)?;
                let resolved = format!("{name}In{suffix}");
                if !names.iter().any(|(known, _)| *known == resolved) {
                    names.push((resolved.clone(), *layout));
                }
                Some(resolved)
            });
            self.charge(nodes.len() + own.len())?;
            self.charge_product(looked_up, self.module.type_names.len() + 1)?;
            traits.push(ExportedTrait {
                name: own.clone(),
                declaration: nodes.into(),
                names,
            });
        }
        Ok(traits)
    }
}

impl<'a> Checker<'a> {
    /// A trait declared by a dependency is read in the dependency's scope: the names it
    /// mentions were respelled uniquely when the capsule was made, and each spelling is bound
    /// here to the very type the dependency meant, whatever this module has in scope. Binding
    /// them all costs nothing a module that uses no trait notices: nothing else can spell them.
    pub(super) fn import_trait_names(
        &mut self,
        dependencies: &[&CheckedSourceModule],
        remaps: &[Dependency],
    ) -> DiagnosticResult<()> {
        for (dependency, remap) in dependencies.iter().zip(remaps) {
            for source in &dependency.traits {
                self.charge(source.names.len() + 1)
                    .map_err(|error| self.failure(error, SpanId::INVALID))?;
                for (mangled, layout) in &source.names {
                    let Some(target) = remap.types.get(*layout) else {
                        continue;
                    };
                    if !self
                        .module
                        .type_names
                        .iter()
                        .any(|(name, found)| name == mangled && found == target)
                    {
                        self.module.type_names.push((mangled.clone(), *target));
                    }
                }
            }
        }
        Ok(())
    }
}
