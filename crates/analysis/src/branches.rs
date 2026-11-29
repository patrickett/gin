//! The two arms of a choice, each run only when taken, and how likely the choice's test is to
//! hold, from the checker's ranges.

use num_traits::ToPrimitive;
use typecheck::{CheckedArithmetic, CheckedSourceBody, CheckedSourceBodyKind, SourceType};

/// The two arms of choice `id` as node ranges, each lowered in its own branch so that only the
/// arm taken runs, as in Rust (LLVM turns a branch whose arms are cheap back into a select).
/// `None` when an arm's value is not computed in its own arm or before the choice, which the
/// checker does not record: such arms are selected from, or refused if one runs an instruction.
pub fn branch_arms(
    body: &CheckedSourceBody,
    id: usize,
) -> Option<(std::ops::Range<usize>, std::ops::Range<usize>)> {
    let (first, second) = typecheck::regions::lazy_arms(body, id, &|_| true)?;
    let (taken, other) = match &body.expressions[id].kind {
        CheckedSourceBodyKind::Select {
            then_branch,
            else_branch,
            ..
        } => (*then_branch, *else_branch),
        CheckedSourceBodyKind::Match {
            arms,
            region: Some(region),
            ..
        } => {
            let mut others = arms.iter().filter(|arm| arm.body != region.member_body);
            let other = others.next()?.body;
            if others.any(|arm| arm.body != other) {
                return None;
            }
            (region.member_body, other)
        }
        _ => return None,
    };
    let held = |value: u32, own: &std::ops::Range<usize>| {
        own.contains(&(value as usize)) || (value as usize) < first.start
    };
    (held(taken, &first) && held(other, &second)).then_some((first, second))
}

/// A choice of a body, as the backend lowers it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Choice {
    pub node: usize,
    /// Each arm runs in its own branch, only when taken ([`branch_arms`]); otherwise both arms
    /// are computed and one is selected.
    pub branch: bool,
    /// How likely the arm written first (a `when`'s own) is to be taken: the share of the values
    /// in range that take it ([`holding_probability`]). `None` when it is not known, or when
    /// every value or none takes it.
    pub first_arm: Option<f64>,
}

/// Every choice of `body`, in node order.
pub fn choices(body: &CheckedSourceBody) -> Vec<Choice> {
    let mut found = Vec::new();
    for (node, expr) in body.expressions.iter().enumerate() {
        let arms = branch_arms(body, node);
        let first_arm = match &expr.kind {
            CheckedSourceBodyKind::Select {
                comparison,
                left,
                right,
                then_branch,
                else_branch,
                ..
            } => holding_probability(body, *comparison, (*left, *right)).map(|holds| {
                // A negated test is recorded with its arms swapped: `when not n is 3` takes its
                // own arm when `n is 3` does not hold.
                let then_first = match &arms {
                    Some((taken, other)) => taken.start <= other.start,
                    None => then_branch <= else_branch,
                };
                if then_first { holds } else { 1.0 - holds }
            }),
            CheckedSourceBodyKind::Match { .. } => None,
            _ => continue,
        };
        found.push(Choice {
            node,
            branch: arms.is_some(),
            first_arm,
        });
    }
    found
}

/// The most values of the number a comparison depends on that are tried to learn how likely it
/// is to hold; see [`holding_probability`].
pub const PROBABLE_VALUES_MAX: i128 = 4096;

/// How likely `left <comparison> right` is to hold, when both depend on one number whose type
/// is a range of at most [`PROBABLE_VALUES_MAX`] values, each taken as equally likely: the
/// share of them for which it holds. The checker's ranges are what Rust's types do not carry;
/// LLVM uses the answer to weigh a branch against a select and to lay out the code.
// TODO(narrowed-probability): weigh the values an earlier `when ... then return` left, not the
// whole declared range: after `when n < 3 then return 0`, a test on `n` of `0 to 99` is still
// weighed over all hundred values instead of `3 to 99`.
pub fn holding_probability(
    body: &CheckedSourceBody,
    comparison: typecheck::InfixOperator,
    (left, right): (u32, u32),
) -> Option<f64> {
    // The numbers the comparison is computed from, or failing that, arithmetic on them whose
    // own range is small (`n % 4` of a large `n`).
    let (unknown, low, high) = [false, true].into_iter().find_map(|stop_at_small| {
        let mut unknowns = Vec::new();
        for node in [left, right] {
            collect_unknowns(body, node, &mut unknowns, stop_at_small, 0)?;
        }
        unknowns.sort_unstable();
        unknowns.dedup();
        let [unknown] = unknowns[..] else {
            return None;
        };
        let (low, high) = small_range(&body.expressions[unknown as usize].ty)?;
        Some((unknown, low, high))
    })?;
    let mut holding = 0u32;
    for value in low..=high {
        let at = |node| evaluate_with(body, node, (unknown, value), 0);
        if holds(comparison, at(left)?, at(right)?)? {
            holding += 1;
        }
    }
    let count = (high - low + 1) as u32;
    (holding != 0 && holding != count).then(|| f64::from(holding) / f64::from(count))
}

