//! Code bindings. `name: value as (parameters) Result` declares a function with no body: `value`
//! is folded while compiling, and its memory image is an object file that defines the function.
//! The compiler gives the file to the linker as it is and calls the function by its symbol.
use super::*;
use diagnostics::{DiagnosticResult, FunctionDeclaration};

/// How much evaluation the code of one machine-code function may take.
const CODE_FUEL: u64 = 1 << 24;

impl<'a> Checker<'a> {
    /// The machine code of each `write: code as ...` of this module, worked out from the code's
    /// recorded body and kept for the function that is that code.
    pub(super) fn fold_codes(
        &mut self,
        bindings: &[FunctionDeclaration<'a>],
        dependencies: &[&CheckedSourceModule],
    ) -> DiagnosticResult<()> {
        for (index, declaration) in bindings.iter().enumerate() {
            if !declaration.code_part {
                continue;
            }
            let span = declaration.binding.name.span_id;
            let name = declaration.binding.name.value.as_str();
            let function = self.module.functions[index].clone();
            let function = function
                .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))
                .map_err(|flaw| self.unplaced(flaw))?;
            let unit = self.code_unit(function.signature.result).unwrap_or(0);
            let code = self
                .fold_code(function.body.as_deref(), unit, name, dependencies)
                .map_err(|error| self.failure(error, span))?;
            self.module.codes.push((index - 1, code));
        }
        for (index, body) in std::mem::take(&mut self.module.made_codes) {
            let binding = bindings[index].binding;
            let code = self
                .fold_code(body.as_deref(), 1, &binding.name.value, dependencies)
                .map_err(|error| self.failure(error, binding.name.span_id))?;
            self.module.codes.push((index, code));
        }
        Ok(())
    }

    /// Whether `binding`, `seven: assemble(...)`, is given what a function returning a function
    /// type makes.
    pub(super) fn is_made_code(&mut self, binding: &'a Binding) -> Result<bool> {
        if diagnostics::declared_parameters(binding).is_some() || binding.annotation.is_some() {
            return Ok(false);
        }
        let Some(value) = &binding.value else {
            return Ok(false);
        };
        let Expr::Call { callee, .. } = &value.expression.value else {
            return Ok(false);
        };
        let Expr::Name(maker) = &callee.value else {
            return Ok(false);
        };
        let Some(maker) = self.lookup_symbol(maker, true)? else {
            return Ok(false);
        };
        Ok(self.module.functions[maker]
            .as_ref()
            .is_some_and(|maker| matches!(maker.signature.result, SourceType::Function { .. })))
    }

    /// The function a binding defines whose value, worked out by `value`, has a function type:
    /// the parameters and result of that type, and the value's bytes for code.
    pub(super) fn made_code(
        &mut self,
        value: calls::Function,
        index: usize,
    ) -> Result<calls::Function> {
        let SourceType::Function { id } = value.signature.result else {
            return Err(Flaw::unexplained(SourceCheckError::Malformed));
        };
        let mut parameters = self.module.instances[id as usize].arguments.clone();
        let result = parameters
            .pop()
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
        self.charge(parameters.len() * 3 + 1)?;
        self.proof.begin_body();
        for ty in &parameters {
            let input = self.input_value(*ty)?;
            self.proof.names.push(("", input));
            self.proof
                .parameter_roles
                .push(calls::Parameter::Value(*ty));
            self.proof.parameter_passing.push(calls::Passing::Owner);
        }
        self.declared_interface(parameters.clone(), Some(result))?;
        let summary = self
            .proof
            .summary
            .take()
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
        let positions = std::mem::take(&mut self.proof.parameter_roles);
        let passing = std::mem::take(&mut self.proof.parameter_passing);
        self.module.made_codes.push((index, value.body.clone()));
        Ok(calls::Function {
            signature: CheckedSourceFunction {
                parameters,
                result,
                code: Some(MachineCode {
                    unit: 1,
                    units: Vec::new(),
                }),
                ..value.signature
            },
            result_sources: self.published_result_sources(true, result, &positions, &passing),
            parameters: positions,
            passing,
            summaries: vec![summary],
            body: None,
            decline: None,
            folds: Vec::new(),
            ..value
        })
    }

    /// `file as (Word) Word`: the bytes of an object file, trusted to define a function of that
    /// type.
    pub(super) fn code_value(&mut self, code: Value, target: &'a Expression) -> Result<Value> {
        if self.code_unit(code.ty) != Some(1) {
            let detail = format!(
                "only the bytes of an object file are given a function type, but this is {}",
                self.type_phrase(code.ty)
            );
            return Err(self.explain(
                SourceCheckError::Type,
                SourceCheckCode::InvalidMachineCode,
                detail,
                explain::Support::Fix("give it the bytes of an object file".to_owned()),
            ));
        }
        let ty = self.cast_target(target)?;
        self.release(code)?;
        self.fresh_value(ty)
    }

    /// The type `(a) r` names. Claims on a parameter have no place in it, nor has lending: a value
    /// of the type is called knowing only what it takes and gives.
    pub(super) fn function_type(
        &mut self,
        parameters: &'a Spanned<Vec<Spanned<ast::Parameter>>>,
        result: Option<&'a Spanned<Annotation>>,
        scope: &[(&'a str, SourceType)],
    ) -> Result<SourceType> {
        self.charge(parameters.value.len() + 1)?;
        let mut types = Vec::new();
        for parameter in &parameters.value {
            let parameter = &parameter.value;
            let annotation = parameter.annotation.as_ref().ok_or_else(|| {
                self.miswritten(
                    SourceCheckError::Type,
                    SourceCheckCode::InvalidFunctionType,
                    "a parameter of a function type needs a type",
                    "write it as `name Type`",
                )
                .at(parameter.name.span_id)
            })?;
            if parameter.convention.is_some() || parameter.default.is_some() {
                let detail = "a function type here takes each parameter by value".to_owned();
                return Err(self.explain(
                    SourceCheckError::Unsupported,
                    SourceCheckCode::InvalidFunctionType,
                    detail,
                    explain::Support::Fix("take the parameter without `ref` or `mut`".to_owned()),
                ));
            }
            types.push(self.function_type_part(annotation, scope)?);
        }
        types.push(match result {
            Some(result) => self.function_type_part(result, scope)?,
            None => SourceType::Unit,
        });
        self.intern_instance(CheckedSourceInstanceHead::Function, types)
    }

    fn function_type_part(
        &mut self,
        annotation: &'a Spanned<Annotation>,
        scope: &[(&'a str, SourceType)],
    ) -> Result<SourceType> {
        if !matches!(
            annotation.value,
            Annotation::Expression(_) | Annotation::Domain { .. }
        ) {
            let detail = "a function type here makes no claims".to_owned();
            return Err(self.explain(
                SourceCheckError::Unsupported,
                SourceCheckCode::InvalidFunctionType,
                detail,
                explain::Support::Fix("remove its `where`".to_owned()),
            ));
        }
        self.resolve_annotation(annotation, scope)
    }

    /// The code `body` works out, read as the bytes of an object file: numbers of `unit` bytes,
    /// or of no such size when 0.
    fn fold_code(
        &mut self,
        body: Option<&CheckedSourceBody>,
        unit: u8,
        name: &str,
        dependencies: &[&CheckedSourceModule],
    ) -> Result<MachineCode> {
        let unknown = |checker: &mut Self, reason: Option<String>| {
            let reason = reason.unwrap_or_else(|| {
                "it is worked out from numbers and the functions of this module and of the modules it imports".to_owned()
            });
            let detail = format!("the code of `{name}` is not known while compiling");
            checker.explain(
                SourceCheckError::Unsupported,
                SourceCheckCode::InvalidMachineCode,
                detail,
                explain::Support::Here(reason.to_string()),
            )
        };
        let not_code = |checker: &mut Self| {
            let detail = format!("the code of `{name}` is not an object file");
            checker.explain(SourceCheckError::Type, SourceCheckCode::InvalidMachineCode, detail, explain::Support::Fix("give an array of whole numbers, each held in at most 8 bytes, whose memory image is the file".to_owned()))
        };
        if unit == 0 {
            return Err(not_code(self));
        }
        let Some(body) = body else {
            return Err(unknown(self, None));
        };
        let resolver = self.module_bodies(dependencies);
        let mut fuel = CODE_FUEL;
        let value = eval::evaluate_value(body, &[], &resolver, &mut fuel);
        let mut spent = CODE_FUEL - fuel;
        let reason = match value {
            Some(_) => None,
            None => {
                let mut fuel = CODE_FUEL;
                let stopped = eval::what_stops(body, &resolver, &mut fuel);
                spent += CODE_FUEL - fuel;
                stopped.and_then(|stopped| stopped.reason())
            }
        };
        self.charge(spent as usize)?;
        let Some(value) = value else {
            return Err(unknown(self, reason));
        };
        machine_code(&value, unit).ok_or_else(|| not_code(self))
    }

    /// The bytes each number of the array `ty` takes in memory, when it is an array of numbers
    /// that fit a register.
    fn code_unit(&self, ty: SourceType) -> Option<u8> {
        let SourceType::Array { id } = ty else {
            return None;
        };
        let element = *self.module.instances.get(id as usize)?.arguments.first()?;
        let (lower, upper) = match element {
            SourceType::Integer { lower, upper } => (lower, upper),
            _ => self.domain_bounds_of(element)?,
        };
        let unit = range_bounds::bytes_for(lower, upper);
        u8::try_from(unit).ok().filter(|unit| *unit <= 8)
    }
}

/// The numbers of a folded array, each as the unsigned bits of its `unit` bytes in memory.
fn machine_code(value: &eval::Evaluated, unit: u8) -> Option<MachineCode> {
    use eval::Evaluated;
    let Evaluated::Array(elements) = value else {
        return None;
    };
    let wrap = I256::ONE << (u32::from(unit) * 8);
    let bits = |value: &Evaluated| {
        let number = match value {
            Evaluated::Integer(number) => *number,
            Evaluated::Record { fields, .. } => match fields.as_slice() {
                [Evaluated::Integer(number)] => *number,
                _ => return None,
            },
            _ => return None,
        };
        let number = if number < I256::ZERO {
            number + wrap
        } else {
            number
        };
        num_traits::ToPrimitive::to_u64(&number)
    };
    let units = elements.iter().map(bits).collect::<Option<_>>()?;
    Some(MachineCode { unit, units })
}

/// Where the bodies a code fold runs are found: this module's table, which holds its own and
/// those of the modules it imports, all naming types by this module's numbers. The calls of an
/// imported body keep the numbers of the module that defined it.
#[derive(Clone, Copy)]
pub(super) struct CodeBodies<'m> {
    functions: &'m [Option<Rc<calls::Function>>],
    imported: &'m [(u32, u32)],
    remaps: &'m [Rc<[usize]>],
    dependencies: &'m [&'m CheckedSourceModule],
}

/// Whose numbering the calls of a body use.
#[derive(Clone, Copy)]
enum Within {
    /// The module being checked.
    Own,
    /// The dependency at this slot: its calls index its table.
    Dependency(usize),
}

impl Within {
    /// As the evaluator carries it: 0 for the module being checked, else one more than the slot.
    fn number(self) -> u32 {
        match self {
            Within::Own => 0,
            Within::Dependency(slot) => slot as u32 + 1,
        }
    }

    fn of(number: u32) -> Self {
        match number.checked_sub(1) {
            None => Within::Own,
            Some(slot) => Within::Dependency(slot as usize),
        }
    }
}

impl<'a> Checker<'a> {
    /// The bodies of this module's functions and of those it imports, as a run follows them.
    pub(super) fn module_bodies<'m>(
        &'m self,
        dependencies: &'m [&'m CheckedSourceModule],
    ) -> CodeBodies<'m> {
        CodeBodies {
            functions: &self.module.functions,
            imported: &self.module.imported,
            remaps: &self.module.function_remaps,
            dependencies,
        }
    }
}

