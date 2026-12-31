//! Protected checked snapshots. No dependency AST is retained. The recorded bodies of a
//! module's own functions are, as shared immutable data, so an importer can evaluate a call
//! whose arguments are all known (the compile-time evaluation rule) instead of emitting it.
use super::forwarding;
use super::*;
use diagnostics::DiagnosticResult;

/// An immutable, body-verified dependency capsule. Raw checked-file data cannot create one.
#[derive(Debug)]
pub struct CheckedSourceModule {
    pub(super) name: String,
    pub(super) checked: CheckedSourceFile,
    /// How many of `checked.instances` an importer sees; the rest are named only by this
    /// module's bodies, for lowering them.
    pub(super) interface_instances: usize,
    pub(super) layouts: Vec<contracts::Layout>,
    pub(super) functions: Vec<calls::Function>,
    pub(super) function_origins: Vec<contracts::Origin>,
    pub(super) exports: Vec<(String, Export)>,
    /// The module's constants as the numbers they evaluated to.
    pub(super) constants: Vec<(String, I256)>,
    /// The module's constants whose run stopped, and why.
    pub(super) unworked: Vec<(String, String)>,
    /// The module's type aliases and the types they stand for.
    pub(super) aliases: Vec<(String, SourceType)>,
    pub(super) homes: homes::Homes,
    /// The declarations of the traits this module defines, for importers that name them.
    pub(super) traits: Vec<imported_traits::ExportedTrait>,
    /// Inline nullary accessors of this module's types and its dependencies': (type, method,
    /// field), so a claim in an importer can name `x.initialized_count` (see `numbers.rs`).
    pub(super) accessors: Vec<(String, String, String)>,
    /// Those accessors that are exactly `return self.field` (read as the field itself).
    pub(super) plain_accessors: Vec<(String, String)>,
}

impl CheckedSourceModule {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn checked(&self) -> &CheckedSourceFile {
        &self.checked
    }

    /// The type instances an importer sees: those its signatures and declarations name.
    pub fn interface_instances(&self) -> &[CheckedSourceInstance] {
        &self.checked.instances[..self.interface_instances]
    }

    /// The module's constants as the numbers they evaluated to (folded at check time).
    pub fn constants(&self) -> &[(String, I256)] {
        &self.constants
    }

    /// The module's type aliases and the types they stand for.
    pub fn aliases(&self) -> &[(String, SourceType)] {
        &self.aliases
    }

