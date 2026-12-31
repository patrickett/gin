//! Finite literal cases and identity-keyed, body-derived scalar guards.

use super::*;

impl<'a> Checker<'a> {
    /// The exact domain of `left <operator> right`. A result outside the checker's
    /// integer width is an overflow, never a wrap.
    pub(super) fn arithmetic(
        &mut self,
        operator: CheckedArithmetic,
        left: Value,
        right: Value,
    ) -> Result<Value> {
        let left = self.scalar_facts(left)?;
        let right = self.scalar_facts(right)?;
        self.scalar(left)?;
        self.scalar(right)?;
        self.charge(4)?;
        let (lower, upper) = eval::interval(
            operator,
            (left.lower, left.upper),
            (right.lower, right.upper),
        )
        .ok_or_else(|| {
            self.miswritten(
                SourceCheckError::Overflow,
                SourceCheckCode::NumberTooLarge,
                "the result can be too large for the compiler to work with",
                "give the numbers in it smaller ranges",
            )
        })?;
        let mut result = Value::integer(lower, upper);
        // Adding or subtracting a constant keeps the exact relation to an input.
        let constant = |value: Value| (value.lower == value.upper).then_some(value.lower);
        result.affine = match operator {
            CheckedArithmetic::Add => {
                match (left.affine, constant(left), right.affine, constant(right)) {
                    (Some((base, offset)), _, _, Some(c))
                    | (_, Some(c), Some((base, offset)), _) => {
                        offset.checked_add(c).map(|offset| (base, offset))
                    }
                    _ => None,
                }
            }
            CheckedArithmetic::Subtract => match (left.affine, constant(right), right.affine) {
                (Some((base, offset)), Some(c), _) => {
                    offset.checked_sub(c).map(|offset| (base, offset))
                }
                // Two numbers measured from the same input differ by a known constant.
                (Some((left_base, left_offset)), _, Some((right_base, right_offset)))
                    if left_base == right_base =>
                {
                    if let Some(difference) = left_offset.checked_sub(right_offset) {
                        result = Value::integer(difference, difference);
                    }
                    None
                }
                _ => None,
            },
            // The checker's own rules for these are `integer_operation`; this path takes `+ - *`.
            _ => None,
        };
        let result = self.relate_arithmetic(operator, left, right, result)?;
        Ok(result)
    }

    pub(super) fn scalar_facts(&mut self, mut value: Value) -> Result<Value> {
        if matches!(value.ty, SourceType::Integer { .. }) {
            self.charge(1)?;
            if let Some(identity) = value.identity {
                let (lower, upper) = self.proof.scalars.get(identity).ok_or_else(|| {
                    self.miswritten(
                        SourceCheckError::Type,
                        SourceCheckCode::ImpossibleClaim,
                        "the conditions here leave no number that this could be",
                        "change one of them",
                    )
                })?;
                value.lower = value.lower.max(lower);
                value.upper = value.upper.min(upper);
            }
            if value.lower > value.upper {
                return Err(Flaw::unexplained(SourceCheckError::Type));
            }
            value.ty = SourceType::Integer {
                lower: value.lower,
                upper: value.upper,
            };
        }
        Ok(value)
    }

    pub(super) fn integer_pattern(&mut self, pattern: &'a Expression) -> Result<I256> {
        match &pattern.value {
            Expr::Literal(LiteralKind::Integer, _) => {}
            Expr::Unary { operator, operand }
                if operator.value == UnaryOperator::Negate
                    && matches!(operand.value, Expr::Literal(LiteralKind::Integer, _)) => {}
            _ => return Err(Flaw::unexplained(SourceCheckError::Type)),
        }
        let value = self.expression(pattern)?;
        assert!(value.identity.is_none());
        assert_eq!(value.lower, value.upper);
        Ok(value.lower)
    }

    pub(super) fn guard_integer(&mut self, value: Value, number: I256) -> Result<()> {
        let mut value = self.scalar_facts(value)?;
        self.scalar(value)?;
        if number < value.lower || number > value.upper {
            return Err(Flaw::unexplained(SourceCheckError::Type));
        }
        value.lower = number;
        value.upper = number;
        self.narrow_scalar(value)?;
        if let Some(identity) = value.identity {
            self.charge(self.proof.integer_guards.len() + 1)?;
            if !self.proof.integer_guards.contains(&(identity, number)) {
                self.proof.integer_guards.push((identity, number));
            }
        }
        Ok(())
    }

