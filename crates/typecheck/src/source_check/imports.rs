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
                        return Err(Flaw::unexplained(SourceCheckError::Budget));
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
                return Err(Flaw::unexplained(SourceCheckError::Budget));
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
            return Err(Flaw::unexplained(SourceCheckError::Budget));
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
                | CheckedSourceInstanceHead::Sequence
                | CheckedSourceInstanceHead::Function) => head,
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
        module: &str,
        count: usize,
        dependencies: &[&CheckedSourceModule],
        remaps: &[Dependency],
        qualified: &[bool],
    ) -> DiagnosticResult<()> {
        let files = self.files;
        for import in files.iter().flat_map(module_imports::module_imports) {
            let span = import.span;
            self.import_declaration(
                &import,
                &files[..count.min(files.len())],
                module,
                dependencies,
                remaps,
            )
            .map_err(|error| self.failure(error, span))?;
        }
        for (slot, dependency) in dependencies.iter().enumerate() {
            if !qualified[slot] {
                continue;
            }
            self.import_qualified(dependency, &remaps[slot])
                .map_err(|flaw| self.unplaced(flaw))?;
        }
        Ok(())
    }

    /// Every declaration of a dependency by its full path, `core.memory.Region`, as a written
    /// `core.memory.Region` reads it (see `module_imports::qualify`).
    fn import_qualified(
        &mut self,
        dependency: &CheckedSourceModule,
        remap: &Dependency,
    ) -> Result<()> {
        let module = &dependency.name;
        for (name, export) in &dependency.exports {
            self.charge_product(dependency.constants.len(), name.len() + 1)?;
            if dependency.constants.iter().any(|(other, _)| other == name) {
                continue;
            }
            let qualified = format!("{module}.{name}");
            self.charge(qualified.len() + 1)?;
            self.unique_symbol(&qualified)?;
            match export {
                Export::Type(index) => {
                    self.module
                        .type_names
                        .push((qualified, remap.types[*index]));
                }
                Export::Function(index) => {
                    self.import_unworked(&qualified, name, &dependency.unworked);
                    self.module
                        .function_names
                        .push((qualified, remap.functions[*index]));
                    // A method is found by its type's own name, `Pair.sum`, as the type's
                    // values are what it is called on; one imported by name is there already.
                    if name.contains('.')
                        && !self
                            .module
                            .function_names
                            .iter()
                            .any(|(other, _)| other == name)
                    {
                        self.charge(name.len() + 1)?;
                        self.unique_symbol(name)?;
                        self.module
                            .function_names
                            .push((name.clone(), remap.functions[*index]));
                    }
                }
            }
        }
        for (name, _) in &dependency.constants {
            let qualified = format!("{module}.{name}");
            self.charge(qualified.len() + 1)?;
            self.import_constant(&qualified, name, &dependency.constants)?;
        }
        for (name, ty) in &dependency.aliases {
            let qualified = format!("{module}.{name}");
            self.charge(qualified.len() + 1)?;
            self.reserve_name(&qualified)?;
            self.module.aliases.push(aliases::Alias {
                name: qualified,
                expression: None,
                ty: Some(remap_type(*ty, &remap.instances)),
                active: false,
                span: SpanId::INVALID,
            });
        }
        Ok(())
    }

    /// `core.memory.pointer.Address` written in `core.memory`: the declaration `Address` known by
    /// that name too, and its methods by `core.memory.pointer.Address.method`.
    pub(super) fn name_through_files(
        &mut self,
        through: &[module_imports::ThroughFile],
    ) -> DiagnosticResult<()> {
        let mut done: Vec<&str> = Vec::new();
        for written in through {
            let (path, own) = (written.path.as_str(), written.name.as_str());
            self.charge(done.len() + path.len() + 1)
                .map_err(|flaw| self.unplaced(flaw))?;
            if done.contains(&path) {
                continue;
            }
            done.push(path);
            let span = written.span;
            self.reserve_name(path)
                .map_err(|error| self.failure(error, span))?;
            let method = format!("{own}.");
            let types: Vec<usize> = self
                .module
                .type_names
                .iter()
                .filter(|(name, _)| name == own)
                .map(|(_, id)| *id)
                .collect();
            let functions: Vec<(String, usize)> = self
                .module
                .function_names
                .iter()
                .filter_map(|(name, id)| {
                    if name == own {
                        Some((path.to_owned(), *id))
                    } else {
                        name.strip_prefix(&method)
                            .map(|rest| (format!("{path}.{rest}"), *id))
                    }
                })
                .collect();
            let aliases: Vec<aliases::Alias<'a>> = self
                .module
                .aliases
                .iter()
                .filter(|alias| alias.name == own)
                .map(|alias| aliases::Alias {
                    name: path.to_owned(),
                    expression: alias.expression,
                    ty: alias.ty,
                    active: false,
                    span: alias.span,
                })
                .collect();
            self.charge(
                self.module.type_names.len()
                    + self.module.function_names.len()
                    + self.module.aliases.len(),
            )
            .map_err(|flaw| self.unplaced(flaw))?;
            let constant = self.module.constants.name_through_file(path, own);
            let found =
                !types.is_empty() || !functions.is_empty() || !aliases.is_empty() || constant;
            if !found {
                let flaw = self.miswritten(
                    SourceCheckError::UnknownName,
                    SourceCheckCode::UnknownName,
                    format!("`{path}` names nothing declared in that file"),
                    "check the name, or declare it in that file",
                );
                return Err(self.failure(flaw, span));
            }
            self.module
                .type_names
                .extend(types.into_iter().map(|id| (path.to_owned(), id)));
            self.module.function_names.extend(functions);
            self.module.aliases.extend(aliases);
        }
        Ok(())
    }

    /// `core.memory use Region, carve`: names taken from a module's declarations.
    /// `core.memory.pointer` from another file of `core.memory` is that file, whose names are
    /// already shared; `visibility` checks that each was declared there.
    fn import_declaration(
        &mut self,
        import: &module_imports::ModuleImport<'a>,
        own: &[SourceFile],
        module: &str,
        dependencies: &[&CheckedSourceModule],
        remaps: &[Dependency],
    ) -> Result<()> {
        let (Some(path), Some(fields)) = (&import.path, import.fields) else {
            let detail = "only a module path, like `core.memory`, comes before `use`".to_owned();
            return Err(self.explain(
                SourceCheckError::Unsupported,
                SourceCheckCode::InvalidImport,
                detail,
                explain::Support::Fix("write it as `core.memory use Name`".to_owned()),
            ));
        };
        self.charge(fields.binders.value.len())?;
        if import.is_self() {
            let detail = format!(
                "a file of this module is named by its path, `{module}.file use Name`, not by `self`"
            );
            return Err(self.explain(
                SourceCheckError::Unsupported,
                SourceCheckCode::InvalidImport,
                detail,
                explain::Support::Fix(format!("write `{module}.file use Name`")),
            ));
        }
        if import.sibling(module, own).is_some() {
            if fields.selectors.iter().any(Option::is_some) {
                let detail = "a name of this module is not renamed".to_owned();
                return Err(self.explain(
                    SourceCheckError::Unsupported,
                    SourceCheckCode::InvalidImport,
                    detail,
                    explain::Support::Fix("import it under its own name".to_owned()),
                ));
            }
            return Ok(());
        }
        let module = self.module_path(path)?;
        self.charge_product(dependencies.len(), module.len() + 1)?;
        let index = dependencies
            .iter()
            .position(|dependency| dependency.name == module)
            .ok_or_else(|| {
                self.explain(
                    SourceCheckError::UnknownName,
                    SourceCheckCode::UnknownModule,
                    format!("there is no module `{module}` to import from"),
                    explain::Support::Fix(
                        "check the name, or add the package that has it".to_owned(),
                    ),
                )
            })?;
        self.import_members(
            import.span,
            fields,
            index,
            dependencies[index],
            &remaps[index],
        )
    }

    fn module_path(&mut self, path: &[Name]) -> Result<String> {
        self.charge(path.len())?;
        let mut output = String::new();
        for component in path {
            let component = component.value.as_str();
            self.charge(component.len() + 1)?;
            if !output.is_empty() {
                output.push('.');
            }
            output.push_str(component);
        }
        Ok(output)
    }

    fn import_members(
        &mut self,
        parent: SpanId,
        fields: &'a PatternFields,
        slot: usize,
        dependency: &CheckedSourceModule,
        remap: &Dependency,
    ) -> Result<()> {
        for (binder, field) in fields.named() {
            let name = self.name(binder)?;
            let field = self.name(field)?;
            // A trait comes as its own declaration (see `imported_traits`), not as a symbol.
            self.charge_product(dependency.traits.len(), field.len() + 1)?;
            if dependency.traits.iter().any(|t| t.name == field) {
                if name != field {
                    let detail = format!("the trait `{field}` keeps its name");
                    return Err(self.explain(
                        SourceCheckError::Unsupported,
                        SourceCheckCode::InvalidImport,
                        detail,
                        explain::Support::Fix("import it without another name".to_owned()),
                    ));
                }
                continue;
            }
            let symbol = self.intern(name)?;
            if self.module.imported_names.get(&symbol) == Some(&slot) {
                continue;
            }
            self.unique_symbol(name)?;
            self.module.imported_names.insert(symbol, slot);
            self.charge_product(dependency.aliases.len(), field.len() + 1)?;
            if let Some((_, ty)) = dependency.aliases.iter().find(|(other, _)| other == field) {
                let ty = remap_type(*ty, &remap.instances);
                self.reserve_name(name)?;
                self.module.aliases.push(aliases::Alias {
                    name: name.to_owned(),
                    expression: None,
                    ty: Some(ty),
                    active: false,
                    span: parent,
                });
                continue;
            }
            self.charge_product(dependency.constants.len(), field.len() + 1)?;
            if dependency.constants.iter().any(|(other, _)| other == field) {
                self.import_constant(name, field, &dependency.constants)?;
                continue;
            }
            self.charge_product(dependency.exports.len(), field.len() + 1)?;
            let Some(export) = dependency
                .exports
                .iter()
                .find(|(other, _)| other == field)
                .map(|(_, export)| *export)
            else {
                // Not a type or function: a constant of the dependency, as its number.
                self.import_constant(name, field, &dependency.constants)?;
                continue;
            };
            self.charge(name.len() + 1)?;
            match export {
                Export::Type(index) => {
                    self.module
                        .type_names
                        .push((name.to_owned(), remap.types[index]));
                    self.import_methods(name, field, dependency, remap)?;
                }
                Export::Function(index) => {
                    self.import_unworked(name, field, &dependency.unworked);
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
        field: &str,
        dependency: &CheckedSourceModule,
        remap: &Dependency,
    ) -> Result<()> {
        for (qualified, export) in &dependency.exports {
            let Export::Function(index) = export else {
                continue;
            };
            let Some(method) = qualified
                .strip_prefix(field)
                .and_then(|rest| rest.strip_prefix('.'))
            else {
                continue;
            };
            if method.is_empty() || method.contains('.') {
                continue;
            }
            let local = format!("{name}.{method}");
            self.unique_symbol(&local)?;
            self.charge(local.len() + 2)?;
            self.module
                .function_names
                .push((local, remap.functions[*index]));
        }
        Ok(())
    }
}
