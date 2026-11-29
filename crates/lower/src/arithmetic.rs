//! Arithmetic on numbers, and reducing into a wrapping domain.

use super::*;

impl Context<'_> {
    /// The low 128 bits of node `node`, read by the wrap `reader`: a value already made, or an
    /// addition, subtraction, multiplication, bit operation or left shift of such, made here.
    /// A node the operand reaches more than once (a value bound once and read twice) is made
    /// once: `made` holds the name each node of this wrap was given.
    pub(crate) fn modular(
        &self,
        body: &CheckedSourceBody,
        node: u32,
        reader: usize,
        values: &[Option<String>],
        made: &mut std::collections::HashMap<u32, String>,
        ops: &mut Vec<String>,
    ) -> Option<String> {
        if let Some(name) = made.get(&node) {
            return Some(name.clone());
        }
        let name = self.modular_once(body, node, reader, values, made, ops)?;
        made.insert(node, name.clone());
        Some(name)
    }

    fn modular_once(
        &self,
        body: &CheckedSourceBody,
        node: u32,
        reader: usize,
        values: &[Option<String>],
        made: &mut std::collections::HashMap<u32, String>,
        ops: &mut Vec<String>,
    ) -> Option<String> {
        let expr = body.expressions.get(node as usize)?;
        if let Some(value) = values.get(node as usize)?.as_ref() {
            if self.wide_number(&expr.ty) {
                return Some(value.clone());
            }
            if !fits_register(&expr.ty) {
                return None;
            }
            let name = format!("%mw{node}_{reader}");
            let extend = if fits_i64(&expr.ty) {
                "arith.extsi"
            } else {
                "arith.extui"
            };
            ops.push(format!("    {name} = {extend} {value} : i64 to i128"));
            return Some(name);
        }
        let CheckedSourceBodyKind::Binary {
            operator,
            left,
            right,
        } = expr.kind
        else {
            return None;
        };
        let operation = modular_operation(operator)?;
        if operator == CheckedArithmetic::ShiftLeft
            && !shift_below(&body.expressions[right as usize].ty, 128)?
        {
            return None;
        }
        let left = self.modular(body, left, reader, values, made, ops)?;
        let right = self.modular(body, right, reader, values, made, ops)?;
        let name = format!("%m{node}_{reader}");
        ops.push(format!("    {name} = {operation} {left}, {right} : i128"));
        Some(name)
    }
}

/// Reduce `x` into `lower..=upper` modulo the range width: the congruent value inside it.
/// `operand` is the interval `x` was proved to lie in; every intermediate must fit `i64`.
pub(crate) fn lower_wrap(
    id: usize,
    (low, high): (i128, i128),
    operand: &SourceType,
    x: &str,
    ops: &mut Vec<String>,
) -> Option<Option<String>> {
    let width = high.checked_sub(low)?.checked_add(1)?;
    let SourceType::Integer {
        lower: from,
        upper: to,
    } = operand
    else {
        return None;
    };
    let (from, to) = (from.to_i128()?, to.to_i128()?);
    // x - low, then the remainder plus one width, must stay inside i64.
    let reach = [from.checked_sub(low)?, to.checked_sub(low)?]
        .into_iter()
        .chain([width.checked_mul(2)?])
        .map(i128::unsigned_abs);
    if width > i128::from(i64::MAX) / 2 || reach.into_iter().any(|r| r > i64::MAX as u128 / 2) {
        return None;
    }
    let (low, width) = (i64::try_from(low).ok()?, i64::try_from(width).ok()?);
    ops.push(format!("    %w{id}_lo = arith.constant {low} : i64"));
    ops.push(format!("    %w{id}_wd = arith.constant {width} : i64"));
    ops.push(format!("    %w{id}_d = arith.subi {x}, %w{id}_lo : i64"));
    ops.push(format!(
        "    %w{id}_r = arith.remsi %w{id}_d, %w{id}_wd : i64"
    ));
    ops.push(format!(
        "    %w{id}_p = arith.addi %w{id}_r, %w{id}_wd : i64"
    ));
    ops.push(format!(
        "    %w{id}_m = arith.remsi %w{id}_p, %w{id}_wd : i64"
    ));
    ops.push(format!(
        "    %w{id}_out = arith.addi %w{id}_m, %w{id}_lo : i64"
    ));
    Some(Some(format!("%w{id}_out")))
}

/// The operation of `operator` when its low 128 bits depend only on its operands' low 128 bits.
pub(crate) fn modular_operation(operator: CheckedArithmetic) -> Option<&'static str> {
    match operator {
        CheckedArithmetic::Add => Some("arith.addi"),
        CheckedArithmetic::Subtract => Some("arith.subi"),
        CheckedArithmetic::Multiply => Some("arith.muli"),
        CheckedArithmetic::BitAnd => Some("arith.andi"),
        CheckedArithmetic::BitOr => Some("arith.ori"),
        CheckedArithmetic::BitXor => Some("arith.xori"),
        CheckedArithmetic::ShiftLeft => Some("arith.shli"),
        _ => None,
    }
}

/// A shift by the register's width or more is undefined in the machine: the amount must be
/// provably below `bits`, not only below what the checker allows.
pub(crate) fn shift_below(amount: &SourceType, bits: i128) -> Option<bool> {
    let SourceType::Integer { lower, upper } = *amount else {
        return None;
    };
    let (lower, upper) = (lower.to_i128()?, upper.to_i128()?);
    Some(lower >= 0 && upper < bits)
}

pub(crate) fn integer_contains(ty: &SourceType, value: i64) -> bool {
    matches!(ty, SourceType::Integer { lower, upper }
        if lower.to_i64().is_some_and(|lower| lower <= value)
            && upper.to_i64().is_some_and(|upper| value <= upper))
}

// LLVM's signed remainder is undefined for MIN % -1, but n % 1 gives the same zero result.
pub(crate) fn remainder_divisor(value: &str, id: usize, ops: &mut Vec<String>) -> String {
    let divisor = format!("%rem_divisor{id}");
    ops.push(format!(
        "    %rem_negative_one{id} = arith.constant -1 : i64"
    ));
    ops.push(format!("    %rem_one{id} = arith.constant 1 : i64"));
    ops.push(format!(
        "    %rem_negative{id} = arith.cmpi eq, {value}, %rem_negative_one{id} : i64"
    ));
    ops.push(format!(
        "    {divisor} = arith.select %rem_negative{id}, %rem_one{id}, {value} : i64"
    ));
    divisor
}

pub(crate) fn non_negative(ty: &SourceType) -> bool {
    matches!(ty, SourceType::Integer { lower, .. } if lower.to_i128().is_some_and(|lower| lower >= 0))
}
