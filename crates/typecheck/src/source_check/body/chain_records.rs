//! A condition chain as a value graph: a nest of choices, the first arm outermost. Arm `i`'s value
//! is one side of its choice and the rest of the chain the other, so an arm's instructions, and
//! every later condition, run only when no condition before it holds.
//!
//! A condition that combines variant tests with `and`/`or` is not recorded.
use super::*;

impl<'a> Checker<'a> {
    pub(super) fn record_chain(
        &mut self,
        expression: &'a Expression,
        index: usize,
        parameter_count: usize,
        depth: usize,
        arena: &mut Vec<CheckedSourceBodyExpr>,
        scope: &mut Scope<'a>,
    ) -> Option<u32> {
        let Expr::Chain(chain) = &expression.value else {
            return None;
        };
        let Some(arm) = chain.arms.get(index) else {
            return self.record_expr(&chain.otherwise, parameter_count, depth + 1, arena, scope);
        };
        let key = (expression.span_id, index);
        let value = || Arm::Value(&arm.value.value);
        let rest = || Arm::Chain(expression, index + 1);
        if let Some((negated, test)) = super::super::guards::variant_test(&arm.condition) {
            let MatchPattern::Variant(pattern) = &test.pattern.value else {
                return None;
            };
            let (choice, member) = self.record_member_test(
                &test.subject,
                pattern,
                parameter_count,
                depth,
                arena,
                scope,
            )?;
            let arms = if negated {
                [(rest(), None), (value(), None)]
            } else {
                [(value(), Some(member)), (rest(), None)]
            };
            return self.record_member_choice(
                key,
                &choice,
                arms,
                member,
                parameter_count,
                depth,
                arena,
                scope,
            );
        }
        let condition =
            self.record_condition(&arm.condition, false, parameter_count, depth, arena, scope)?;
        let sides = [(true, value()), (false, rest())].map(|(holds, arm)| Side {
            arm,
            facts: condition.told(holds),
            holds,
            member: None,
        });
        self.record_choice(
            key,
            &condition.test,
            sides,
            parameter_count,
            depth,
            arena,
            scope,
        )
    }
}
