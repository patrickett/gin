//! Compile-time evaluation of recorded bodies.
//!
//! The rule this module serves: when every input of an operation is known at compile
//! time, the operation is evaluated at compile time. A recorded body is pure data, so
//! it can be run here with no machine and no code generation; a consumer that holds the
//! constant arguments of a call gets the call's value, not a call.
//!
//! The arithmetic in this file is the single definition of `+`, `-` and `*` on exact
//! integers: the checker derives result domains with [`interval`], recording and this
//! evaluator compute values with [`apply`], and a lowering never has to guess.

use super::SourceType;
use super::body::{
    CheckedArithmetic, CheckedSourceBody, CheckedSourceBodyKind, CheckedSourceCallee, InfixOperator,
};
use i256::I256;

/// A value the evaluator can hold: an exact integer, or a record of values in schema
/// field order. Records are what Gin machine models are made of, so they are evaluated
/// like any other data. A record names its schema, which is what tells the members of a
/// sum apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Evaluated {
    Integer(I256),
    Record {
        schema: u32,
        fields: Vec<Evaluated>,
    },
    /// An array's elements, in order.
    Array(Vec<Evaluated>),
}

impl Evaluated {
    /// The numbers of an array of them, a named number as the number it holds.
    pub fn numbers(&self) -> Option<Vec<I256>> {
        let Self::Array(elements) = self else {
            return None;
        };
        elements
            .iter()
            .map(|element| match element {
                Self::Integer(value) => Some(*value),
                Self::Record { fields, .. } => match fields.as_slice() {
                    [Self::Integer(value)] => Some(*value),
                    _ => None,
                },
                Self::Array(_) => None,
            })
            .collect()
    }
}

/// Bodies the evaluator may enter when a body calls another function.
pub trait BodyResolver {
    /// `None` when the callee has no recorded body here (for example a function of a
    /// dependency, whose capsule is body-free). Evaluation then stops, never guesses.
    fn body(&self, callee: CheckedSourceCallee) -> Option<&CheckedSourceBody>;

    /// The body `callee` names when a body whose calls are numbered `within` calls it, and the
    /// numbering that body's own calls use. A run starts in numbering 0; a resolver that reaches
    /// bodies of other modules, each numbering its calls its own way, numbers those itself.
    fn locate(
        &self,
        within: u32,
        callee: CheckedSourceCallee,
    ) -> Option<(&CheckedSourceBody, u32)> {
        Some((self.body(callee)?, within))
    }

    /// The name of the function `callee` names where [`Self::locate`] finds it, for a message
    /// about a run that stopped in it. Empty when the resolver keeps no names.
    fn name(&self, _within: u32, _callee: CheckedSourceCallee) -> &str {
        ""
    }

    /// The construct the recorder declined in the function `callee` names, when that is why it
    /// has no body.
    fn declined(&self, _within: u32, _callee: CheckedSourceCallee) -> Option<&str> {
        None
    }
}

/// Calls the checker's fold follows: nested this deep, evaluation is iterative within one body.
/// A parameter of [`evaluate_value_with`], not a property of the evaluator.
pub const FOLD_DEPTH: usize = 32;

/// `left <operator> right`, or `None` when the exact result does not fit the checker's
/// integer width. Never wraps.
pub fn apply(operator: CheckedArithmetic, left: I256, right: I256) -> Option<I256> {
    match exact_binary(operator.binary(), left, right) {
        Exact::Value(value) => Some(value),
        _ => None,
    }
}

/// What exact integer arithmetic on two constants gives: the value, or why there is none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exact {
    Value(I256),
    /// The exact result does not fit the checker's integer width, or the divisor is zero.
    Overflow,
    /// A shift by a negative amount or by 255 bits or more has no exact meaning.
    ShiftAmount(I256),
    /// Not an arithmetic operator (a comparison, `and`, `or`).
    NotArithmetic,
}

/// The single definition of exact integer arithmetic on constants: `+ - *` and the bit operations
/// (two's complement); `/` and
/// `%` truncate toward zero and a remainder follows its dividend; `<<` is a multiplication by a
/// power of two and `>>` keeps the sign. Never wraps. The constants evaluator and every other
/// consumer of constant arithmetic call this rather than repeat it.
pub fn exact_binary(operator: ast::BinaryOperator, left: I256, right: I256) -> Exact {
    use ast::BinaryOperator as B;
    let result = match operator {
        B::Add => left.checked_add(right),
        B::Subtract => left.checked_sub(right),
        B::Multiply => left.checked_mul(right),
        B::BitAnd => Some(left & right),
        B::BitOr => Some(left | right),
        B::BitXor => Some(left ^ right),
        B::Divide => left.checked_div(right),
        B::Remainder => left.checked_rem(right),
        B::ShiftLeft | B::ShiftRight => {
            if !(right >= I256::ZERO && right < I256::from(255_u32)) {
                return Exact::ShiftAmount(right);
            }
            let amount = right.as_i64() as u32;
            if operator == B::ShiftLeft {
                (I256::ONE << amount).checked_mul(left)
            } else {
                Some(left >> amount)
            }
        }
        _ => return Exact::NotArithmetic,
    };
    result.map_or(Exact::Overflow, Exact::Value)
}

