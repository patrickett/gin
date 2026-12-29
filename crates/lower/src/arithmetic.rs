//! Arithmetic on numbers, and reducing into a wrapping domain.

use super::*;

impl Context<'_> {
    /// The bits a number of `ty` is held in inside a function, and whether its range goes below
    /// zero; `None` for anything else, which is held in `i64` registers.
    pub(crate) fn held(&self, ty: &SourceType) -> Option<(u32, bool)> {
        if !matches!(
            ty,
            SourceType::Integer { .. } | SourceType::Aggregate { .. }
        ) {
            return None;
        }
        self.number_bits(ty)
    }

    /// The bits each register of a value of `ty` is held in inside a function (see
    /// [`Facts::register_kinds`]): a 128-bit number is one `i128`.
    pub(crate) fn kinds(&self, ty: &SourceType) -> Option<Vec<Held>> {
        if self.wide_number(ty) {
            return Some(vec![self.held(ty).unwrap_or((128, true))]);
        }
        self.register_kinds(ty)
    }

    /// The MLIR types of the registers of a value of `ty`, joined as a list of them is.
    pub(crate) fn register_types(&self, ty: &SourceType) -> Option<String> {
        Some(kind_types(&self.kinds(ty)?))
    }

    /// `value`, a `from`, held in `bits`; a value of anything but a number is left as it is.
    pub(crate) fn resize(
        &self,
        value: &str,
        from: &SourceType,
        bits: u32,
        name: &str,
        ops: &mut Vec<String>,
    ) -> String {
        match self.held(from) {
            Some(held) => convert(value, held, bits, name, ops),
            None => value.to_owned(),
        }
    }

    /// `value`, a `ty`, in whole `i64` registers, as it is stored in a slot and passed to what
    /// reads whole registers. A 128-bit number is left as it is.
    pub(crate) fn to_register(
        &self,
        value: &str,
        ty: &SourceType,
        name: &str,
        ops: &mut Vec<String>,
    ) -> String {
        match self.kinds(ty) {
            Some(kinds) => reshape(value, &kinds, &vec![WHOLE; kinds.len()], name, ops)
                .unwrap_or_else(|| value.to_owned()),
            None => value.to_owned(),
        }
    }

    /// The value of `ty` whole `i64` registers hold, the reverse of `to_register`.
    pub(crate) fn out_of_register(
        &self,
        value: &str,
        ty: &SourceType,
        name: &str,
        ops: &mut Vec<String>,
    ) -> String {
        match self.kinds(ty) {
            Some(kinds) => reshape(value, &vec![WHOLE; kinds.len()], &kinds, name, ops)
                .unwrap_or_else(|| value.to_owned()),
            None => value.to_owned(),
        }
    }

    /// `value`, a `from`, in the registers it is passed in as `passed` says (see
    /// [`Facts::passed_registers`]): each in its own bits, or a whole `i64`.
    pub(crate) fn to_passed(
        &self,
        value: &str,
        from: &SourceType,
        passed: &[Option<Held>],
        name: &str,
        ops: &mut Vec<String>,
    ) -> Option<String> {
        reshape(value, &self.kinds(from)?, &passed_kinds(passed), name, ops)
    }

    /// The value of `ty` registers passed as `passed` hold, the reverse of `to_passed`.
    pub(crate) fn out_of_passed(
        &self,
        value: &str,
        passed: &[Option<Held>],
        ty: &SourceType,
        name: &str,
        ops: &mut Vec<String>,
    ) -> Option<String> {
        reshape(value, &passed_kinds(passed), &self.kinds(ty)?, name, ops)
    }

    /// `value`, a `from`, as a `to` is held: each register resized to the bits the other holds
    /// it in. A 128-bit number, and a value of another count of registers, is left as it is.
    pub(crate) fn retype(
        &self,
        value: &str,
        from: &SourceType,
        to: &SourceType,
        name: &str,
        ops: &mut Vec<String>,
    ) -> String {
        match (self.kinds(from), self.kinds(to)) {
            // Worked out in 128 bits and proved to be a number of `to`, which needs fewer.
            (Some(from), Some(to)) if from.len() == 1 && to.len() == 1 && from[0].0 > to[0].0 => {
                convert(value, from[0], to[0].0, name, ops)
            }
            (Some(from), Some(to)) => {
                reshape(value, &from, &to, name, ops).unwrap_or_else(|| value.to_owned())
            }
            _ => value.to_owned(),
        }
    }

    /// The width in bits numbers of `types` are worked on together in when read as signed: the
    /// narrowest that holds each of them signed, and none is held wider than.
    pub(crate) fn signed_width(&self, types: &[&SourceType]) -> Option<u32> {
        let mut width = 8;
        for ty in types {
            let SourceType::Integer { lower, upper } = self.range_bounds(ty)? else {
                return None;
            };
            let (lower, upper) = (lower.to_i128()?, upper.to_i128()?);
            let bits = [8, 16, 32, 64]
                .into_iter()
                .find(|bits| lower >= -(1i128 << (bits - 1)) && upper < (1i128 << (bits - 1)))?;
            width = width.max(bits).max(self.held(ty)?.0);
        }
        Some(width)
    }

    /// `%{name}`, the comparison by `predicate` of `left` and `right`, numbers of `types`, in a
    /// width that holds both: signed when both fit `i64`, else the whole register.
    pub(crate) fn compare(
        &self,
        name: &str,
        predicate: &str,
        (left, right): (&str, &str),
        types: [&SourceType; 2],
        ops: &mut Vec<String>,
    ) -> Option<()> {
        let width = if types.iter().all(|ty| fits_i64(ty)) {
            self.signed_width(&types)?
        } else {
            64
        };
        let left = self.resize(left, types[0], width, &format!("{name}l"), ops);
        let right = self.resize(right, types[1], width, &format!("{name}r"), ops);
        ops.push(format!(
            "    %{name} = arith.cmpi {predicate}, {left}, {right} : i{width}"
        ));
        Some(())
    }

    /// `value` (a number of `ty`) as an `i128`: a 128-bit number already is one, and any other
    /// number is extended by its sign. The extension, when one is made, is named `%wide{id}`.
    pub(crate) fn widened(
        &self,
        value: &str,
        ty: &SourceType,
        id: usize,
        ops: &mut Vec<String>,
    ) -> String {
        self.resize(value, ty, 128, &format!("wide{id}"), ops)
    }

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
            return Some(self.resize(value, &expr.ty, 128, &format!("mw{node}_{reader}"), ops));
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
pub(crate) fn remainder_divisor(
    value: &str,
    id: usize,
    bits: u32,
    ops: &mut Vec<String>,
) -> String {
    let divisor = format!("%rem_divisor{id}");
    ops.push(format!(
        "    %rem_negative_one{id} = arith.constant -1 : i{bits}"
    ));
    ops.push(format!("    %rem_one{id} = arith.constant 1 : i{bits}"));
    ops.push(format!(
        "    %rem_negative{id} = arith.cmpi eq, {value}, %rem_negative_one{id} : i{bits}"
    ));
    ops.push(format!(
        "    {divisor} = arith.select %rem_negative{id}, %rem_one{id}, {value} : i{bits}"
    ));
    divisor
}