/// The range of `ty` when it is an integer range of at most [`PROBABLE_VALUES_MAX`] values.
pub fn small_range(ty: &SourceType) -> Option<(i128, i128)> {
    let SourceType::Integer { lower, upper } = ty else {
        return None;
    };
    let (low, high) = (lower.to_i128()?, upper.to_i128()?);
    (low <= high && high - low < PROBABLE_VALUES_MAX).then_some((low, high))
}

/// The nodes `node` depends on whose values are not computed from constants: parameters, call
/// results and the like, or with `stop_at_small`, arithmetic whose own range is small.
pub fn collect_unknowns(
    body: &CheckedSourceBody,
    node: u32,
    unknowns: &mut Vec<u32>,
    stop_at_small: bool,
    depth: usize,
) -> Option<()> {
    if depth > 32 {
        return None;
    }
    let expr = body.expressions.get(node as usize)?;
    match &expr.kind {
        CheckedSourceBodyKind::Integer(_) => {}
        // Arithmetic is followed down while what it is computed from is small enough to try
        // every value of; otherwise its own small range stands in for them.
        CheckedSourceBodyKind::Binary { left, right, .. }
            if stop_at_small && small_range(&expr.ty).is_some() =>
        {
            let mut below = Vec::new();
            collect_unknowns(body, *left, &mut below, true, depth + 1)?;
            collect_unknowns(body, *right, &mut below, true, depth + 1)?;
            if below
                .iter()
                .all(|&inner| small_range(&body.expressions[inner as usize].ty).is_some())
            {
                unknowns.extend(below);
            } else {
                unknowns.push(node);
            }
        }
        CheckedSourceBodyKind::Binary { left, right, .. } => {
            collect_unknowns(body, *left, unknowns, stop_at_small, depth + 1)?;
            collect_unknowns(body, *right, unknowns, stop_at_small, depth + 1)?;
        }
        CheckedSourceBodyKind::Widen { operand } => {
            collect_unknowns(body, *operand, unknowns, stop_at_small, depth + 1)?;
        }
        CheckedSourceBodyKind::Select {
            left,
            right,
            then_branch,
            else_branch,
            ..
        } => {
            for part in [left, right, then_branch, else_branch] {
                collect_unknowns(body, *part, unknowns, stop_at_small, depth + 1)?;
            }
        }
        _ => unknowns.push(node),
    }
    Some(())
}

/// `node` with `unknown` holding `value`: integers, arithmetic and choices between them.
pub fn evaluate_with(
    body: &CheckedSourceBody,
    node: u32,
    (unknown, value): (u32, i128),
    depth: usize,
) -> Option<i128> {
    if node == unknown {
        return Some(value);
    }
    if depth > 32 {
        return None;
    }
    let at = |node| evaluate_with(body, node, (unknown, value), depth + 1);
    match &body.expressions.get(node as usize)?.kind {
        CheckedSourceBodyKind::Integer(number) => number.to_i128(),
        CheckedSourceBodyKind::Widen { operand } => at(*operand),
        CheckedSourceBodyKind::Binary {
            operator,
            left,
            right,
        } => {
            let (left, right) = (at(*left)?, at(*right)?);
            match operator {
                CheckedArithmetic::Add => left.checked_add(right),
                CheckedArithmetic::Subtract => left.checked_sub(right),
                CheckedArithmetic::Multiply => left.checked_mul(right),
                CheckedArithmetic::Divide => left.checked_div(right),
                CheckedArithmetic::Remainder => left.checked_rem(right),
                _ => None,
            }
        }
        CheckedSourceBodyKind::Select {
            comparison,
            left,
            right,
            then_branch,
            else_branch,
            ..
        } => {
            if holds(*comparison, at(*left)?, at(*right)?)? {
                at(*then_branch)
            } else {
                at(*else_branch)
            }
        }
        _ => None,
    }
}

pub fn holds(comparison: typecheck::InfixOperator, left: i128, right: i128) -> Option<bool> {
    use typecheck::InfixOperator as Op;
    Some(match comparison {
        Op::Equal => left == right,
        Op::Less => left < right,
        Op::LessOrEqual => left <= right,
        Op::Greater => left > right,
        Op::GreaterOrEqual => left >= right,
        _ => return None,
    })
}