impl<'m> CodeBodies<'m> {
    fn find(
        &self,
        within: Within,
        callee: CheckedSourceCallee,
    ) -> Option<(&'m CheckedSourceBody, Within)> {
        self.held(self.index(within, callee)?)
    }

    /// Where in this module's table the function `callee` names from `within` is.
    fn index(&self, within: Within, callee: CheckedSourceCallee) -> Option<usize> {
        match (within, callee) {
            (Within::Own, CheckedSourceCallee::Local { function }) => Some(function as usize),
            (
                Within::Own,
                CheckedSourceCallee::Dependency {
                    dependency,
                    function,
                },
            ) => self.defined(dependency as usize, function as usize),
            (Within::Dependency(slot), CheckedSourceCallee::Local { function }) => {
                self.defined(slot, function as usize)
            }
            (
                Within::Dependency(slot),
                CheckedSourceCallee::Dependency {
                    dependency,
                    function,
                },
            ) => {
                let carrier = self.dependencies.get(slot)?;
                let position = carrier
                    .homes
                    .imported
                    .iter()
                    .position(|origin| *origin == (dependency, function))?;
                self.defined(slot, carrier.homes.own + position)
            }
        }
    }

    /// Where in this module's table function `position` of the dependency at `slot` is.
    fn defined(&self, slot: usize, position: usize) -> Option<usize> {
        self.remaps.get(slot)?.get(position).copied()
    }

