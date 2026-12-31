//! Types: what was expected, and who expects it.
use super::*;

impl<'a> Checker<'a> {
    /// A result is declared and none is given, or the other way around.
    pub(in crate::source_check) fn result_presence(
        &mut self,
        declared: Option<SourceType>,
        returned: Option<Value>,
        binding: &'a Binding,
    ) -> Flaw {
        let name = &binding.name.value;
        let mut explanation = match (declared, returned) {
            (Some(ty), None) => Explanation::new(
                SourceCheckCode::MissingResult,
                format!(
                    "`{name}` declares {} as its result, but its body gives none",
                    self.type_phrase(ty)
                ),
                Support::Fix("end the body with the result".to_owned()),
            ),
            (None, Some(value)) => Explanation {
                ..Explanation::new(
                    SourceCheckCode::UndeclaredResult,
                    format!(
                        "`{name}` declares no result, but its body gives {}",
                        self.value_phrase(value)
                    ),
                    Support::Fix("write the type of the result after the parameters".to_owned()),
                )
            },
            _ => return Flaw::unexplained(SourceCheckError::Type),
        };
        if let Some(annotation) = &binding.annotation {
            explanation
                .related
                .push((annotation.span_id, "the result is declared here".to_owned()));
        }
        explanation.numbers = Numbers::Unrelated;
        self.explain_with(SourceCheckError::Type, explanation)
    }

    pub(in crate::source_check) fn wrong_type_arguments(
        &mut self,
        head: CheckedSourceInstanceHead,
        takes: usize,
        given: usize,
    ) -> Flaw {
        let CheckedSourceInstanceHead::Nominal { schema } = head else {
            return Flaw::unexplained(SourceCheckError::Type);
        };
        let layout = &self.module.layouts[schema as usize].schema;
        let fix = match layout.parameters.as_slice() {
            [] => format!("write it as `{}` alone", layout.name),
            _ => format!(
                "write it as `{}({})`",
                layout.name,
                vec!["..."; takes].join(", ")
            ),
        };
        let mut explanation = Explanation::new(
            SourceCheckCode::WrongTypeArguments,
            format!(
                "`{}` takes {}, but {} given",
                layout.name,
                counted(takes, "type argument"),
                match given {
                    0 => "none is".to_owned(),
                    1 => "1 is".to_owned(),
                    many => format!("{many} are"),
                }
            ),
            Support::Fix(fix),
        );
        explanation.numbers = Numbers::Unrelated;
        self.explain_with(SourceCheckError::Type, explanation)
    }

    /// `condition` has a part that is neither a comparison nor a test.
    pub(in crate::source_check) fn not_a_condition(&mut self, condition: &'a Expression) -> Flaw {
        let mut parts = vec![condition];
        while let Some(part) = parts.pop() {
            match &part.value {
                Expr::Group(inner) => parts.push(inner),
                Expr::Unary { operator, operand } if operator.value == UnaryOperator::Not => {
                    parts.push(operand);
                }
                Expr::Binary {
                    left,
                    operator,
                    right,
                } if matches!(operator.value, BinaryOperator::And | BinaryOperator::Or) => {
                    parts.extend([right.as_ref(), left.as_ref()]);
                }
                Expr::Name(_) | Expr::Call { .. } | Expr::Member { .. } | Expr::Literal(..) => {
                    let number = match &part.value {
                        Expr::Name(name) => self.proof.names.iter().find(|(local, value)| {
                            local == name && matches!(value.ty, SourceType::Integer { .. })
                        }),
                        _ => None,
                    };
                    let explanation = Explanation {
                        numbers: Numbers::Unrelated,
                        ..Explanation::new(
                            SourceCheckCode::NotACondition,
                            "this is not a condition".to_owned(),
                            Support::Fix(number.map_or_else(
                                || "write a comparison or an `is` test".to_owned(),
                                |(name, _)| format!("compare it with a number, as in `{name} > 0`"),
                            )),
                        )
                    };
                    let flaw = self.explain_with(SourceCheckError::Unsupported, explanation);
                    return flaw.at(part.span_id);
                }
                _ => {}
            }
        }
        let (detail, fix) = match chains::terms(condition) {
            None => (
                "a condition is comparisons joined by `and`, or by `or`, but not by both",
                "put one of the conditions in a `when` inside the other",
            ),
            Some(_) => (
                "an `is` test cannot be part of this condition",
                "test it in a `when` of its own",
            ),
        };
        self.explain(
            SourceCheckError::Unsupported,
            SourceCheckCode::NotACondition,
            detail.to_owned(),
            Support::Fix(fix.to_owned()),
        )
    }