    pub(super) fn integer_match_tasks(
        &mut self,
        case: &'a MatchExpression,
        subject: Value,
        expected: Option<SourceType>,
        pending: &mut Vec<aggregates::EvalTask<'a>>,
    ) -> Result<()> {
        use aggregates::EvalTask;
        self.charge_product(case.arms.value.len(), 3)?;
        let subject = self.scalar_facts(subject)?;
        let (lower, upper) = subject
            .integer_domain
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
        let mut numbers = Vec::new();
        for arm in &case.arms.value {
            if let MatchPattern::Else { .. } = &arm.pattern.value {
                let message = "a case over a number names every number, and takes no `else` yet";
                let fix = "compare the number instead, as in `when n = 0 then 1 else 2`";
                let kind = SourceCheckError::Unsupported;
                return Err(self
                    .miswritten(kind, SourceCheckCode::NotSupported, message, fix)
                    .at(arm.pattern.span_id));
            }
            let MatchPattern::Integer(pattern) = &arm.pattern.value else {
                return Err(self.explain_type(
                    SourceCheckCode::ArmDoesNotFit,
                    format!("this case is over a number, so each arm starts with a number"),
                    explain::Support::Fix("write the arm as `0 then ...`".to_owned()),
                ));
            };
            let number = self.integer_pattern(pattern)?;
            if number < lower || number > upper {
                let detail =
                    format!("this arm takes {number}, but the number is in {lower} to {upper}");
                let support = explain::Support::Fix("remove the arm".to_owned());
                return Err(self.explain(
                    SourceCheckError::Type,
                    SourceCheckCode::ArmNeverTaken,
                    detail,
                    support,
                ));
            }
            numbers.push(number);
        }
        self.integer_coverage(&numbers, lower, upper)?;
        let mut feasible = Vec::new();
        for (index, number) in numbers.iter().enumerate() {
            if self.integer_guards_feasible(&[(subject, *number)])? {
                feasible.push(index);
            }
        }
        let selected = feasible[self.choose(feasible.len())?];
        let subject = aggregates::Subject {
            value: subject,
            local: None,
        };
        pending.push(EvalTask::Arm(&case.arms.value[selected], subject, expected));
        self.charge_product(numbers.len(), feasible.len())?;
        for (index, arm) in case.arms.value.iter().enumerate() {
            // Every feasible arm is checked by exhaustive world replay. Only
            // impossible arms need an additional detached static check.
            if index != selected && !feasible.contains(&index) {
                pending.push(EvalTask::ValidateIntegerArm(
                    &arm.value,
                    case.subject.span_id,
                    subject.value,
                    numbers[index],
                    expected,
                ));
            }
        }
        Ok(())
    }

    fn integer_coverage(&mut self, numbers: &[I256], lower: I256, upper: I256) -> Result<()> {
        // Sorting costs depend on arm count, never on an I256 interval's width.
        self.charge_product(numbers.len(), numbers.len().max(1))?;
        let mut sorted = numbers.to_vec();
        sorted.sort_unstable();
        for pair in sorted.windows(2) {
            if pair[0] == pair[1] {
                return Err(self.explain(
                    SourceCheckError::Duplicate,
                    SourceCheckCode::DuplicateArm,
                    format!("the number {} already has an arm", pair[0]),
                    explain::Support::Fix("remove one of the two arms".to_owned()),
                ));
            }
        }
        if sorted.first() != Some(&lower) || sorted.last() != Some(&upper) {
            return Err(self.number_without_arm(&sorted, lower, upper));
        }
        for pair in sorted.windows(2) {
            if pair[0].checked_add(I256::ONE) != Some(pair[1]) {
                return Err(self.number_without_arm(&sorted, lower, upper));
            }
        }
        Ok(())
    }

    pub(super) fn integer_guards_feasible(&mut self, guards: &[(Value, I256)]) -> Result<bool> {
        self.charge(self.proof.scalars.len() + guards.len())?;
        let saved = self.proof.scalars.clone();
        let mut result = Ok(true);
        for (value, number) in guards {
            let narrowed = (|| {
                let mut value = self.scalar_facts(*value)?;
                if *number < value.lower || *number > value.upper {
                    return Err(Flaw::unexplained(SourceCheckError::Type));
                }
                value.lower = *number;
                value.upper = *number;
                self.narrow_scalar(value)
            })();
            match narrowed {
                Ok(()) => {}
                Err(Flaw {
                    kind: SourceCheckError::Type,
                    ..
                }) => {
                    result = Ok(false);
                    break;
                }
                Err(error) => {
                    result = Err(error);
                    break;
                }
            }
        }
        self.proof.scalars = saved;
        result
    }

    pub(super) fn hypothetical_integer(&mut self, mut value: Value, number: I256) -> Result<Value> {
        self.charge(
            self.proof.facts.len()
                + self.proof.integer_guards.len()
                + self.proof.names.len()
                + self.proof.owners.len()
                + 1,
        )?;
        if let Some(identity) = value.identity {
            self.proof
                .facts
                .retain(|(left, _, right)| *left != identity && *right != identity);
            self.proof.integer_guards.retain(|(id, _)| *id != identity);
            let scalar = self
                .proof
                .scalars
                .get_mut(identity)
                .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
            *scalar = (number, number);
            for (_, alias) in &mut self.proof.names {
                if alias.identity == Some(identity) {
                    alias.lower = number;
                    alias.upper = number;
                }
            }
            for index in 0..self.proof.owners.len() {
                self.charge(self.proof.owners[index].children.len())?;
                for alias in &mut self.proof.owners[index].children {
                    if alias.identity == Some(identity) {
                        alias.lower = number;
                        alias.upper = number;
                    }
                }
            }
        }
        value.lower = number;
        value.upper = number;
        value.ty = SourceType::Integer {
            lower: number,
            upper: number,
        };
        Ok(value)
    }
}