/// `value`, registers held as `from` says, held as `to` says, one by one, the `k`th named
/// `%{name}_{k}` (`%{name}` when it is the only one). A register of 128 bits is left as it is.
/// `None` when the two differ in count.
pub(crate) fn reshape(
    value: &str,
    from: &[Held],
    to: &[Held],
    name: &str,
    ops: &mut Vec<String>,
) -> Option<String> {
    let parts = registers(value);
    if parts.len() != from.len() || from.len() != to.len() {
        return None;
    }
    let mut made = Vec::with_capacity(parts.len());
    for (k, (part, (from, to))) in parts.iter().zip(from.iter().zip(to)).enumerate() {
        let named = match parts.len() {
            1 => name.to_owned(),
            _ => format!("{name}_{k}"),
        };
        made.push(match from.0 > 64 || to.0 > 64 {
            true => (*part).to_owned(),
            false => convert(part, *from, to.0, &named, ops),
        });
    }
    Some(made.join(", "))
}

/// The registers of `value`, a list of them joined with `, `; none for an empty one.
pub(crate) fn registers(value: &str) -> Vec<&str> {
    value.split(", ").filter(|part| !part.is_empty()).collect()
}

/// The MLIR types of registers held as `kinds` says, joined as a list of them is.
pub(crate) fn kind_types(kinds: &[Held]) -> String {
    kinds
        .iter()
        .map(|(bits, _)| format!("i{bits}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// How registers passed as `passed` says are held: a whole one as `i64`.
pub(crate) fn passed_kinds(passed: &[Option<Held>]) -> Vec<Held> {
    passed.iter().map(|kind| kind.unwrap_or(WHOLE)).collect()
}

/// `value`, held in `from` bits and signed when `signed`, held in `to` bits as `%{name}`:
/// extended by its sign, or cut to its low bits. The same width is `value` itself.
pub(crate) fn convert(
    value: &str,
    (from, signed): (u32, bool),
    to: u32,
    name: &str,
    ops: &mut Vec<String>,
) -> String {
    let operation = match from.cmp(&to) {
        std::cmp::Ordering::Equal => return value.to_owned(),
        std::cmp::Ordering::Less if signed => "arith.extsi",
        std::cmp::Ordering::Less => "arith.extui",
        std::cmp::Ordering::Greater => "arith.trunci",
    };
    ops.push(format!(
        "    %{name} = {operation} {value} : i{from} to i{to}"
    ));
    format!("%{name}")
}

pub(crate) fn non_negative(ty: &SourceType) -> bool {
    matches!(ty, SourceType::Integer { lower, .. } if lower.to_i128().is_some_and(|lower| lower >= 0))
}