    pub(in crate::source_check) fn bound_misfit(
        &mut self,
        mut error: Flaw,
        local: &'a Binding,
    ) -> Flaw {
        let Some(annotation) = &local.annotation else {
            return error;
        };
        let Some(explanation) = error.misfit() else {
            return error;
        };
        let label = format!("`{}` is declared here", local.name.value);
        explanation.related.push((annotation.span_id, label));
        error
    }

    /// Point a value that does not fit the local it is assigned to at what the local declares.
    pub(in crate::source_check) fn assigned_misfit(
        &mut self,
        mut error: Flaw,
        assign: &'a ast::AssignStatement,
    ) -> Flaw {
        let Expr::Name(name) = &assign.place.value else {
            return error;
        };
        let Some(explanation) = error.misfit() else {
            return error;
        };
        let Some(at) = self.declared.get(name.as_str()) else {
            return error;
        };
        explanation
            .related
            .push((*at, format!("`{name}` is declared here")));
        error
    }

    /// Point a result that does not fit at the type `binding` declares for it.
    pub(in crate::source_check) fn declared_result(
        &mut self,
        mut error: Flaw,
        binding: &'a Binding,
        body: &'a Expression,
        result: Option<SourceType>,
    ) -> Flaw {
        let Some(annotation) = &binding.annotation else {
            return error;
        };
        let place = error.place().or(self.visiting);
        let Some(explanation) = error.misfit() else {
            return error;
        };
        if explanation.expected != result {
            return error;
        }
        if explanation.related.is_empty() && ends_without_value(body) {
            explanation.message = format!(
                "the body of `{}` ends without giving its result",
                binding.name.value
            );
            explanation.found = None;
            explanation.code = SourceCheckCode::MissingResult;
            explanation.help = Some("end the body with the result".to_owned());
        } else if !place.is_some_and(|at| results(body).contains(&at)) {
            return error;
        }
        explanation
            .related
            .push((annotation.span_id, "the result is declared here".to_owned()));
        error
    }