    #[cfg(test)]
    pub(super) fn summaries(&self, name: &str) -> &[summaries::Summary] {
        &self
            .functions
            .iter()
            .find(|f| f.signature.name == name)
            .unwrap()
            .summaries
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) enum Export {
    Type(usize),
    Function(usize),
}

/// Verify a named source snapshot against already-verified dependency capsules.
///
/// Only explicit selected-name imports are supported; this API never loads files.
/// Entry contracts are call-site goals, and dependency calls use body-derived
/// origins rather than rechecking or retaining the dependency's source body.
/// A fresh nominal origin is allocated for this verification, independently of
/// the module's display name. Duplicate or self dependency names are rejected.
pub fn check_module(
    name: &str,
    source: &SourceFile,
    dependencies: &[&CheckedSourceModule],
    limits: crate::Limits,
) -> std::result::Result<CheckedSourceModule, SourceCheckError> {
    check_module_diagnostic(name, source, dependencies, limits).map_err(|failure| failure.error)
}

/// Verify one module spread over several files, in the given order.
///
/// File `index` must have been parsed with `parser::parse_file(.., index, ..)` so
/// that its span ids name it; a file parsed for another slot is rejected as malformed.
/// All files share one declaration namespace, and every other rule is that of
/// [`check_module`]. Failures name the file by index in [`SourceCheckFailure::file`].
pub fn check_module_files(
    name: &str,
    files: &[SourceFile],
    dependencies: &[&CheckedSourceModule],
    limits: crate::Limits,
) -> std::result::Result<CheckedSourceModule, SourceCheckError> {
    check_module_files_diagnostic(name, files, dependencies, &[], limits)
        .map_err(|failure| failure.error)
}

/// [`check_module_files`] with the first failure located in its file. `roots` are the names
/// a path into a package begins with, the package's own and its dependencies': no name in
/// the module may be one of them.
pub fn check_module_files_diagnostic(
    name: &str,
    files: &[SourceFile],
    dependencies: &[&CheckedSourceModule],
    roots: &[&str],
    limits: crate::Limits,
) -> DiagnosticResult<CheckedSourceModule> {
    if name.is_empty() {
        return Err(SourceCheckFailure::bare(SourceCheckError::Malformed));
    }
    check(name, files, dependencies, roots, limits)
}

/// Verify a named snapshot with optional first-failure context in `source`.
///
/// Dependencies remain source-free capsules. Module-name and dependency-list
/// failures are unlocated; declaration/import contexts never refer to dependencies.
/// Acceptance and work limits are identical to [`check_module`].
pub fn check_module_diagnostic(
    name: &str,
    source: &SourceFile,
    dependencies: &[&CheckedSourceModule],
    limits: crate::Limits,
) -> DiagnosticResult<CheckedSourceModule> {
    if name.is_empty() {
        return Err(SourceCheckFailure::bare(SourceCheckError::Malformed));
    }
    check(
        name,
        std::slice::from_ref(source),
        dependencies,
        &[],
        limits,
    )
}

/// Every top-level item of file `index` must carry ids that name file `index`.
fn files_name_themselves(files: &[SourceFile]) -> bool {
    files.iter().enumerate().all(|(index, file)| {
        file.items
            .iter()
            .all(|item| item.span_id.file() as usize == index)
    })
}

pub(super) fn check(
    name: &str,
    files: &[SourceFile],
    dependencies: &[&CheckedSourceModule],
    roots: &[&str],
    limits: crate::Limits,
) -> DiagnosticResult<CheckedSourceModule> {
    check_files(name, files, dependencies, roots, limits).map_err(|mut failure| {
        // A failure inside an imported trait's extra file names no file of this module.
        if failure.file.is_some_and(|file| file >= files.len()) {
            failure.file = None;
            failure.span = None;
            failure.culprit = None;
        }
        failure
    })
}

fn check_files(
    name: &str,
    files: &[SourceFile],
    dependencies: &[&CheckedSourceModule],
    roots: &[&str],
    limits: crate::Limits,
) -> DiagnosticResult<CheckedSourceModule> {
    if files.is_empty() || files.len() >= ast::SpanId::FILES_MAX as usize {
        return Err(SourceCheckFailure::bare(SourceCheckError::Malformed));
    }
    if !files_name_themselves(files) {
        return Err(SourceCheckFailure::bare(SourceCheckError::Malformed));
    }
    // Only calls are checked, so templates are written out first. A written one is spelled
    // with `\(`; a tree built directly may hold one anyway.
    let holds_templates = |file: &SourceFile| !file.is_written() || file.text.contains("\\(");
    let lowered = files.iter().any(holds_templates).then(|| {
        let mut lowered = files.to_vec();
        lowered.iter_mut().for_each(SourceFile::lower_templates);
        lowered
    });
    let files: &[SourceFile] = lowered.as_deref().unwrap_or(files);
    if files.iter().any(|file| file.span_table.overflowed()) {
        return Err(SourceCheckFailure::bare(SourceCheckError::Malformed));
    }
    let modules: Vec<&str> = dependencies.iter().map(|d| d.name.as_str()).collect();
    let qualified = module_imports::qualify(files, name, &modules);
    let files: &[SourceFile] = qualified.files.as_deref().unwrap_or(files);
    let (extended, trait_work, imported) = imported_traits::extend(files, dependencies)
        .map_err(|flaw| SourceCheckFailure::bare(flaw.kind))?;
    let all: &[SourceFile] = extended.as_deref().unwrap_or(files);
    let calls = forwarding::calls(all);
    let mut checker = Checker::new_module(all, limits.clone());
    checker.dependencies = dependencies;
    checker
        .charge(trait_work)
        .map_err(|flaw| checker.unplaced(flaw))?;
    checker
        .intern_files()
        .map_err(|flaw| checker.unplaced(flaw))?;
    checker
        .module_names(name, dependencies)
        .map_err(|flaw| checker.unplaced(flaw))?;
    let item_count = checker.item_count();
    checker
        .charge(item_count)
        .map_err(|flaw| checker.unplaced(flaw))?;
    if item_count > limits.definitions_max as usize {
        return Err(SourceCheckFailure::bare(SourceCheckError::Budget));
    }
    let roots: std::collections::HashSet<&str> = roots.iter().copied().collect();
    checker.file_visibility(name, files.len(), &qualified.through_files, &roots)?;
    checker.collect()?;
    checker.prepare_layouts()?;
    let mut bindings = checker.function_declarations()?;
    let mut remaps = Vec::new();
    let mut imported_functions = std::collections::HashMap::new();
    for (slot, dependency) in dependencies.iter().enumerate() {
        remaps.push(
            checker
                .import_interface(slot, dependency, &mut imported_functions)
                .map_err(|flaw| checker.unplaced(flaw))?,
        );
    }
    checker.import_names(name, files.len(), dependencies, &remaps, &qualified.used)?;
    checker.name_through_files(&qualified.through_files)?;
    checker.import_trait_names(dependencies, &remaps)?;
    checker
        .sort_symbols()
        .map_err(|flaw| checker.unplaced(flaw))?;
    checker
        .index_symbols()
        .map_err(|flaw| checker.unplaced(flaw))?;
    checker
        .forward_bodies(&mut bindings, &calls)
        .map_err(|flaw| checker.unplaced(flaw))?;
    checker.evaluate_constants()?;
    checker.declare_union_variants()?;
    let schemas = checker.validate_source_schemas()?;
    checker.compile_layouts(schemas);
    checker.resolve_number_cases()?;
    checker.resolve_variant_payloads()?;
    checker.validate_unrestricted()?;
    checker.validate_layouts()?;
    checker.resolve_later_terms(&bindings, limits.parameters_max)?;
    checker.validate_layout_claims()?;
    checker.resolve_aliases()?;
    let graph = checker.call_graph(&bindings)?;
    checker.check_bodies(&bindings, &graph, limits.parameters_max)?;
    checker.fold_codes(&bindings)?;
    let traits = checker
        .exported_traits(files.len(), name)
        .map_err(|flaw| checker.unplaced(flaw))?;
    let mut module = checker
        .finish_module(name, bindings.len(), dependencies)
        .map_err(|flaw| SourceCheckFailure::bare(flaw.kind))?;
    module.traits = traits;
    module.homes = homes::Homes::of(&module, name, dependencies);
    // An imported trait's extra file is the importer's own copy: it is neither re-exported nor
    // a place an author can be pointed to.
    for trait_name in &imported {
        let prefix = format!("{trait_name}.");
        module
            .exports
            .retain(|(export, _)| !export.starts_with(&prefix));
    }
    module
        .checked
        .notes
        .retain(|note| note.file.is_none_or(|file| file < files.len()));
    Ok(module)
}

impl<'a> Checker<'a> {
    pub(super) fn cached_source_type(&mut self, key: (usize, bool)) -> Result<Option<SourceType>> {
        let Some(cache) = &self.replay.type_cache else {
            return Ok(None);
        };
        self.charge((usize::BITS - cache.len().leading_zeros()) as usize + 1)?;
        let cache = self.replay.type_cache.as_ref().unwrap();
        Ok(cache
            .binary_search_by_key(&key, |entry| entry.0)
            .ok()
            .map(|index| cache[index].1))
    }

