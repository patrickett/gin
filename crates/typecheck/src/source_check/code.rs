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
            let code = self
                .fold_code(index, name, dependencies)
                .map_err(|error| self.failure(error, span))?;
            self.module.codes.push((index - 1, code));
        }
        Ok(())
    }

    /// The code part at `index` evaluated and read as the bytes of an object file.
    fn fold_code(
        &mut self,
        index: usize,
        name: &str,
        dependencies: &[&CheckedSourceModule],
    ) -> Result<MachineCode> {
        let unknown = |checker: &mut Self, reason: Option<String>| {
            let reason = reason.unwrap_or_else(|| {
                "it is worked out from numbers and the functions of this module and of the modules it imports".to_owned()
            });
            let detail = format!("the code of `{name}` is not known while compiling: {reason}");
            checker.explain(SourceCheckError::Unsupported, detail)
        };
        let not_code = |checker: &mut Self| {
            let detail = format!(
                "the code of `{name}` is not an object file: an array of whole numbers, each held in at most 8 bytes, whose memory image is the file"
            );
            checker.explain(SourceCheckError::Type, detail)
        };
        let function = self.module.functions[index]
            .clone()
            .ok_or(SourceCheckError::Malformed)?;
        let Some(unit) = self.code_unit(function.signature.result) else {
            return Err(not_code(self));
        };
        let Some(body) = function.body.as_deref() else {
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