    /// Point an argument that does not fit at itself and at the parameter it is given for.
    pub(in crate::source_check) fn argument_misfit(
        &mut self,
        mut error: Flaw,
        function: usize,
        argument: &'a Expression,
        arguments: &[(&'a Expression, SourceType)],
    ) -> Flaw {
        let Some(explanation) = error.misfit() else {
            return error;
        };
        let position = arguments
            .iter()
            .position(|(other, _)| std::ptr::eq(*other, argument));
        if let (Some(position), Some((name, parameters))) =
            (position, self.written_parameters(function, arguments.len()))
        {
            let label = format!("`{name}` declares it here");
            explanation
                .related
                .push((parameters[position].span_id, label));
        }
        error.at(argument.span_id)
    }

    /// A call of `function` with `written` arguments, which is not how many it takes.
    pub(in crate::source_check) fn wrong_count(
        &mut self,
        function: usize,
        interface: &calls::Function,
        written: usize,
        receiver: bool,
    ) -> Flaw {
        let name = &interface.signature.name;
        let explicit = interface.parameters.iter().skip(interface.implicit_types);
        let types = explicit.clone();
        let types = types
            .filter(|p| matches!(p, calls::Parameter::Type))
            .count();
        let Some(values) = (explicit.count() - types).checked_sub(usize::from(receiver)) else {
            let explanation = Explanation {
                numbers: Numbers::Unrelated,
                ..Explanation::new(
                    SourceCheckCode::MissingSelf,
                    format!("`{name}` takes no `self`, so it is not called on a value"),
                    Support::Fix(format!("call it on the type: `{name}(...)`")),
                )
            };
            return self.explain_with(SourceCheckError::Type, explanation);
        };
        let takes = match types {
            0 => counted(values, "argument"),
            _ => format!(
                "{} and {}",
                counted(types, "type"),
                counted(values, "value")
            ),
        };
        let given = match written {
            0 => "none is given".to_owned(),
            1 => "1 is given".to_owned(),
            many => format!("{many} are given"),
        };
        let parameters = self.function_binding(function);
        let parameters = parameters.and_then(diagnostics::declared_parameters);
        let support = match parameters {
            Some(parameters) => Support::There(parameters.span_id, "declared here".to_owned()),
            None => Support::Fix(format!("give it {takes}")),
        };
        let explanation = Explanation {
            numbers: Numbers::Unrelated,
            ..Explanation::new(
                SourceCheckCode::WrongArgumentCount,
                format!("`{name}` takes {takes}, but {given}"),
                support,
            )
        };
        self.explain_with(SourceCheckError::Type, explanation)
    }

    /// `ty` declares no method for `operator`.
    pub(in crate::source_check) fn no_operator(
        &mut self,
        ty: SourceType,
        operator: InfixOperator,
    ) -> Flaw {
        let symbol = InfixOperator::symbol(operator);
        let explanation = Explanation {
            numbers: Numbers::Unrelated,
            ..Explanation::new(
                SourceCheckCode::MissingOperator,
                format!("{} has no `{symbol}`", self.type_phrase(ty)),
                Support::Fix(format!(
                    "a method of the type marked `#infix('{symbol}')` defines it"
                )),
            )
        };
        self.explain_with(SourceCheckError::Type, explanation)
    }

    pub(in crate::source_check) fn not_an_array(
        &self,
        kind: SourceCheckError,
        found: SourceType,
        at: SpanId,
    ) -> Flaw {
        let found = self.type_phrase(found);
        let message = format!("an element is read from an array, and this is {found}");
        self.miswritten(
            kind,
            SourceCheckCode::NotAnArray,
            message,
            "leave the `.[...]` out",
        )
        .at(at)
    }

    pub(in crate::source_check) fn not_joinable(
        &self,
        kind: SourceCheckError,
        found: SourceType,
    ) -> Flaw {
        let found = self.type_phrase(found);
        let message = format!("{found} cannot be one of the types joined by `or`");
        self.miswritten(
            kind,
            SourceCheckCode::InvalidCase,
            message,
            "hold it in a case, as in `.Name(Type)`",
        )
    }

    pub(in crate::source_check) fn another_type(
        &self,
        expected: SourceType,
        found: SourceType,
    ) -> Flaw {
        let range = match found {
            SourceType::Integer { lower, upper } => Some((lower, upper)),
            _ => None,
        };
        let found = self.type_phrase(found);
        self.explain_with(SourceCheckError::Type, self.misfit(expected, found, range))
    }

    /// What was `found` where `expected` is wanted.
    pub(in crate::source_check) fn misfit(
        &self,
        expected: SourceType,
        found: String,
        range: Option<(I256, I256)>,
    ) -> Explanation {
        let message = format!("{} is expected here", self.type_phrase(expected));
        let code = match (range, expected) {
            (Some(_), SourceType::Integer { .. }) => SourceCheckCode::NumberOutOfRange,
            _ => SourceCheckCode::TypeMismatch,
        };
        Explanation {
            numbers: match (range, expected) {
                (Some(range), SourceType::Integer { .. }) => Numbers::told(range),
                _ => Numbers::Unrelated,
            },
            ..Explanation::new(code, message, Support::Misfit { expected, found })
        }
    }
}

fn ends_without_value(body: &Expression) -> bool {
    let Expr::Block(block) = &body.value else {
        return false;
    };
    let last = block.statements.last().map(|last| &last.value);
    matches!(
        last,
        Some(Statement::Binding(_) | Statement::Assign(_) | Statement::Destructure(_))
    )
}

/// The expressions of `body` whose value is the result of the function.
fn results(body: &Expression) -> Vec<SpanId> {
    let mut found = Vec::new();
    let mut values = vec![body];
    let mut blocks: Vec<(&Block, bool)> = Vec::new();
    loop {
        if let Some(value) = values.pop() {
            found.push(value.span_id);
            match &value.value {
                Expr::Group(inner) => values.push(inner),
                Expr::Conditional(case) => values.extend([&case.then_branch, &case.else_branch]),
                Expr::Match(case) => {
                    values.extend(case.arms.value.iter().map(|arm| &arm.value.body));
                }
                Expr::Chain(chain) => {
                    values.extend(chain.arms.iter().map(|arm| &arm.value.value));
                    values.push(&chain.otherwise);
                }
                Expr::Block(block) => blocks.push((block, true)),
                _ => {}
            }
            continue;
        }
        let Some((block, is_tail)) = blocks.pop() else {
            return found;
        };
        for (index, statement) in block.statements.iter().enumerate() {
            let last = is_tail && index + 1 == block.statements.len();
            match &statement.value {
                Statement::Return(returned) => {
                    found.push(statement.span_id);
                    values.extend(&returned.value);
                }
                Statement::Expression(value) if last => values.push(value),
                Statement::When(when) => {
                    blocks.push((&when.then_block.value, last));
                    blocks.extend(
                        when.else_branch
                            .iter()
                            .map(|other| (&other.block.value, last)),
                    );
                }
                Statement::WhenIs(when) => {
                    blocks.push((&when.then_block.value, last));
                    blocks.extend(
                        when.else_branch
                            .iter()
                            .map(|other| (&other.block.value, last)),
                    );
                }
                _ => {}
            }
        }
    }
}