    pub(super) fn cache_source_type(&mut self, key: (usize, bool), ty: SourceType) -> Result<()> {
        if let Some(cache) = &self.replay.type_cache {
            self.charge(cache.len() + 1)?;
            let cache = self.replay.type_cache.as_mut().unwrap();
            let index = cache
                .binary_search_by_key(&key, |entry| entry.0)
                .unwrap_err();
            cache.insert(index, (key, ty));
        }
        Ok(())
    }

    fn sort_symbols(&mut self) -> Result<()> {
        self.absorb_tables()?;
        for symbols in [&mut self.module.type_names, &mut self.module.function_names] {
            let comparisons = (usize::BITS - symbols.len().leading_zeros()) as usize;
            for (name, _) in symbols.iter() {
                let work = comparisons
                    .checked_mul(name.len() + 1)
                    .ok_or_else(|| Flaw::unexplained(SourceCheckError::Budget))?;
                prepay(&mut self.remaining, work)?;
            }
            symbols.sort_by(|left, right| left.0.cmp(&right.0));
        }
        Ok(())
    }

    /// The method `Type.name`, found by binary search of the sorted function symbols.
    pub(super) fn lookup_method(&mut self, owner: &str, method: &str) -> Result<Option<usize>> {
        if let Some(found) = self.indexed_method(owner, method)? {
            return Ok(found);
        }
        let qualified = format!("{owner}.{method}");
        let count = self.module.function_names.len();
        let comparisons = usize::BITS - count.leading_zeros();
        self.charge_product(comparisons as usize + 1, qualified.len() + 1)?;
        let symbols = &self.module.function_names;
        Ok(symbols
            .binary_search_by(|(other, _)| other.as_str().cmp(qualified.as_str()))
            .ok()
            .map(|index| symbols[index].1))
    }

