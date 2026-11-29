//! 128-bit numbers: one `i128` inside a function, two registers (low, high) where values are stored.

use super::*;

impl Context<'_> {
    /// Whether `ty`, a parameter type of `callee` written in its own module, is a 128-bit number.
    pub(crate) fn wide_parameter(&self, callee: CheckedSourceCallee, ty: &SourceType) -> bool {
        match callee {
            CheckedSourceCallee::Dependency { dependency, .. } if self.module_world_differs() => {
                self.dependency(dependency)
                    .is_some_and(|there| there.wide_number(ty))
            }
            _ => self.wide_number(ty),
        }
    }

    /// `value`, a `ty`, as an `i128`: a 128-bit number already is one, and a number in a
    /// register, or a domain over one, is extended by its sign.
    /// The extension, when one is made, is named `%aw{name}`.
    pub(crate) fn as_wide(
        &self,
        value: &str,
        ty: &SourceType,
        name: &str,
        ops: &mut Vec<String>,
    ) -> String {
        if self.wide_number(ty) {
            return value.to_owned();
        }
        let number = self
            .domain_of(ty)
            .and_then(|schema| self.file.aggregates.get(schema)?.fields.first())
            .map_or(*ty, |field| field.ty);
        let name = format!("%aw{name}");
        let extend = if fits_i64(&number) {
            "arith.extsi"
        } else {
            "arith.extui"
        };
        ops.push(format!("    {name} = {extend} {value} : i64 to i128"));
        name
    }

    /// A record field's registers from the value given for it: a 128-bit number is split into
    /// its low and high bits, anything else is coerced to the declared type.
    pub(crate) fn field_registers(
        &self,
        value: &str,
        given: &SourceType,
        expected: &SourceType,
        position: usize,
        ops: &mut Vec<String>,
    ) -> Option<String> {
        if !self.wide_number(expected) {
            return self.coerce(value, given, expected, position, ops);
        }
        let wide = self.as_wide(value, given, &format!("f{position}"), ops);
        Some(split_wide(&wide, format!("f{position}"), ops))
    }

    /// The value a field's `registers` hold, the reverse of `field_registers`.
    pub(crate) fn field_value(
        &self,
        ty: &SourceType,
        registers: Vec<String>,
        id: usize,
        ops: &mut Vec<String>,
    ) -> Option<String> {
        if !self.wide_number(ty) {
            return Some(registers.join(", "));
        }
        let [low, high] = <[String; 2]>::try_from(registers).ok()?;
        Some(join_wide(&[low, high], format!("f{id}"), ops))
    }
}

/// `then_value` when `condition` holds, else `else_value`: both one `i128`. Named `%{id}`.
pub(crate) fn select_wide(
    id: &str,
    condition: &str,
    then_value: &str,
    else_value: &str,
    ops: &mut Vec<String>,
) -> String {
    let name = format!("%{id}");
    ops.push(format!(
        "    {name} = arith.select {condition}, {then_value}, {else_value} : i128"
    ));
    name
}

/// One `i128` from its two registers, low bits first.
pub(crate) fn join_wide(
    parts: &[String; 2],
    id: impl std::fmt::Display,
    ops: &mut Vec<String>,
) -> String {
    let name = format!("%jw{id}");
    ops.push(format!(
        "    {name}_l = arith.extui {} : i64 to i128",
        parts[0]
    ));
    ops.push(format!(
        "    {name}_h = arith.extui {} : i64 to i128",
        parts[1]
    ));
    ops.push(format!("    {name}_k = arith.constant 64 : i128"));
    ops.push(format!(
        "    {name}_s = arith.shli {name}_h, {name}_k : i128"
    ));
    ops.push(format!("    {name} = arith.ori {name}_l, {name}_s : i128"));
    name
}

/// The two registers of an `i128`, low bits first, joined as a record's are.
pub(crate) fn split_wide(value: &str, id: impl std::fmt::Display, ops: &mut Vec<String>) -> String {
    let name = format!("%sw{id}");
    ops.push(format!("    {name}_l = arith.trunci {value} : i128 to i64"));
    ops.push(format!("    {name}_k = arith.constant 64 : i128"));
    ops.push(format!(
        "    {name}_s = arith.shrui {value}, {name}_k : i128"
    ));
    ops.push(format!(
        "    {name}_h = arith.trunci {name}_s : i128 to i64"
    ));
    format!("{name}_l, {name}_h")
}

pub(crate) fn fits_i128(ty: &SourceType) -> bool {
    matches!(ty, SourceType::Integer { lower, upper } if lower.to_i128().is_some() && upper.to_i128().is_some())
}

/// `value` as a 128-bit number: itself when its type is wider than a register, else extended
/// (sign for a signed register, zero for an unsigned one).
pub(crate) fn widened(value: &str, ty: &SourceType, id: usize, ops: &mut Vec<String>) -> String {
    if is_wide(ty) {
        return value.to_owned();
    }
    let name = format!("%wide{id}");
    let extend = if fits_i64(ty) {
        "arith.extsi"
    } else {
        "arith.extui"
    };
    ops.push(format!("    {name} = {extend} {value} : i64 to i128"));
    name
}
