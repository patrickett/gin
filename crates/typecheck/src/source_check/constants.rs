//! Module constants: `name := expression` with no parameters and no written type.
//!
//! A constant is an exact integer known at check time. It is evaluated with the exact
//! integer arithmetic of the checker (never wrapping), the first time it is needed or, at
//! the latest, once all names are declared, so a constant nobody uses is still checked. A
//! constant that depends on itself is an error that names it. The value is published with
//! the checked module, so an importer reads `core.slice.max_length` as the number it is.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Pending,
    /// Being evaluated: reaching it again is a cycle.
    Active,
    Done(I256),
}

struct Declared<'a> {
    binding: &'a Binding,
    /// The whole declaration.
    span: SpanId,
    state: State,
}

/// Constants nest through each other at most this deep, so evaluation cannot exhaust the stack.
const DEPTH_MAX: usize = 64;

#[derive(Default)]
pub(super) struct Constants<'a> {
    local: Vec<Declared<'a>>,
    /// Constants whose checked body evaluated to an integer: numbers for importers.
    folded: Vec<(String, I256)>,
    /// Constants of this module whose run stopped, and why: for importers, which may not see
    /// the bodies the run went through.
    unworked: Vec<(String, String)>,
    imported: Vec<(String, I256)>,
    /// Why constants another module could not work out stopped, by the name they are imported as.
    imported_unworked: Vec<(String, String)>,
    /// `app.math.limit` beside `limit`: a constant of this module named through its file.
    paths: Vec<(String, String)>,
    depth: usize,
}

impl Constants<'_> {
    fn own_name<'n>(&'n self, name: &'n str) -> &'n str {
        self.paths
            .iter()
            .find(|(path, _)| path == name)
            .map_or(name, |(_, own)| own.as_str())
    }

    /// Whether `own` is a constant of this module, which `path` now also names.
    pub(super) fn name_through_file(&mut self, path: &str, own: &str) -> bool {
        let found = self
            .local
            .iter()
            .any(|declared| declared.binding.name.value == own);
        if found {
            self.paths.push((path.to_owned(), own.to_owned()));
        }
        found
    }
}

/// Whether an item is a constant: a bare `name := expression`.
pub(super) fn is_constant(binding: &Binding) -> bool {
    binding.parameters.is_none()
        && binding.annotation.is_none()
        && binding.contract.is_none()
        && binding.convention.is_none()
        && binding.result_binder.is_none()
        && binding.alternatives.is_empty()
        && binding.extra_results.is_empty()
        && binding
            .value
            .as_ref()
            .is_some_and(|body| body.operator.value == BindingOperator::ColonEquals)
}

/// Whether the constant is an exact integer (literals, names, `+ - * / % << >>`). Any other
/// compile-time value (a record, text, a choice by text) is a constant that is worked out by
/// checking its expression as a function of no parameters.
pub(super) fn integer_form(root: &Expression) -> bool {
    match &root.value {
        Expr::Name(_) | Expr::Literal(LiteralKind::Integer, _) => true,
        Expr::Group(child) => integer_form(child),
        Expr::Unary { operator, operand } => {
            operator.value == UnaryOperator::Negate && integer_form(operand)
        }
        Expr::Binary { left, right, .. } => integer_form(left) && integer_form(right),
        _ => false,
    }
}

impl<'a> Checker<'a> {
    /// Declare a module-level constant. Its value is computed later, on first use.
    pub(super) fn declare_constant(&mut self, binding: &'a Binding, parent: SpanId) -> Result<()> {
        self.binding_spans(binding)?;
        let name = binding.name.value.as_str();
        self.unique_symbol(name)?;
        self.reserve_name(name)?;
        self.charge(name.len() + 2)?;
        self.module.constants.local.push(Declared {
            binding,
            span: parent,
            state: State::Pending,
        });
        Ok(())
    }

    /// Evaluate every constant of this module, so errors in an unused one are still found.
    pub(super) fn evaluate_constants(&mut self) -> diagnostics::DiagnosticResult<()> {
        for index in 0..self.module.constants.local.len() {
            let span = self.module.constants.local[index].span;
            self.constant_at(index)
                .map_err(|error| self.failure(error, span))?;
        }
        Ok(())
    }

    /// The constants this module publishes, in declaration order.
    pub(super) fn exported_constants(&self) -> Vec<(String, I256)> {
        self.module
            .constants
            .local
            .iter()
            .filter_map(|declared| match declared.state {
                State::Done(value) => Some((declared.binding.name.value.clone(), value)),
                _ => None,
            })
            .chain(self.module.constants.folded.iter().cloned())
            .collect()
    }

