//! Whether two pieces of syntax are written alike, wherever each stands. A form not listed is
//! unlike everything, itself included.

use crate::{
    Argument, ClauseItem, Contract, DomainBase, Expr, Expression, RefinementPredicate, Spanned,
    TypeDomain,
};

#[must_use]
pub fn same_contract(left: &Contract, right: &Contract) -> bool {
    all(&left.items, &right.items, |left, right| {
        match (&left.value, &right.value) {
            (ClauseItem::Transition(left), ClauseItem::Transition(right)) => {
                same(&left.place, &right.place) && same(&left.value, &right.value)
            }
            (ClauseItem::Claim(left), ClauseItem::Claim(right)) => same_predicate(left, right),
            _ => false,
        }
    })
}

fn all<T>(left: &[T], right: &[T], same: impl Fn(&T, &T) -> bool) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .all(|(left, right)| same(left, right))
}

fn same_predicate(left: &RefinementPredicate, right: &RefinementPredicate) -> bool {
    use RefinementPredicate::{Expression, ImplicitComparison, ImplicitDomain};
    match (left, right) {
        (Expression(left), Expression(right)) => same(left, right),
        (
            ImplicitComparison { operator, right },
            ImplicitComparison {
                operator: other,
                right: other_right,
            },
        ) => operator.value == other.value && same(right, other_right),
        (ImplicitDomain(left), ImplicitDomain(right)) => same_domain(&left.value, &right.value),
        _ => false,
    }
}

fn same_domain(left: &TypeDomain, right: &TypeDomain) -> bool {
    let base = match (&left.base.value, &right.base.value) {
        (DomainBase::Expression(left), DomainBase::Expression(right)) => same(left, right),
        (
            DomainBase::Range { lower, upper, .. },
            DomainBase::Range {
                lower: other_lower,
                upper: other_upper,
                ..
            },
        ) => same(lower, other_lower) && same(upper, other_upper),
        _ => false,
    };
    base && all(&left.refinements, &right.refinements, |left, right| {
        same_predicate(&left.value.predicate.value, &right.value.predicate.value)
    })
}

fn same_argument(left: &Spanned<Argument>, right: &Spanned<Argument>) -> bool {
    match (&left.value, &right.value) {
        (Argument::Positional(left), Argument::Positional(right)) => same(left, right),
        (
            Argument::Named { name, value },
            Argument::Named {
                name: other,
                value: other_value,
            },
        ) => name.value == other.value && same(value, other_value),
        _ => false,
    }
}

fn same(left: &Expression, right: &Expression) -> bool {
    match (&left.value, &right.value) {
        (Expr::Name(left), Expr::Name(right)) => left == right,
        (Expr::Literal(kind, spelling), Expr::Literal(other_kind, other_spelling)) => {
            kind == other_kind && spelling == other_spelling
        }
        (Expr::Query { name, .. }, Expr::Query { name: other, .. }) => name.value == other.value,
        (Expr::Case { name, .. }, Expr::Case { name: other, .. }) => same(name, other),
        (Expr::Group(left), Expr::Group(right)) => same(left, right),
        (
            Expr::Member { base, name },
            Expr::Member {
                base: other_base,
                name: other_name,
            },
        ) => name.value == other_name.value && same(base, other_base),
        (
            Expr::Call { callee, arguments },
            Expr::Call {
                callee: other_callee,
                arguments: other_arguments,
            },
        ) => {
            same(callee, other_callee)
                && all(&arguments.value, &other_arguments.value, same_argument)
        }
        (
            Expr::Unary { operator, operand },
            Expr::Unary {
                operator: other_operator,
                operand: other_operand,
            },
        ) => operator.value == other_operator.value && same(operand, other_operand),
        (
            Expr::Binary {
                left,
                operator,
                right,
            },
            Expr::Binary {
                left: other_left,
                operator: other_operator,
                right: other_right,
            },
        ) => {
            operator.value == other_operator.value
                && same(left, other_left)
                && same(right, other_right)
        }
        (
            Expr::Range { start, end, .. },
            Expr::Range {
                start: other_start,
                end: other_end,
                ..
            },
        ) => same(start, other_start) && same(end, other_end),
        (
            Expr::Cast { value, target, .. },
            Expr::Cast {
                value: other_value,
                target: other_target,
                ..
            },
        ) => same(value, other_value) && same(target, other_target),
        (Expr::Select(left), Expr::Select(right)) => {
            same(&left.base, &right.base)
                && same(&left.index, &right.index)
                && match (&left.length, &right.length) {
                    (None, None) => true,
                    (Some(left), Some(right)) => same(&left.value, &right.value),
                    _ => false,
                }
        }
        (Expr::NumericSelect(left), Expr::NumericSelect(right)) => {
            same(&left.base, &right.base) && same(&left.index, &right.index)
        }
        _ => false,
    }
}