    pub(super) fn lookup_symbol(&mut self, name: &'a str, function: bool) -> Result<Option<usize>> {
        let symbol = self.source_symbol(name)?;
        let key = (symbol, function);
        if let Some(cache) = &self.replay.symbol_cache
            && let Some(found) = cache.get(&key)
        {
            return Ok(*found);
        }
        let result = match self.indexed_symbol(symbol, function)? {
            Some(found) => found,
            None => self.searched_symbol(name, function)?,
        };
        if let Some(cache) = &mut self.replay.symbol_cache {
            cache.insert(key, result);
        }
        Ok(result)
    }

    /// `name` by binary search of the sorted table: what the index leaves undecided.
    pub(super) fn searched_symbol(&mut self, name: &str, function: bool) -> Result<Option<usize>> {
        let count = if function {
            self.module.function_names.len()
        } else {
            self.module.type_names.len()
        };
        let comparisons = usize::BITS - count.leading_zeros();
        self.charge_product(comparisons as usize + 1, name.len() + 1)?;
        let symbols = if function {
            &self.module.function_names
        } else {
            &self.module.type_names
        };
        Ok(symbols
            .binary_search_by(|(other, _)| other.as_str().cmp(name))
            .ok()
            .map(|index| symbols[index].1))
    }

    fn module_names(&mut self, name: &str, dependencies: &[&CheckedSourceModule]) -> Result<()> {
        self.charge(name.len() + dependencies.len())?;
        if !name.is_empty() && !name.split('.').all(identifier) {
            return Err(Flaw::unexplained(SourceCheckError::Malformed));
        }
        for (index, dependency) in dependencies.iter().enumerate() {
            self.charge(dependency.name.len() + 1)?;
            if dependency.name == name {
                return Err(Flaw::unexplained(SourceCheckError::Duplicate));
            }
            for previous in &dependencies[..index] {
                self.charge(dependency.name.len() + 1)?;
                if previous.name == dependency.name {
                    return Err(Flaw::unexplained(SourceCheckError::Duplicate));
                }
            }
        }
        Ok(())
    }

