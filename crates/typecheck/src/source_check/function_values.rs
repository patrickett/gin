//! A function passed to a `f(value Int) Int` parameter: the name of a function of a module, given where a
//! function type is declared, and the call of such a parameter. The value is the function's
//! address, so only what a call of it knows from its type may hold: numbers taken and given by
//! value, with no claims.
use super::*;

/// Whether a call of `function` is all in its type: numbers by value, and no claims.
fn is_plain(function: &calls::Function) -> bool {
    let signature = &function.signature;
    function.implicit_types == 0
        && signature.type_parameters.is_empty()
        && signature.code.is_none()
        && signature.mutated.is_empty()
        && function.result_borrow.is_none()
        && function.constraints.is_empty()
        && function.passing.iter().all(|passing| !passing.borrows())
}

impl<'a> Checker<'a> {
    /// The function named where `expected` is a function type.
    pub(super) fn function_reference(
        &mut self,
        expression: &Expression,
        index: usize,
        function: &calls::Function,
        (expected, id): (SourceType, u32),
    ) -> Result<Value> {
        let parts = self.function_parts(id)?;
        let signature = &function.signature;
        if !is_plain(function) {
            let detail = format!(
                "`{}` is passed as a function only when it takes numbers by value and claims \
                 nothing of them",
                signature.name
            );
            return Err(self.explain(
                SourceCheckError::Unsupported,
                SourceCheckCode::InvalidFunctionType,
                detail,
                explain::Support::Fix(
                    "pass a function that takes numbers by value and has no `where`".to_owned(),
                ),
            ));
        }
        let mut given = signature.parameters.clone();
        given.push(signature.result);
        if given != parts {
            let detail = format!(
                "`{}` is not of the function type wanted here",
                signature.name
            );
            return Err(self.explain(
                SourceCheckError::Type,
                SourceCheckCode::TypeMismatch,
                detail,
                explain::Support::Fix(
                    "pass a function with these parameter and result types".to_owned(),
                ),
            ));
        }
        // The recording reads from here which function the name gives.
        self.functions_given
            .insert(expression.span_id, (index, expected));
        self.fresh_value(expected)
    }

    /// What each parameter of the function type `id` is, then its result: all numbers.
    fn function_parts(&mut self, id: u32) -> Result<Vec<SourceType>> {
        let parts = self.module.instances[id as usize].arguments.clone();
        self.charge(parts.len())?;
        let number = |part: &SourceType| {
            matches!(part, SourceType::Integer { .. }) || self.domain_bounds_of(*part).is_some()
        };
        if parts.len() < 2 || !parts.iter().all(number) {
            let detail = "a function is passed only when it takes at least one number and \
                          gives back a number";
            return Err(self.explain(
                SourceCheckError::Unsupported,
                SourceCheckCode::InvalidFunctionType,
                detail.to_owned(),
                explain::Support::Fix("take and give back only numbers".to_owned()),
            ));
        }
        Ok(parts)
    }

    /// The function type of the local `callee` names, when it names one.
    pub(super) fn local_function(&mut self, callee: &'a Expression) -> Result<Option<u32>> {
        let Expr::Name(name) = &callee.value else {
            return Ok(None);
        };
        let Some(position) = self.proof.names.position(name) else {
            return Ok(None);
        };
        let SourceType::Function { id } = self.proof.names[position].1.ty else {
            return Ok(None);
        };
        self.charge(name.len() + 1)?;
        Ok(Some(id))
    }

    /// `f(value)`, a call of a function held by a local.
    pub(super) fn indirect_call_tasks(
        &mut self,
        expression: &'a Expression,
        id: u32,
        arguments: &'a Spanned<Vec<Spanned<Argument>>>,
        visited: bool,
        pending: &mut Vec<aggregates::EvalTask<'a>>,
        values: &mut Vec<Value>,
    ) -> Result<()> {
        let mut parts = self.function_parts(id)?;
        let result = parts
            .pop()
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
        if arguments.value.len() != parts.len() {
            let detail = format!(
                "the function takes {} arguments, but {} are given",
                parts.len(),
                arguments.value.len()
            );
            return Err(self.explain(
                SourceCheckError::Type,
                SourceCheckCode::WrongArgumentCount,
                detail,
                explain::Support::Fix("give one value for each parameter".to_owned()),
            ));
        }
        if visited {
            if values.len() < parts.len() {
                return Err(Flaw::unexplained(SourceCheckError::Malformed));
            }
            let actual = values.split_off(values.len() - parts.len());
            for (value, expected) in actual.into_iter().zip(parts) {
                self.view_as(value, expected)?;
            }
            let value = self.fresh_value(result)?;
            values.push(self.view_as(value, result)?);
        } else {
            pending.push(aggregates::EvalTask::Expression(expression, None, true));
            for (argument, expected) in arguments.value.iter().zip(parts).rev() {
                let Argument::Positional(argument) = &argument.value else {
                    return Err(self.explain(
                        SourceCheckError::Type,
                        SourceCheckCode::NamedArgument,
                        "a call of a passed function takes its values in order".to_owned(),
                        explain::Support::Fix("write the value without a name".to_owned()),
                    ));
                };
                let task = aggregates::EvalTask::Expression(argument, Some(expected), false);
                pending.push(task);
            }
        }
        Ok(())
    }
}
