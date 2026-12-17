//! What a module takes from its dependencies: the names its `use` lines select, and the
//! instances, functions and methods that come with them.
use super::*;
use diagnostics::DiagnosticResult;
use instances::{remap_function, remap_type};
use modules::Export;

pub(super) struct Dependency {
    instances: Vec<SourceType>,
    pub(super) types: Vec<usize>,
    functions: Rc<[usize]>,
}

impl<'a> Checker<'a> {
    pub(super) fn import_interface(
        &mut self,
        slot: usize,
        dependency: &CheckedSourceModule,
        imported: &mut std::collections::HashMap<contracts::Origin, usize>,
    ) -> Result<Dependency> {
        self.charge_interface(dependency)?;
        self.charge(dependency.accessors.len() * (self.accessors.len() + 1))?;
        for accessor in &dependency.accessors {
            if !self.accessors.contains(accessor) {
                self.accessors.push(accessor.clone());
            }
        }
        self.charge(dependency.plain_accessors.len() * (self.plain_accessors.len() + 1))?;
        for accessor in &dependency.plain_accessors {
            if !self.plain_accessors.contains(accessor) {
                self.plain_accessors.push(accessor.clone());
            }
        }
        let mut types = Vec::new();
        for layout in &dependency.layouts {
            self.charge(self.module.layouts.len())?;
            let index = self
                .module
                .layouts
                .iter()
                .position(|other| other.origin == layout.origin);
            let index = match index {
                Some(index) => index,
                None => {
                    self.interface_definition()?;
                    if layout.schema.parameters.len() > self.parameters_max as usize {
                        return Err(SourceCheckError::Budget);
                    }
                    let index = self.module.layouts.len();
                    self.module.layouts.push(layout.clone());
                    index
                }
            };
            types.push(index);
        }
        let instances = self.import_instances(dependency, &types)?;
        for (index, layout) in dependency.layouts.iter().enumerate() {
            // Every occurrence of an origin has the same already-validated layout.
            let target = types[index];
            self.charge(layout.schema.fields.len())?;
            for (field, source) in self.module.layouts[target]
                .schema
                .fields
                .iter_mut()
                .zip(&layout.schema.fields)
            {
                field.ty = remap_type(source.ty, &instances);
            }
            self.module.layouts[target].schema.variants = layout
                .schema
                .variants
                .iter()
                .map(|ty| remap_type(*ty, &instances))
                .collect();
        }
        let mut functions = Vec::new();
        for (position, function) in dependency.functions.iter().enumerate() {
            let origin = &dependency.function_origins[position];
            if let Some(&index) = imported.get(origin) {
                if function.body.is_some()
                    && self.module.functions[index]
                        .as_ref()
                        .is_some_and(|f| f.body.is_none())
                {
                    let mut function = function.clone();
                    remap_function(&mut function, &instances, Some(&types));
                    let own = self.module.functions.len() - self.module.imported.len();
                    self.module.imported[index - own] = (slot as u32, position as u32);
                    self.module.functions[index] = Some(Rc::new(function));
                }
                functions.push(index);
                continue;
            }
            self.interface_definition()?;
            if function.parameters.len() > self.parameters_max as usize {
                return Err(SourceCheckError::Budget);
            }
            let mut function = function.clone();
            remap_function(&mut function, &instances, Some(&types));
            functions.push(self.module.functions.len());
            imported.insert(origin.clone(), self.module.functions.len());
            self.module.imported.push((slot as u32, position as u32));
            self.module.functions.push(Some(Rc::new(function)));
        }
        let functions: Rc<[usize]> = functions.into();
        assert_eq!(self.module.function_remaps.len(), slot);
        self.module.function_remaps.push(Rc::clone(&functions));
        Ok(Dependency {
            instances,
            types,
            functions,
        })
    }

    fn interface_definition(&self) -> Result<()> {
        if self.module.layouts.len() + self.module.functions.len() >= self.definitions_max as usize
        {
            return Err(SourceCheckError::Budget);
        }
        Ok(())
    }

    fn import_instances(
        &mut self,
        dependency: &CheckedSourceModule,
        schemas: &[usize],
    ) -> Result<Vec<SourceType>> {
        let mut types = Vec::new();
        for instance in dependency.interface_instances() {
            self.charge(instance.arguments.len() + 1)?;
            let arguments = instance
                .arguments
                .iter()
                .map(|ty| remap_type(*ty, &types))
                .collect();
            let head = match instance.head {
                CheckedSourceInstanceHead::Nominal { schema } => {
                    CheckedSourceInstanceHead::Nominal {
                        schema: schemas[schema as usize] as u32,
                    }
                }
                head @ (CheckedSourceInstanceHead::Array { .. }
                | CheckedSourceInstanceHead::Slice
                | CheckedSourceInstanceHead::Sized
                | CheckedSourceInstanceHead::Sequence) => head,
            };
            types.push(self.intern_instance(head, arguments)?);
        }
        Ok(types)
    }

    fn charge_interface(&mut self, dependency: &CheckedSourceModule) -> Result<()> {
        self.charge(
            dependency.layouts.len()
                + dependency.functions.len()
                + dependency.interface_instances
                + dependency.exports.len(),
        )?;
        for layout in &dependency.layouts {
            layout.prepay(&mut self.remaining)?;
        }
        for function in &dependency.functions {
            function.prepay(&mut self.remaining)?;
        }
        for (name, _) in &dependency.exports {
            self.charge(name.len() + 1)?;
        }
        Ok(())
    }