    /// A constant that is no integer form, with what its value makes known. A number's body becomes
    /// the number it is, here and for an importer: `bits := when chosen is 'x86_64' then 64 else
    /// 32`. Bodies are checked after this module's layouts, so only importers can use the number
    /// as a bound. A case of a union has the type of that case: `bits := width('a')` is a number
    /// where `width` gives `Word or Unknown` and this gives 64.
    pub(super) fn settled_constant(
        &mut self,
        mut function: calls::Function,
    ) -> Result<calls::Function> {
        let result = function.signature.result;
        let cases = match result {
            SourceType::Sum { id } => self.sum_variants(id)?,
            _ if self.number_range_of(result).is_some() => vec![result],
            _ => Vec::new(),
        };
        self.charge(1 + cases.len())?;
        // Which case a union is has to be known; any other constant may be left to the program.
        let is_case = !cases.is_empty();
        let fuel = match is_case {
            true => code::CODE_FUEL,
            false => body::FOLD_FUEL,
        };
        let name = function.signature.name.clone();
        let (value, reason) = match self.worked_out(function.body.as_deref(), fuel)? {
            Ok(value) => (Some(value), None),
            Err(reason) => (None, reason),
        };
        if !is_case {
            if let Some(reason) = reason {
                self.module.constants.unworked.push((name, reason));
            } else if let Some(eval::Evaluated::Integer(number)) = value {
                let body = self.constant_body(&eval::Evaluated::Integer(number), result);
                function.body = body.map(Into::into);
                self.module.constants.folded.push((name, number));
            }
            return Ok(function);
        }
        let chosen = value.and_then(|value| {
            let eval::Evaluated::Record { schema, fields } = &value else {
                return None;
            };
            let case = cases.into_iter().find(|case| match case {
                SourceType::Aggregate { id } => {
                    self.module.instances[*id as usize].schema() == *schema as usize
                }
                _ => false,
            })?;
            match fields.as_slice() {
                [eval::Evaluated::Integer(only)] if self.number_range_of(case).is_some() => {
                    let (lower, upper) = (*only, *only);
                    let ty = SourceType::Integer { lower, upper };
                    Some((eval::Evaluated::Integer(*only), ty))
                }
                _ => Some((value, case)),
            }
        });
        let Some((value, ty)) = chosen else {
            let support = match reason {
                Some(reason) => explain::Support::Here(reason),
                None => explain::Support::Fix(
                    "give it a value worked out from numbers and other constants".to_owned(),
                ),
            };
            return Err(self.explain(
                SourceCheckError::Unsupported,
                SourceCheckCode::NotAConstant,
                format!("which case `{name}` is, is not known while compiling"),
                support,
            ));
        };
        if let eval::Evaluated::Integer(number) = value {
            self.module.constants.folded.push((name, number));
        }
        let body = self.constant_body(&value, ty);
        let mut settled = self.known_function(function, Vec::new(), ty)?;
        settled.body = body.map(Into::into);
        settled.summaries = vec![self.known_summary(&value, ty)?];
        Ok(settled)
    }

    /// The value `body`, which takes no arguments, gives while compiling, or why its run stopped
    /// where that can be said.
    pub(super) fn worked_out(
        &mut self,
        body: Option<&body::CheckedSourceBody>,
        fuel: u64,
    ) -> Result<std::result::Result<eval::Evaluated, Option<String>>> {
        let Some(body) = body else {
            return Ok(Err(None));
        };
        let mut left = fuel;
        let value = eval::work_out(body, &self.module_bodies(), &mut left);
        self.charge((fuel - left) as usize)?;
        Ok(value.map_err(|stopped| stopped.and_then(|stopped| stopped.reason())))
    }

    /// What callers know of a constant that is `value`: its type, and each number it holds.
    fn known_summary(
        &mut self,
        value: &eval::Evaluated,
        ty: SourceType,
    ) -> Result<summaries::Summary> {
        self.proof.begin_body();
        let inputs = self.summary_inputs()?;
        let returned = self.known_value(value, ty)?;
        self.release(returned)?;
        if let Some(owner) = returned.owner {
            self.proof.owners[owner].owed.drained = true;
        }
        self.summarize(&inputs, Some(returned))
    }