    /// The body of function `index` of this module's table. An imported one has a body only
    /// when this module imports the module that defined it, whose slot is then its origin's.
    fn held(&self, index: usize) -> Option<(&'m CheckedSourceBody, Within)> {
        let body = self.functions.get(index)?.as_ref()?.body.as_deref()?;
        let own = self.functions.len() - self.imported.len();
        let within = match index.checked_sub(own) {
            None => Within::Own,
            Some(imported) => Within::Dependency(self.imported.get(imported)?.0 as usize),
        };
        Some((body, within))
    }
}

impl eval::BodyResolver for CodeBodies<'_> {
    fn body(&self, callee: CheckedSourceCallee) -> Option<&CheckedSourceBody> {
        self.find(Within::Own, callee).map(|(body, _)| body)
    }

    fn locate(
        &self,
        within: u32,
        callee: CheckedSourceCallee,
    ) -> Option<(&CheckedSourceBody, u32)> {
        let (body, within) = self.find(Within::of(within), callee)?;
        Some((body, within.number()))
    }
    fn name(&self, within: u32, callee: CheckedSourceCallee) -> &str {
        self.index(Within::of(within), callee)
            .and_then(|index| self.functions.get(index)?.as_ref())
            .map_or("", |function| &function.signature.name)
    }

    fn declined(&self, within: u32, callee: CheckedSourceCallee) -> Option<&str> {
        let function = self
            .functions
            .get(self.index(Within::of(within), callee)?)?;
        let function = function.as_ref()?;
        if function.body.is_some() {
            return None;
        }
        Some(&function.decline.as_ref()?.construct)
    }
}