    fn finish_module(
        mut self,
        name: &str,
        count: usize,
        dependencies: &[&CheckedSourceModule],
    ) -> Result<CheckedSourceModule> {
        let interface_instances = self.compact_instances()?;
        self.charge(
            self.module.layouts.len()
                + self.module.instances.len()
                + self.module.functions.len()
                + count,
        )?;
        let mut aggregates = Vec::new();
        let mut exports = Vec::new();
        for index in 0..self.module.layouts.len() {
            self.charge_layout_copy(index)?;
            aggregates.push(self.module.layouts[index].schema.clone());
            if index < self.module.schemas.len() {
                let name = self.module.schemas[index].name.value.clone();
                exports.push((name, Export::Type(index)));
            }
        }
        let mut codes = std::mem::take(&mut self.module.codes);
        let mut functions = Vec::new();
        let mut checked_functions = Vec::new();
        let mut bodies = Vec::new();
        let mut declines = Vec::new();
        let mut folds = Vec::new();
        for index in 0..self.module.functions.len() {
            self.charge(1)?;
            let function = self.module.functions[index]
                .take()
                .ok_or_else(|| Flaw::unexplained(SourceCheckError::MissingBody))?;
            let mut function = Rc::try_unwrap(function)
                .map_err(|_| Flaw::unexplained(SourceCheckError::Malformed))?;
            if let Some(at) = codes.iter().position(|(target, _)| *target == index) {
                function.signature.code = Some(codes.swap_remove(at).1);
            }
            function.signature.provided_by = self
                .module
                .provided_from
                .iter()
                .find(|(at, _)| *at == index)
                .map(|(_, trait_name)| trait_name.clone());
            if index < count {
                calls::prepay_signature(&function.signature, &mut self.remaining)?;
                self.charge(function.signature.name.len())?;
                // A private method stays in this module: importers never see it.
                if !function.signature.private {
                    exports.push((function.signature.name.clone(), Export::Function(index)));
                }
                checked_functions.push(function.signature.clone());
                if let Some(decline) = function.decline.clone() {
                    declines.push((index as u32, decline));
                }
                folds.extend(function.folds.iter().map(|callee| (index as u32, *callee)));
                // The published file keeps a copy; the capsule keeps the shared body.
                bodies.push(function.body.as_deref().cloned());
            } else {
                // A transitive import's body refers to its defining module's function
                // table, which an importer cannot resolve, so it is not carried.
                function.body = None;
            }
            functions.push(function);
        }
        let constants = self.exported_constants();
        let unworked = self.unworked_constants();
        let aliases = self.exported_aliases();
        let function_origins = (0..count)
            .map(|declaration| contracts::Origin {
                module: self.module.origin.clone(),
                declaration,
            })
            .chain(self.module.imported.iter().map(|&(slot, position)| {
                dependencies[slot as usize].function_origins[position as usize].clone()
            }))
            .collect();
        let instances = self
            .module
            .instances
            .into_iter()
            .map(|instance| CheckedSourceInstance {
                head: instance.head,
                arguments: instance.arguments,
            })
            .collect();
        Ok(CheckedSourceModule {
            name: name.to_owned(),
            interface_instances,
            checked: CheckedSourceFile {
                entry: self.module.entry.map(|entry| entry as u32),
                functions: checked_functions,
                bodies,
                aggregates,
                instances,
                notes: self.module.notes,
                declines,
                folds,
            },
            layouts: self.module.layouts,
            accessors: self.accessors.clone(),
            plain_accessors: self.plain_accessors.clone(),
            functions,
            function_origins,
            exports,
            constants,
            unworked,
            aliases,
            homes: homes::Homes {
                imported: self.module.imported,
                own: count,
                ..homes::Homes::default()
            },
            traits: Vec::new(),
        })
    }

    fn charge_layout_copy(&mut self, index: usize) -> Result<()> {
        self.module.layouts[index].prepay(&mut self.remaining)
    }
}

fn identifier(name: &str) -> bool {
    name.as_bytes()
        .first()
        .is_some_and(|byte| byte.is_ascii_alphabetic() || *byte == b'_')
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unchecked_function_does_not_leave_what_is_checked_after_it_unchecked() {
        let files = [parser::parse_strict(concat!(
            "#unrestricted\nCell is in 0 to 9\n",
            "#unrestricted\nAddress is in 0 to 18446744073709551615\n",
            "#unchecked\npoke(address Address):\n  view: address as mut [Cell; 1]\n  view.[0] :: 1\n  return\n",
        ))
        .unwrap()];
        let limits = crate::Limits::default();
        let mut checker = Checker::new_module(&files, limits.clone());
        checker.intern_files().unwrap();
        checker.module_names("app", &[]).unwrap();
        checker
            .file_visibility("", 1, &[], &Default::default())
            .unwrap();
        checker.collect().unwrap();
        checker.prepare_layouts().unwrap();
        let bindings = checker.function_declarations().unwrap();
        checker.import_names("", 1, &[], &[], &[]).unwrap();
        checker.import_trait_names(&[], &[]).unwrap();
        checker.sort_symbols().unwrap();
        checker.index_symbols().unwrap();
        checker.evaluate_constants().unwrap();
        checker.declare_union_variants().unwrap();
        let schemas = checker.validate_source_schemas().unwrap();
        checker.compile_layouts(schemas);
        checker.resolve_number_cases().unwrap();
        checker.resolve_variant_payloads().unwrap();
        checker.validate_unrestricted().unwrap();
        checker.validate_layouts().unwrap();
        checker
            .resolve_later_terms(&bindings, limits.parameters_max)
            .unwrap();
        checker.validate_layout_claims().unwrap();
        checker.resolve_aliases().unwrap();
        let graph = checker.call_graph(&bindings).unwrap();
        checker
            .check_bodies(&bindings, &graph, limits.parameters_max)
            .unwrap();
        // The marker accepted the view inside `poke`; nothing checked after it is accepted.
        assert!(!checker.unchecked);
    }
}