    fn known_value(&mut self, value: &eval::Evaluated, ty: SourceType) -> Result<Value> {
        match (value, ty) {
            (eval::Evaluated::Integer(number), _) => {
                self.view_as(Value::integer(*number, *number), ty)
            }
            (eval::Evaluated::Record { fields: values, .. }, SourceType::Aggregate { id }) => {
                let fields = self.instance_fields(id)?;
                self.charge(fields.len())?;
                if fields.len() != values.len() {
                    return Err(Flaw::unexplained(SourceCheckError::Malformed));
                }
                let mut children = Vec::with_capacity(fields.len());
                for (value, field) in values.iter().zip(fields) {
                    children.push(self.known_value(value, field)?);
                }
                let schema = self.module.instances[id as usize].schema();
                let places = (0..children.len()).collect();
                self.pack_indexed(schema, Some(ty), places, children)
            }
            _ => self.input_value(ty),
        }
    }

    /// The constants of this module whose run stopped, and why.
    pub(super) fn unworked_constants(&self) -> Vec<(String, String)> {
        self.module.constants.unworked.clone()
    }

    /// Note why the dependency's constant `field`, named `name` here, has no value, if it
    /// published a reason.
    pub(super) fn import_unworked(
        &mut self,
        name: &str,
        field: &str,
        dependency: &[(String, String)],
    ) {
        if let Some((_, reason)) = dependency.iter().find(|(other, _)| other == field) {
            self.module
                .constants
                .imported_unworked
                .push((name.to_owned(), reason.clone()));
        }
    }

    /// Bring a dependency's constant into scope.
    /// The dependency's constant `field`, named `name` here.
    pub(super) fn import_constant(
        &mut self,
        name: &str,
        field: &str,
        dependency: &[(String, I256)],
    ) -> Result<()> {
        let value = dependency
            .iter()
            .find(|(other, _)| other == field)
            .map(|(_, value)| *value)
            .ok_or_else(|| {
                let detail = format!("`{field}` is not a constant of that module");
                let fix = "check the name, or declare it there".to_owned();
                self.explain(
                    SourceCheckError::UnknownName,
                    SourceCheckCode::UnknownName,
                    detail,
                    explain::Support::Fix(fix),
                )
            })?;
        self.reserve_name(name)?;
        self.module
            .constants
            .imported
            .push((name.to_owned(), value));
        Ok(())
    }

    /// Whether `name` is a constant and no local of the body being checked hides it.
    pub(super) fn constant_in_scope(&mut self, name: &str) -> Result<bool> {
        if self.module.constants.local.is_empty() && self.module.constants.imported.is_empty() {
            return Ok(false);
        }
        if self.local_position(name)?.is_some() {
            return Ok(false);
        }
        self.constant_exists(name)
    }

    pub(super) fn constant_exists(&mut self, name: &str) -> Result<bool> {
        let constants = &self.module.constants;
        let name = constants.own_name(name);
        if constants.local.is_empty() && constants.imported.is_empty() {
            return Ok(false);
        }
        let found = constants
            .local
            .iter()
            .any(|declared| declared.binding.name.value == name)
            || constants.imported.iter().any(|(other, _)| other == name);
        let count = constants.local.len() + constants.imported.len();
        self.charge_product(count + 1, name.len() + 1)?;
        Ok(found)
    }

    /// The value of constant `name`, evaluating it if it has not been yet.
    pub(super) fn constant_value(&mut self, name: &str) -> Result<Option<I256>> {
        let count = self.module.constants.local.len() + self.module.constants.imported.len();
        // A module with no constants pays nothing to learn that.
        if count == 0 {
            return Ok(None);
        }
        self.charge_product(count + 1, name.len() + 1)?;
        let constants = &self.module.constants;
        let name = constants.own_name(name);
        if let Some(index) = constants
            .local
            .iter()
            .position(|declared| declared.binding.name.value == name)
        {
            return self.constant_at(index).map(Some);
        }
        Ok(constants
            .imported
            .iter()
            .find(|(other, _)| other == name)
            .map(|(_, value)| *value))
    }

    /// The number `name`, written at `span`, stands for in a type or a claim.
    pub(super) fn constant_number(&mut self, name: &str, span: SpanId) -> Result<I256> {
        match self.constant_value(name)? {
            Some(value) => Ok(value),
            None => Err(self.not_a_number(name, span)),
        }
    }

    /// The value of an already evaluated constant, without any work.
    pub(super) fn known_constant(&self, name: &str) -> Option<I256> {
        let constants = &self.module.constants;
        let name = constants.own_name(name);
        constants
            .local
            .iter()
            .find_map(|declared| match declared.state {
                State::Done(value) if declared.binding.name.value == name => Some(value),
                _ => None,
            })
            .or_else(|| {
                constants
                    .imported
                    .iter()
                    .find(|(other, _)| other == name)
                    .map(|(_, value)| *value)
            })
    }

