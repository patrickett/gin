//! Code bindings. `name: value as (parameters) Result` declares a function with no body: `value`
//! is folded while compiling, and its memory image is an object file that defines the function.
//! The compiler gives the file to the linker as it is and calls the function by its symbol.
use super::*;
use diagnostics::{DiagnosticResult, FunctionDeclaration};

/// How much evaluation the code of one machine-code function may take.
const CODE_FUEL: u64 = 1 << 20;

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
        let unknown = |checker: &mut Self| {
            let detail = format!(
                "the code of `{name}` is not known while compiling: it is worked out from numbers and the functions of this module and of the modules it imports"
            );
            checker.explain(SourceCheckError::Unsupported, detail)
        };
        let not_code = |checker: &mut Self| {
            let detail = format!(
                "the code of `{name}` is not an object file: an array of whole numbers, each held in at most 8 bytes, whose memory image is the file, or a length and such an array, whose first `length` numbers are"
            );
            checker.explain(SourceCheckError::Type, detail)
        };
        let function = self.module.functions[index]
            .clone()
            .ok_or(SourceCheckError::Malformed)?;
        let Some(shape) = self.code_shape(function.signature.result)? else {
            return Err(not_code(self));
        };
        let Some(body) = function.body.as_deref() else {
            return Err(unknown(self));
        };
        let resolver = CodeBodies {
            functions: &self.module.functions,
            imported: &self.module.imported,
            dependencies,
            within: Within::Own,
        };
        let mut fuel = CODE_FUEL;
        let value = eval::evaluate_value(body, &[], &resolver, &mut fuel);
        self.charge((CODE_FUEL - fuel) as usize)?;
        let Some(value) = value else {
            return Err(unknown(self));
        };
        machine_code(&value, shape).ok_or_else(|| not_code(self))
    }

    /// How a value of type `ty` is read as the bytes of an object file, when it can be.
    fn code_shape(&mut self, ty: SourceType) -> Result<Option<CodeShape>> {
        let SourceType::Aggregate { id } = ty else {
            return Ok(self.code_unit(ty).map(CodeShape::Array));
        };
        let [length, array] = self.instance_fields(id)?[..] else {
            return Ok(None);
        };
        let number =
            matches!(length, SourceType::Integer { .. }) || self.domain_bounds_of(length).is_some();
        Ok(self
            .code_unit(array)
            .filter(|_| number)
            .map(CodeShape::Length))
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

/// How a code value holds the bytes of its object file; each carries the bytes one of its
/// numbers takes in memory.
#[derive(Clone, Copy)]
enum CodeShape {
    /// An array of numbers: all of them.
    Array(u8),
    /// A length and an array of numbers: the first `length` of them.
    Length(u8),
}

/// The numbers of a folded code value, each as the unsigned bits of its bytes in memory.
fn machine_code(value: &eval::Evaluated, shape: CodeShape) -> Option<MachineCode> {
    use eval::Evaluated;
    let number = |value: &Evaluated| match value {
        Evaluated::Integer(number) => Some(*number),
        Evaluated::Record { fields, .. } => match fields.as_slice() {
            [Evaluated::Integer(number)] => Some(*number),
            _ => None,
        },
        _ => None,
    };
    let (elements, unit) = match (value, shape) {
        (Evaluated::Array(elements), CodeShape::Array(unit)) => (&elements[..], unit),
        (Evaluated::Record { fields, .. }, CodeShape::Length(unit)) => match fields.as_slice() {
            [length, Evaluated::Array(elements)] => {
                let length = usize::try_from(number(length)?.as_i128()).ok()?;
                (elements.get(..length)?, unit)
            }
            _ => return None,
        },
        _ => return None,
    };
    let wrap = I256::ONE << (u32::from(unit) * 8);
    let bits = |value: &Evaluated| {
        let number = number(value)?;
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

/// Where the bodies a code fold runs are found: this module's own, and those of the modules it
/// imports, each run in the capsule of the module that defined it.
#[derive(Clone, Copy)]
struct CodeBodies<'m> {
    functions: &'m [Option<Rc<calls::Function>>],
    imported: &'m [(u32, u32)],
    dependencies: &'m [&'m CheckedSourceModule],
    within: Within,
}

/// Whose numbering the calls of a body use.
#[derive(Clone, Copy)]
enum Within {
    /// The module being checked.
    Own,
    /// The dependency at this slot: its calls index its table.
    Dependency(usize),
}

impl<'m> CodeBodies<'m> {
    fn locate(&self, callee: CheckedSourceCallee) -> Option<(&'m CheckedSourceBody, Within)> {
        match (self.within, callee) {
            (Within::Own, CheckedSourceCallee::Local { function }) => {
                let own = self.functions.len() - self.imported.len();
                match (function as usize).checked_sub(own) {
                    None => {
                        let entry = self.functions.get(function as usize)?.as_ref()?;
                        Some((entry.body.as_deref()?, Within::Own))
                    }
                    Some(index) => {
                        let &(slot, position) = self.imported.get(index)?;
                        self.defined(slot as usize, position as usize)
                    }
                }
            }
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

    /// The body of function `position` of the table of the dependency at `slot`, found in the
    /// capsule of the module that defined it, which this module must import too.
    fn defined(&self, slot: usize, position: usize) -> Option<(&'m CheckedSourceBody, Within)> {
        let (module, index) = self.dependencies.get(slot)?.homes.functions.get(position)?;
        let home = self
            .dependencies
            .iter()
            .position(|dependency| dependency.name == *module)?;
        let body = self.dependencies[home]
            .functions
            .get(*index as usize)?
            .body
            .as_deref()?;
        Some((body, Within::Dependency(home)))
    }
}

impl eval::BodyResolver for CodeBodies<'_> {
    fn body(&self, callee: CheckedSourceCallee) -> Option<&CheckedSourceBody> {
        self.locate(callee).map(|(body, _)| body)
    }

    fn inner(&self, callee: CheckedSourceCallee) -> Option<Box<dyn eval::BodyResolver + '_>> {
        let (_, within) = self.locate(callee)?;
        Some(Box::new(CodeBodies { within, ..*self }))
    }
}