/// Whether `left <comparison> right` holds, or `None` for an operator that is not a comparison of
/// integers. The single definition of the comparisons a `Select` and a `while` test.
pub fn compare(comparison: InfixOperator, left: I256, right: I256) -> Option<bool> {
    Some(match comparison {
        InfixOperator::Equal => left == right,
        InfixOperator::Less => left < right,
        InfixOperator::LessOrEqual => left <= right,
        InfixOperator::Greater => left > right,
        InfixOperator::GreaterOrEqual => left >= right,
        _ => return None,
    })
}

/// `value` reduced into `lower..=upper`: the value congruent to it modulo the domain's
/// width. `None` when the width itself does not fit the checker's integer width.
pub fn wrap_into(value: I256, lower: I256, upper: I256) -> Option<I256> {
    let width = upper.checked_sub(lower)?.checked_add(I256::ONE)?;
    let offset = value.checked_sub(lower)?;
    let remainder = offset.checked_rem(width)?;
    let remainder = if remainder < I256::ZERO {
        remainder.checked_add(width)?
    } else {
        remainder
    };
    remainder.checked_add(lower)
}

/// The exact result domain of `operator` over two domains. Each operation is monotone or
/// bilinear in its operands, so the extremes lie on the corners.
pub fn interval(
    operator: CheckedArithmetic,
    left: (I256, I256),
    right: (I256, I256),
) -> Option<(I256, I256)> {
    use super::integer_ops::result_domain;
    let integer_operation = match operator {
        CheckedArithmetic::Divide => Some(InfixOperator::Divide),
        CheckedArithmetic::Remainder => Some(InfixOperator::Remainder),
        CheckedArithmetic::BitAnd => Some(InfixOperator::BitAnd),
        CheckedArithmetic::BitOr => Some(InfixOperator::BitOr),
        CheckedArithmetic::BitXor => Some(InfixOperator::BitXor),
        CheckedArithmetic::ShiftLeft => Some(InfixOperator::ShiftLeft),
        CheckedArithmetic::ShiftRight => Some(InfixOperator::ShiftRight),
        _ => None,
    };
    // Division and the bit operations are not monotone in their corners: the checker's own rules.
    if let Some(integer_operation) = integer_operation {
        return result_domain(integer_operation, left, right).ok();
    }
    let mut bounds: Option<(I256, I256)> = None;
    for l in [left.0, left.1] {
        for r in [right.0, right.1] {
            let value = apply(operator, l, r)?;
            bounds = Some(match bounds {
                Some((lower, upper)) => (lower.min(value), upper.max(value)),
                None => (value, value),
            });
        }
    }
    bounds
}

/// The integer a body returns for these integer arguments, or `None` when it cannot be
/// known here. `fuel` bounds the total number of nodes evaluated, including callees, so a
/// pathological body costs a bounded amount of compile time and then stays a call.
pub fn evaluate_body(
    body: &CheckedSourceBody,
    arguments: &[I256],
    resolver: &dyn BodyResolver,
    fuel: &mut u64,
) -> Option<I256> {
    let arguments: Vec<Evaluated> = arguments.iter().copied().map(Evaluated::Integer).collect();
    match evaluate_value(body, &arguments, resolver, fuel)? {
        Evaluated::Integer(value) => Some(value),
        Evaluated::Record { .. } | Evaluated::Array(_) => None,
    }
}

/// [`evaluate_body`] for arguments and a result of any evaluable kind.
pub fn evaluate_value(
    body: &CheckedSourceBody,
    arguments: &[Evaluated],
    resolver: &dyn BodyResolver,
    fuel: &mut u64,
) -> Option<Evaluated> {
    evaluate_value_with(body, arguments, resolver, fuel, FOLD_DEPTH)
}