    fn constant_at(&mut self, index: usize) -> Result<I256> {
        let declared = &self.module.constants.local[index];
        let binding = declared.binding;
        match declared.state {
            State::Done(value) => return Ok(value),
            State::Active => {
                let detail = format!("constant `{}` depends on itself", binding.name.value);
                return Err(self.explain(
                    SourceCheckError::Malformed,
                    SourceCheckCode::CircularDefinition,
                    detail,
                    explain::Support::Fix(
                        "give one of the constants it goes through a number of its own".to_owned(),
                    ),
                ));
            }
            State::Pending => {}
        }
        if self.module.constants.depth >= DEPTH_MAX {
            return Err(Flaw::unexplained(SourceCheckError::Budget));
        }
        self.module.constants.local[index].state = State::Active;
        self.module.constants.depth += 1;
        let body = binding
            .value
            .as_ref()
            .ok_or_else(|| self.without_value(binding))?;
        if body.operator.value != BindingOperator::ColonEquals {
            return Err(Flaw::unexplained(SourceCheckError::Malformed));
        }
        let value = self.constant_expression(&body.expression);
        self.module.constants.depth -= 1;
        let value = value?;
        self.module.constants.local[index].state = State::Done(value);
        Ok(value)
    }

    /// The exact integer `root` denotes. Closed expressions only: no local facts or calls.
    pub(super) fn constant_expression(&mut self, root: &'a Expression) -> Result<I256> {
        self.charge(1)?;
        let mut tasks = vec![(root, false)];
        let mut values: Vec<I256> = Vec::new();
        while let Some((expression, visited)) = tasks.pop() {
            self.charge(1)?;
            match &expression.value {
                Expr::Name(name) => {
                    self.charge(name.len())?;
                    values.push(self.constant_number(name, expression.span_id)?);
                }
                Expr::Literal(LiteralKind::Integer, _) => {
                    let text = literal_spelling(expression)?;
                    values.push(self.integer(text, false)?);
                }
                Expr::Group(child) => {
                    self.charge(1)?;
                    tasks.push((child, false));
                }
                Expr::Unary { operator, operand } if operator.value == UnaryOperator::Negate => {
                    if matches!(operand.value, Expr::Literal(LiteralKind::Integer, _)) {
                        // Signed as one literal: the least number has no positive twin.
                        let text = literal_spelling(operand)?;
                        values.push(self.integer(text, true)?);
                    } else if visited {
                        let value = values
                            .pop()
                            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
                        values.push(
                            value
                                .checked_neg()
                                .ok_or_else(|| Flaw::unexplained(SourceCheckError::Overflow))?,
                        );
                    } else {
                        self.charge(2)?;
                        tasks.push((expression, true));
                        tasks.push((operand, false));
                    }
                }
                Expr::Binary {
                    left,
                    operator,
                    right,
                } => {
                    if visited {
                        let right = values
                            .pop()
                            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
                        let left = values
                            .pop()
                            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
                        values.push(self.constant_binary(operator.value, left, right)?);
                    } else {
                        self.charge(3)?;
                        tasks.push((expression, true));
                        tasks.push((right, false));
                        tasks.push((left, false));
                    }
                }
                _ => {
                    return Err(self
                        .miswritten(
                            SourceCheckError::Unsupported,
                            SourceCheckCode::NotAConstant,
                            "this is not a number known while compiling",
                            "use numbers, constants and arithmetic on them",
                        )
                        .at(expression.span_id));
                }
            }
        }
        let value = values
            .pop()
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
        if !values.is_empty() {
            return Err(Flaw::unexplained(SourceCheckError::Malformed));
        }
        Ok(value)
    }

    /// Why `name`, written at `span`, gives no number in a type or a claim: it is unknown, it is
    /// no constant or no number, or what it is was not worked out.
    pub(super) fn not_a_number(&mut self, name: &str, span: SpanId) -> Flaw {
        self.no_number(name).at(span)
    }