    pub(super) fn import_names(
        &mut self,
        dependencies: &[&CheckedSourceModule],
        remaps: &[Dependency],
    ) -> DiagnosticResult<()> {
        let files = self.files;
        for item in files.iter().flat_map(|file| &file.items) {
            let Item::Import(import) = &item.value else {
                continue;
            };
            self.import_declaration(item.span_id, import, dependencies, remaps)
                .map_err(|error| self.failure(error, item.span_id))?;
        }
        Ok(())
    }

    fn import_declaration(
        &mut self,
        parent: SpanId,
        import: &'a Import,
        dependencies: &[&CheckedSourceModule],
        remaps: &[Dependency],
    ) -> Result<()> {
        self.charge(import.entries.len())?;
        for entry in &import.entries {
            self.child(parent, entry.span_id)?;
            self.child(entry.span_id, entry.source.span_id)?;
            if matches!(entry.source.value, ImportSource::Current(_)) && entry.alias.is_none() {
                continue;
            }
            if entry.alias.is_some() || entry.members.is_empty() {
                return Err(SourceCheckError::Unsupported);
            }
            let ImportSource::Module(path) = &entry.source.value else {
                return Err(SourceCheckError::Unsupported);
            };
            let module = self.module_path(path, entry.source.span_id)?;
            self.charge_product(dependencies.len(), module.len() + 1)?;
            let index = dependencies
                .iter()
                .position(|dependency| dependency.name == module)
                .ok_or(SourceCheckError::UnknownName)?;
            self.import_members(entry, index, dependencies[index], &remaps[index])?;
        }
        Ok(())
    }

    fn module_path(&mut self, path: &'a [Name], parent: SpanId) -> Result<String> {
        self.charge(path.len())?;
        let mut output = String::new();
        for component in path {
            self.child(parent, component.span_id)?;
            let component = self.name(component)?;
            self.charge(component.len() + 1)?;
            if !output.is_empty() {
                output.push('.');
            }
            output.push_str(component);
        }
        self.token(parent, &output)?;
        Ok(output)
    }

    fn import_members(
        &mut self,
        entry: &'a Spanned<ImportEntry>,
        slot: usize,
        dependency: &CheckedSourceModule,
        remap: &Dependency,
    ) -> Result<()> {
        self.charge(entry.members.len())?;
        for member in &entry.members {
            self.child(entry.span_id, member.span_id)?;
            if member.alias.is_some() || member.path.len() != 1 {
                return Err(SourceCheckError::Unsupported);
            }
            self.child(member.span_id, member.path[0].span_id)?;
            let name = self.name(&member.path[0])?;
            // A trait comes as its own declaration (see `imported_traits`), not as a symbol.
            self.charge_product(dependency.traits.len(), name.len() + 1)?;
            if dependency.traits.iter().any(|t| t.name == name) {
                continue;
            }
            let symbol = self.intern(name)?;
            if self.module.imported_names.get(&symbol) == Some(&slot) {
                continue;
            }
            self.unique_symbol(name)?;
            self.module.imported_names.insert(symbol, slot);
            self.charge_product(dependency.aliases.len(), name.len() + 1)?;
            if let Some((_, ty)) = dependency.aliases.iter().find(|(other, _)| other == name) {
                let ty = remap_type(*ty, &remap.instances);
                self.reserve_name(name)?;
                self.module.aliases.push(aliases::Alias {
                    name: name.to_owned(),
                    expression: None,
                    ty: Some(ty),
                    active: false,
                    span: entry.span_id,
                });
                continue;
            }
            self.charge_product(dependency.constants.len(), name.len() + 1)?;
            if dependency.constants.iter().any(|(other, _)| other == name) {
                self.import_constant(name, &dependency.constants)?;
                continue;
            }
            self.charge_product(dependency.exports.len(), name.len() + 1)?;
            let Some(export) = dependency
                .exports
                .iter()
                .find(|(other, _)| other == name)
                .map(|(_, export)| *export)
            else {
                // Not a type or function: a constant of the dependency, as its number.
                self.import_constant(name, &dependency.constants)?;
                continue;
            };
            self.charge(name.len() + 1)?;
            match export {
                Export::Type(index) => {
                    self.module
                        .type_names
                        .push((name.to_owned(), remap.types[index]));
                    self.import_methods(name, dependency, remap)?;
                }
                Export::Function(index) => {
                    self.import_unworked(name, &dependency.unworked);
                    self.module
                        .function_names
                        .push((name.to_owned(), remap.functions[index]));
                }
            }
        }
        Ok(())
    }

    /// The methods of an imported type, `Type.name`, come with it: they are what its values
    /// are called on, and a type whose methods stayed behind could be named but not used. A
    /// function imported alone brings none, since the type it mentions is then not named
    /// here. The scan is uncharged and each method registered is charged, so a module that
    /// imports types without methods costs what it always did.
    fn import_methods(
        &mut self,
        name: &str,
        dependency: &CheckedSourceModule,
        remap: &Dependency,
    ) -> Result<()> {
        for (qualified, export) in &dependency.exports {
            let Export::Function(index) = export else {
                continue;
            };
            let method = qualified
                .strip_prefix(name)
                .and_then(|rest| rest.strip_prefix('.'));
            if method.is_none_or(|method| method.is_empty() || method.contains('.')) {
                continue;
            }
            self.unique_symbol(qualified)?;
            self.charge(qualified.len() + 2)?;
            self.module
                .function_names
                .push((qualified.clone(), remap.functions[*index]));
        }
        Ok(())
    }
}