/// [`evaluate_value`] with the call depth the caller allows. The budget is the caller's: one unit
/// (a node evaluated, or a loop pass) and one depth, supplied per use. The checker's fold passes
/// `FOLD_FUEL` and [`FOLD_DEPTH`]. The body runs on the program's one evaluator
/// ([`crate::run`]); anything it stops on (memory it does not hold, a bound call, a twin
/// case) leaves the value unknown.
pub fn evaluate_value_with(
    body: &CheckedSourceBody,
    arguments: &[Evaluated],
    resolver: &dyn BodyResolver,
    fuel: &mut u64,
    depth_max: usize,
) -> Option<Evaluated> {
    if arguments.len() < body_parameters(body) {
        return None;
    }
    let value = from_value(run(body, arguments, resolver, fuel, depth_max).ok()?)?;
    within(body_result(body), &value).then_some(value)
}

/// The value `body`, which takes no arguments, gives, or what stopped its run, if anything did.
pub(super) fn work_out(
    body: &CheckedSourceBody,
    resolver: &dyn BodyResolver,
    fuel: &mut u64,
) -> Result<Evaluated, Option<crate::run::Error>> {
    if body_parameters(body) > 0 {
        return Err(None);
    }
    let value = run(body, &[], resolver, fuel, FOLD_DEPTH).map_err(Some)?;
    from_value(value)
        .filter(|value| within(body_result(body), value))
        .ok_or(None)
}

/// What stops the run of `body`, which takes no arguments, or `None` when it gives a value.
pub(super) fn what_stops(
    body: &CheckedSourceBody,
    resolver: &dyn BodyResolver,
    fuel: &mut u64,
) -> Option<crate::run::Error> {
    run(body, &[], resolver, fuel, FOLD_DEPTH).err()
}

fn run(
    body: &CheckedSourceBody,
    arguments: &[Evaluated],
    resolver: &dyn BodyResolver,
    fuel: &mut u64,
    depth_max: usize,
) -> Result<crate::run::Value<u32>, crate::run::Error> {
    use crate::run::{Interpreter, Limits, Resolved, ResolvedAt};
    let limits = Limits {
        fuel: *fuel,
        calls: depth_max + 1,
    };
    let mut interpreter = Interpreter::over(Resolved::new(resolver), limits);
    let arguments = arguments.iter().map(to_value).collect();
    let root = ResolvedAt {
        body,
        within: 0,
        name: "",
    };
    let outcome = interpreter.invoke(root, Vec::new(), arguments);
    *fuel = fuel.saturating_sub(interpreter.steps());
    Ok(outcome?.value)
}

/// How many parameters a body reads: one more than the highest it names.
fn body_parameters(body: &CheckedSourceBody) -> usize {
    body.expressions
        .iter()
        .filter_map(|expression| match expression.kind {
            CheckedSourceBodyKind::Parameter { index } => Some(index as usize + 1),
            _ => None,
        })
        .max()
        .unwrap_or(0)
}

fn body_result(body: &CheckedSourceBody) -> SourceType {
    body.expressions[body.root as usize].ty
}

fn to_value(value: &Evaluated) -> crate::run::Value<u32> {
    use crate::run::Value;
    match value {
        Evaluated::Integer(value) => Value::Integer(*value),
        Evaluated::Record { schema, fields } => Value::Record {
            tag: *schema,
            fields: fields.iter().map(to_value).collect(),
        },
        Evaluated::Array(elements) => {
            Value::Array(std::sync::Arc::new(elements.iter().map(to_value).collect()))
        }
    }
}

/// What a run gave back, as a fold holds it: a unit has no recorded form.
fn from_value(value: crate::run::Value<u32>) -> Option<Evaluated> {
    use crate::run::Value;
    Some(match value {
        Value::Unit => return None,
        Value::Integer(value) => Evaluated::Integer(value),
        Value::Record { tag, fields } => Evaluated::Record {
            schema: tag,
            fields: fields.into_iter().map(from_value).collect::<Option<_>>()?,
        },
        Value::Array(elements) => Evaluated::Array(
            std::sync::Arc::unwrap_or_clone(elements)
                .into_iter()
                .map(from_value)
                .collect::<Option<_>>()?,
        ),
    })
}

fn within(ty: SourceType, value: &Evaluated) -> bool {
    match (ty, value) {
        (SourceType::Integer { lower, upper }, Evaluated::Integer(value)) => {
            lower <= *value && *value <= upper
        }
        (SourceType::Aggregate { .. } | SourceType::Sum { .. }, Evaluated::Record { .. }) => true,
        // A function made while compiling is the bytes of its object file.
        (SourceType::Array { .. } | SourceType::Function { .. }, Evaluated::Array(_)) => true,
        _ => false,
    }
}