    fn no_number(&mut self, name: &str) -> Flaw {
        let not_constant = |checker: &mut Self| {
            let detail = format!("`{name}` is not a constant");
            checker.explain(
                SourceCheckError::Unsupported,
                SourceCheckCode::NotAConstant,
                detail,
                explain::Support::Fix(
                    "use a number or a constant: it must be known while compiling".to_owned(),
                ),
            )
        };
        if let Ok(Some(_)) = self.local_position(name) {
            return not_constant(self);
        }
        let Some(index) = self
            .module
            .function_names
            .iter()
            .find_map(|(other, index)| (other == name).then_some(*index))
        else {
            return self.unknown(name);
        };
        let own = self
            .files
            .iter()
            .flat_map(|file| &file.items)
            .find_map(|item| match &item.value {
                Item::Binding(binding) if binding.name.value == name => Some(binding),
                _ => None,
            });
        let function = self.module.functions[index].clone();
        let takes = match own {
            Some(binding) => binding.parameters.as_ref().map_or(0, |all| all.value.len()),
            None => function.as_ref().map_or(0, |known| known.parameters.len()),
        };
        if takes > 0 {
            let detail = format!("`{name}` is a function, not a number");
            return self.explain(
                SourceCheckError::Type,
                SourceCheckCode::NotAConstant,
                detail,
                explain::Support::Fix("use a number or a constant".to_owned()),
            );
        }
        if own.is_some_and(|binding| !is_constant(binding)) {
            return not_constant(self);
        }
        if let Some(function) = &function
            && !matches!(function.signature.result, SourceType::Integer { .. })
        {
            let given = self.type_phrase(function.signature.result);
            let detail = format!("`{name}` is {given}, not a number");
            return self.explain(
                SourceCheckError::Type,
                SourceCheckCode::NotAConstant,
                detail,
                explain::Support::Fix("use a number or a constant".to_owned()),
            );
        }
        if own.is_some() {
            let detail = format!(
                "`{name}` is worked out after its own module is checked, so any number it gives is \
                 only for modules that import it"
            );
            return self.explain(
                SourceCheckError::Unsupported,
                SourceCheckCode::NotAConstant,
                detail,
                explain::Support::Fix(
                    "write the number here, or use it from another module".to_owned(),
                ),
            );
        }
        let mut fuel = body::FOLD_FUEL;
        let ran = function
            .as_ref()
            .and_then(|function| function.body.as_deref())
            .zip(self.bodies_for(index))
            .map(|(body, resolver)| eval::what_stops(body, &resolver, &mut fuel));
        if let Err(error) = self.charge((body::FOLD_FUEL - fuel) as usize) {
            return error;
        }
        let reason = match ran {
            // A constant its run gives a number is one already.
            Some(None) => return not_constant(self),
            Some(Some(stopped)) => stopped.reason(),
            None => None,
        };
        let reason = reason.or_else(|| {
            self.module
                .constants
                .imported_unworked
                .iter()
                .find(|(other, _)| other == name)
                .map(|(_, reason)| reason.clone())
        });
        let reason = reason
            .as_deref()
            .unwrap_or("its own module could not work it out");
        let detail = format!("`{name}` has no number while compiling");
        self.explain(
            SourceCheckError::Unsupported,
            SourceCheckCode::NotAConstant,
            detail,
            explain::Support::Here(reason.to_string()),
        )
    }

    pub(super) fn constant_binary(
        &mut self,
        operator: BinaryOperator,
        left: I256,
        right: I256,
    ) -> Result<I256> {
        let overflow = SourceCheckError::Overflow;
        // The arithmetic itself is `eval::exact_binary`, shared with every other consumer.
        let result = eval::exact_binary(operator, left, right);
        // A shift by a usable amount has always cost one unit; the budget is unchanged.
        if matches!(
            operator,
            BinaryOperator::ShiftLeft | BinaryOperator::ShiftRight
        ) && !matches!(result, eval::Exact::ShiftAmount(_))
        {
            self.charge(1)?;
        }
        match result {
            eval::Exact::Value(value) => Ok(value),
            eval::Exact::ShiftAmount(amount) => {
                let detail = format!("a shift by {amount} has no exact value");
                Err(self.explain(
                    overflow,
                    SourceCheckCode::NoExactValue,
                    detail,
                    explain::Support::Here("the result is too large to work out".to_owned()),
                ))
            }
            eval::Exact::Overflow => {
                let detail = format!(
                    "`{left} {} {right}` has no exact value here",
                    operator.symbol()
                );
                Err(self.explain(
                    overflow,
                    SourceCheckCode::NoExactValue,
                    detail,
                    explain::Support::Here(
                        "the result is too large, or is not a whole number".to_owned(),
                    ),
                ))
            }
            eval::Exact::NotArithmetic => Err(self.miswritten(
                SourceCheckError::Unsupported,
                SourceCheckCode::NotAConstant,
                format!("`{}` does not give a number", operator.symbol()),
                "use it as a condition, as in `when a < b`",
            )),
        }
    }
}
