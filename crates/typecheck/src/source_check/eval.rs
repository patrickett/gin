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
    CheckedArithmetic, CheckedSourceBody, CheckedSourceBodyKind, CheckedSourceCallee,
    CheckedSourceLoopCarry, InfixOperator,
};
use i256::I256;
use std::collections::HashMap;
use std::ops::Range;

/// A value the evaluator can hold: an exact integer, or a record of values in schema
/// field order. Records are what Gin machine models are made of, so they are evaluated
/// like any other data. A record names its schema, which is what tells the members of a
/// sum apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Evaluated {
    Integer(I256),
    /// Compile-time text.
    Text(String),
    Record {
        schema: u32,
        fields: Vec<Evaluated>,
    },
    /// An array's elements, in order.
    Array(Vec<Evaluated>),
}

/// Bodies the evaluator may enter when a body calls another function.
pub trait BodyResolver {
    /// `None` when the callee has no recorded body here (for example a function of a
    /// dependency, whose capsule is body-free). Evaluation then stops, never guesses.
    fn body(&self, callee: CheckedSourceCallee) -> Option<&CheckedSourceBody>;

    /// What resolves the calls inside the body of `callee`, when that body belongs to another
    /// module whose calls are numbered its own way; `None` keeps this resolver.
    fn inner(&self, _callee: CheckedSourceCallee) -> Option<Box<dyn BodyResolver + '_>> {
        None
    }
}

/// Calls the checker's fold follows: nested this deep, evaluation is iterative within one body.
/// A parameter of [`evaluate_value_with`], not a property of the evaluator.
pub const FOLD_DEPTH: usize = 32;

/// `left <operator> right`, or `None` when the exact result does not fit the checker's
/// integer width. Never wraps.
pub fn apply(operator: CheckedArithmetic, left: I256, right: I256) -> Option<I256> {
    match operator {
        CheckedArithmetic::Add => left.checked_add(right),
        CheckedArithmetic::Subtract => left.checked_sub(right),
        CheckedArithmetic::Multiply => left.checked_mul(right),
        other => match exact_binary(other.binary(), left, right) {
            Exact::Value(value) => Some(value),
            _ => None,
        },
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
        Evaluated::Record { .. } | Evaluated::Text(_) | Evaluated::Array(_) => None,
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
/// `FOLD_FUEL` and [`FOLD_DEPTH`].
pub fn evaluate_value_with(
    body: &CheckedSourceBody,
    arguments: &[Evaluated],
    resolver: &dyn BodyResolver,
    fuel: &mut u64,
    depth_max: usize,
) -> Option<Evaluated> {
    run_body(
        body,
        (arguments.to_vec(), &[]),
        resolver,
        fuel,
        (0, depth_max),
    )?
    .0
}

/// The result of a body, and the value each `mut` parameter holds when it returns.
type Outcome = (Option<Evaluated>, Vec<Option<Evaluated>>);

/// `numbers` is the number each of the body's type parameters is given, by index: `None` for a
/// type, or a number not known here.
fn run_body(
    body: &CheckedSourceBody,
    (arguments, numbers): (Vec<Evaluated>, &[Option<I256>]),
    resolver: &dyn BodyResolver,
    fuel: &mut u64,
    (depth, depth_max): (usize, usize),
) -> Option<Outcome> {
    if depth > depth_max || (body.effects && effects_in_arms(body)) {
        return None;
    }
    // The arena is postorder, so one forward pass sees every operand before its user. The
    // nodes of a loop's body come before the loop and are run by it, once per pass.
    let mut run = Run {
        body,
        arguments: arguments.into_iter().map(Some).collect(),
        numbers,
        resolver,
        depth,
        depth_max,
        values: vec![None; body.expressions.len()],
        left: vec![None; body.expressions.len()],
        // Every node of a choice is computed, so only loop bodies nest.
        nesting: super::regions::nesting_by(body, &|_| None),
        last: last_reads(body),
    };
    for id in 0..body.expressions.len() {
        if run.nesting[id] == 0 {
            run.step(id, fuel)?;
        }
    }
    // The run is over: what is handed back is moved out of it, unless handed back twice.
    let mut handed = |node: u32, again: bool| moved(run.values.get_mut(node as usize)?, !again);
    let value = returned(body).and_then(|node| handed(node, body.outputs.contains(&node)));
    let outputs = (0..body.outputs.len())
        .map(|k| {
            handed(
                body.outputs[k],
                body.outputs[k + 1..].contains(&body.outputs[k]),
            )
        })
        .collect();
    Some((value, outputs))
}

/// One evaluation of a body: the value of every node so far, and what each loop and call left.
struct Run<'a> {
    body: &'a CheckedSourceBody,
    /// The arguments the body is run with, each until it is moved into the run.
    arguments: Vec<Option<Evaluated>>,
    numbers: &'a [Option<I256>],
    resolver: &'a dyn BodyResolver,
    depth: usize,
    depth_max: usize,
    values: Vec<Option<Evaluated>>,
    /// By `Loop` node, the carried values after its last pass; by `Call` node, what each `mut`
    /// parameter of the callee held when it returned.
    left: Vec<Option<Vec<Option<Evaluated>>>>,
    nesting: Vec<u32>,
    last: LastReads,
}

impl Run<'_> {
    /// Evaluate node `id`. An unavailable operand leaves this node unknown, not the whole
    /// body: an enclosing choice may select another arm. Execution limits still stop the run.
    fn step(&mut self, id: usize, fuel: &mut u64) -> Option<()> {
        *fuel = fuel.checked_sub(1)?;
        let body = self.body;
        let expression = &body.expressions[id];
        let reader = id as u32;
        match &expression.kind {
            CheckedSourceBodyKind::Store {
                pointer,
                index,
                value,
            } => return self.store(id, *pointer, *index, *value),
            // What a `while` or a bound call does to memory is not worked out here.
            CheckedSourceBodyKind::While { .. } | CheckedSourceBodyKind::BoundCall { .. }
                if body.effects =>
            {
                return None;
            }
            CheckedSourceBodyKind::Loop {
                start,
                end,
                counter,
                body_start,
                carried,
            } => return self.run_loop(id, (*start, *end, *counter, *body_start), carried, fuel),
            CheckedSourceBodyKind::Call {
                callee,
                arguments,
                type_arguments,
            } => return self.call(id, *callee, arguments, type_arguments, fuel),
            // Set by the loop that runs this pass.
            CheckedSourceBodyKind::LoopCounter | CheckedSourceBodyKind::LoopCarried => {}
            CheckedSourceBodyKind::Parameter { index } => {
                let last = self.last.arguments.get(*index as usize) == Some(&reader);
                let argument = self.arguments.get_mut(*index as usize);
                self.values[id] = argument
                    .and_then(|argument| moved(argument, last))
                    .filter(|value| within(expression.ty, value));
            }
            CheckedSourceBodyKind::LoopResult {
                looped: from,
                index,
            }
            | CheckedSourceBodyKind::CallOut { call: from, index } => {
                let last = self.last.left.get(&(*from, *index)) == Some(&reader);
                let left = self.left.get_mut(*from as usize).and_then(Option::as_mut);
                self.values[id] = left
                    .and_then(|left| left.get_mut(*index as usize))
                    .and_then(|value| moved(value, last));
            }
            _ => self.values[id] = self.value(id),
        }
        Some(())
    }

    /// The value of `node` as `reader` reads it: moved out of the run when no read comes after,
    /// else a copy.
    fn read(&mut self, node: u32, reader: usize) -> Option<Evaluated> {
        let last = self.last.nodes.get(node as usize) == Some(&(reader as u32));
        moved(self.values.get_mut(node as usize)?, last)
    }

    /// A call: the callee's body run with the arguments, when they are known and it has one.
    fn call(
        &mut self,
        id: usize,
        callee: CheckedSourceCallee,
        ids: &[u32],
        type_arguments: &[SourceType],
        fuel: &mut u64,
    ) -> Option<()> {
        let resolver = self.resolver;
        // A node passed twice is read again by the later argument.
        let known: Option<Vec<Evaluated>> = (0..ids.len())
            .map(|k| match ids[k + 1..].contains(&ids[k]) {
                true => known(&self.values, ids[k]).cloned(),
                false => self.read(ids[k], id),
            })
            .collect();
        let numbers: Vec<Option<I256>> = type_arguments
            .iter()
            .map(|ty| match *ty {
                SourceType::Integer { lower, upper } if lower == upper => Some(lower),
                SourceType::Generic { index } => {
                    self.numbers.get(index as usize).copied().flatten()
                }
                _ => None,
            })
            .collect();
        let inner = resolver.inner(callee);
        let within = inner.as_deref().unwrap_or(resolver);
        let outcome = match (known, resolver.body(callee)) {
            (Some(known), Some(target)) => run_body(
                target,
                (known, &numbers),
                within,
                fuel,
                (self.depth + 1, self.depth_max),
            ),
            _ => None,
        };
        // A body that writes memory stops at a call it cannot follow: what that call wrote
        // is not known.
        let (value, outs) = match outcome {
            Some((value, outs)) => (value, Some(outs)),
            None if self.body.effects => return None,
            None => (None, None),
        };
        self.values[id] = value;
        self.left[id] = outs;
        Some(())
    }

    /// `value` written as the element at `index` of the array `pointer` holds. Only an array this
    /// run holds whole can be written; a write anywhere else stops the run.
    fn store(&mut self, id: usize, pointer: u32, index: u32, value: u32) -> Option<()> {
        let holds = matches!(
            self.body.expressions.get(pointer as usize)?.kind,
            CheckedSourceBodyKind::RepeatArray { .. }
                | CheckedSourceBodyKind::ArrayLiteral { .. }
                | CheckedSourceBodyKind::Parameter { .. }
                | CheckedSourceBodyKind::Call { .. }
                | CheckedSourceBodyKind::CallOut { .. }
                | CheckedSourceBodyKind::LoopCarried
                | CheckedSourceBodyKind::LoopResult { .. }
        );
        if !holds {
            return None;
        }
        let Evaluated::Integer(at) = known(&self.values, index)? else {
            return None;
        };
        let at = usize::try_from(at.as_i128()).ok()?;
        let element = self.read(value, id)?;
        let Some(Evaluated::Array(elements)) = self.values.get_mut(pointer as usize)? else {
            return None;
        };
        *elements.get_mut(at)? = element;
        Some(())
    }

    /// Compute one node without propagating an unknown operand out of the enclosing body.
    fn value(&self, id: usize) -> Option<Evaluated> {
        let expression = &self.body.expressions[id];
        let values = &self.values;
        match &expression.kind {
            CheckedSourceBodyKind::Integer(value) => Some(Evaluated::Integer(*value)),
            CheckedSourceBodyKind::Text(text) => Some(Evaluated::Text(text.clone())),
            CheckedSourceBodyKind::Binary {
                operator,
                left,
                right,
            } => match (known(values, *left)?, known(values, *right)?) {
                (Evaluated::Integer(left), Evaluated::Integer(right)) => {
                    apply(*operator, *left, *right)
                        .map(Evaluated::Integer)
                        .filter(|value| within(expression.ty, value))
                }
                _ => None,
            },
            CheckedSourceBodyKind::Wrap { operand } => {
                match (known(values, *operand)?, expression.ty) {
                    (Evaluated::Integer(value), SourceType::Integer { lower, upper }) => {
                        wrap_into(*value, lower, upper).map(Evaluated::Integer)
                    }
                    _ => None,
                }
            }
            CheckedSourceBodyKind::Construct { schema, fields } => fields
                .iter()
                .map(|id| known(values, *id).cloned())
                .collect::<Option<Vec<_>>>()
                .map(|fields| Evaluated::Record {
                    schema: *schema,
                    fields,
                }),
            CheckedSourceBodyKind::Undefined => None,
            CheckedSourceBodyKind::Bundle { parts } => parts
                .iter()
                .map(|id| known(values, *id).cloned())
                .collect::<Option<Vec<_>>>()
                .map(|fields| Evaluated::Record {
                    schema: u32::MAX,
                    fields,
                }),
            CheckedSourceBodyKind::Part { bundle, index } => match known(values, *bundle)? {
                Evaluated::Record { fields, .. } => fields.get(*index as usize).cloned(),
                Evaluated::Integer(_) | Evaluated::Text(_) | Evaluated::Array(_) => None,
            },
            CheckedSourceBodyKind::Field { record, index } => match known(values, *record)? {
                Evaluated::Record { fields, .. } => fields.get(*index as usize).cloned(),
                Evaluated::Integer(_) | Evaluated::Text(_) | Evaluated::Array(_) => None,
            },
            CheckedSourceBodyKind::VariantField { subject, index, .. } => {
                match known(values, *subject)? {
                    // An arm the subject does not take reads whatever sits at that position; the
                    // value is meaningless and never selected, as for `Field`.
                    Evaluated::Record { fields, .. } => fields.get(*index as usize).cloned(),
                    Evaluated::Integer(_) | Evaluated::Text(_) | Evaluated::Array(_) => None,
                }
            }
            // Every arm was evaluated above; the subject's member picks one. An arm the
            // subject does not take may hold a meaningless value, and is never read.
            CheckedSourceBodyKind::Match { subject, arms, .. } => match known(values, *subject)? {
                // Twin cases (two instances of one layout) are not told apart by a layout alone.
                Evaluated::Record { schema, .. } => match arms
                    .iter()
                    .filter(|arm| arm.schema == *schema)
                    .collect::<Vec<_>>()[..]
                {
                    [arm] => known(values, arm.body).cloned(),
                    _ => None,
                },
                Evaluated::Integer(_) | Evaluated::Text(_) | Evaluated::Array(_) => None,
            },
            CheckedSourceBodyKind::Select {
                comparison,
                left,
                right,
                then_branch,
                else_branch,
                ..
            } => match (known(values, *left)?, known(values, *right)?) {
                (Evaluated::Integer(left), Evaluated::Integer(right)) => {
                    let holds = compare(*comparison, *left, *right)?;
                    let chosen = if holds { then_branch } else { else_branch };
                    known(values, *chosen).cloned()
                }
                _ => None,
            },
            // Which function a bound reaches depends on the type given for it: not known here.
            CheckedSourceBodyKind::BoundCall { .. } => None,
            // A size that depends on a type parameter is not known here.
            CheckedSourceBodyKind::Layout { .. } => None,
            CheckedSourceBodyKind::NumberParameter { generic } => self
                .numbers
                .get(*generic as usize)
                .copied()
                .flatten()
                .map(Evaluated::Integer),
            CheckedSourceBodyKind::ArrayLiteral { elements } => Some(Evaluated::Array(
                elements
                    .iter()
                    .map(|element| known(values, *element).cloned())
                    .collect::<Option<_>>()?,
            )),
            CheckedSourceBodyKind::RepeatArray { element, count } => {
                let element = known(values, *element)?;
                Some(Evaluated::Array(vec![element.clone(); *count as usize]))
            }
            // A text read as bytes: its length, then its bytes, as the view's two fields. Each
            // byte is a value of a domain over 0 to 255, a record of its number; a record of a
            // known type is that type wherever it is recorded, so it names no schema here.
            CheckedSourceBodyKind::TextBytes { text } => Some(Evaluated::Record {
                schema: u32::MAX,
                fields: vec![
                    Evaluated::Integer(I256::from(text.len() as u64)),
                    Evaluated::Array(
                        text.bytes()
                            .map(|byte| Evaluated::Record {
                                schema: u32::MAX,
                                fields: vec![Evaluated::Integer(I256::from(byte))],
                            })
                            .collect(),
                    ),
                ],
            }),
            // A part of an array is an address into it, not a value of its own.
            CheckedSourceBodyKind::SubArray { .. } => None,
            CheckedSourceBodyKind::Load { pointer, index }
            | CheckedSourceBodyKind::ElementBorrow { pointer, index } => {
                match (known(values, *pointer)?, known(values, *index)?) {
                    (Evaluated::Array(elements), Evaluated::Integer(at)) => elements
                        .get(usize::try_from(at.as_i128()).ok()?)
                        .cloned()
                        .filter(|value| within(expression.ty, value)),
                    _ => None,
                }
            }
            CheckedSourceBodyKind::Widen { operand } => known(values, *operand).cloned(),
            // A `while` is not folded: how many passes it runs is not worked out here, so
            // what it leaves is unknown and anything that reads it is computed at run time.
            CheckedSourceBodyKind::While { .. } => None,
            CheckedSourceBodyKind::Call { .. }
            | CheckedSourceBodyKind::Loop { .. }
            | CheckedSourceBodyKind::Store { .. }
            | CheckedSourceBodyKind::Parameter { .. }
            | CheckedSourceBodyKind::CallOut { .. }
            | CheckedSourceBodyKind::LoopResult { .. }
            | CheckedSourceBodyKind::LoopCounter
            | CheckedSourceBodyKind::LoopCarried => unreachable!("stepped on its own"),
            CheckedSourceBodyKind::Unit
            | CheckedSourceBodyKind::Hole
            | CheckedSourceBodyKind::Return { .. }
            | CheckedSourceBodyKind::Block { .. } => None,
        }
    }

    /// Run the passes of a loop: its body nodes, in order, once per number from `start` to
    /// `end`, each pass seeing the values the one before carried.
    fn run_loop(
        &mut self,
        id: usize,
        (start, end, counter, body_start): (u32, u32, u32, u32),
        carried: &[CheckedSourceLoopCarry],
        fuel: &mut u64,
    ) -> Option<()> {
        let (Evaluated::Integer(first), Evaluated::Integer(last)) = (
            known(&self.values, start)?.clone(),
            known(&self.values, end)?.clone(),
        ) else {
            return None;
        };
        // The loop reads each `initial` once, and each `next` after every pass.
        let mut carry = (0..carried.len())
            .map(|k| {
                let initial = carried[k].initial;
                let again = carried[k + 1..]
                    .iter()
                    .any(|later| later.initial == initial)
                    || carried.iter().any(|slot| slot.next == initial);
                match again {
                    true => known(&self.values, initial).cloned(),
                    false => self.read(initial, id),
                }
            })
            .collect::<Vec<_>>();
        let inside = self.nesting[id] + 1;
        let mut number = first;
        while number <= last {
            *fuel = fuel.checked_sub(1)?;
            self.values[counter as usize] = Some(Evaluated::Integer(number));
            for (slot, value) in carried.iter().zip(&mut carry) {
                self.values[slot.placeholder as usize] = value.take();
            }
            for node in body_start as usize..id {
                if self.nesting[node] == inside {
                    self.step(node, fuel)?;
                }
            }
            // A value the pass made is made again by the next; one made before the loop is not.
            for k in 0..carried.len() {
                let next = carried[k].next;
                let made = (body_start..id as u32).contains(&next)
                    && !carried[k + 1..].iter().any(|later| later.next == next);
                let held = self.values.get_mut(next as usize);
                carry[k] = held.and_then(|held| moved(held, made));
            }
            number = number.checked_add(I256::ONE)?;
        }
        self.left[id] = Some(carry);
        Some(())
    }
}

fn known(values: &[Option<Evaluated>], id: u32) -> Option<&Evaluated> {
    values.get(id as usize)?.as_ref()
}

/// What `slot` holds: moved out of it when `last`, else a copy.
fn moved(slot: &mut Option<Evaluated>, last: bool) -> Option<Evaluated> {
    match last {
        true => slot.take(),
        false => slot.clone(),
    }
}

/// Where a run reads each value for the last time: that read moves the value out of the run,
/// where an earlier one copies it. A value read in a loop it was made outside of is read on every
/// pass, so the loop itself reads it last; a value read after the run (an output, or the value
/// returned) is never moved before it ends.
struct LastReads {
    /// By node, the node that reads its value last.
    nodes: Vec<u32>,
    /// By parameter, the `Parameter` node that reads its argument last.
    arguments: Vec<u32>,
    /// By the loop or call that left it and its index, the `LoopResult` or `CallOut` node that
    /// reads a value last.
    left: HashMap<(u32, u32), u32>,
}

fn last_reads(body: &CheckedSourceBody) -> LastReads {
    use CheckedSourceBodyKind as K;
    let loops: Vec<Range<u32>> = (0..)
        .zip(&body.expressions)
        .filter_map(|(id, expression)| match expression.kind {
            K::Loop { body_start, .. } | K::While { body_start, .. } => Some(body_start..id),
            _ => None,
        })
        .collect();
    // When `reader` reads a value made at `node`: the end of the last of the loops that hold the
    // reader but not the node, if any.
    let at = |reader: u32, node: u32| {
        loops
            .iter()
            .filter(|inside| inside.contains(&reader) && !inside.contains(&node))
            .map(|inside| inside.end)
            .fold(reader, u32::max)
    };
    let mut last = LastReads {
        nodes: vec![0; body.expressions.len()],
        arguments: Vec::new(),
        left: HashMap::new(),
    };
    let mut read = Vec::new();
    for (reader, expression) in (0..).zip(&body.expressions) {
        read.clear();
        reads(&expression.kind, &mut read);
        for &node in &read {
            if let Some(slot) = last.nodes.get_mut(node as usize) {
                *slot = (*slot).max(at(reader, node));
            }
        }
        match expression.kind {
            // The arguments are there before any loop.
            K::Parameter { index } => {
                let index = index as usize;
                if last.arguments.len() <= index {
                    last.arguments.resize(index + 1, 0);
                }
                last.arguments[index] = last.arguments[index].max(at(reader, u32::MAX));
            }
            K::LoopResult {
                looped: from,
                index,
            }
            | K::CallOut { call: from, index } => {
                let slot = last.left.entry((from, index)).or_default();
                *slot = (*slot).max(at(reader, from));
            }
            _ => {}
        }
    }
    let returns = body
        .expressions
        .iter()
        .filter_map(|expression| match expression.kind {
            K::Return { value } => Some(value),
            _ => None,
        });
    for node in returns
        .chain([body.root])
        .chain(body.outputs.iter().copied())
    {
        if let Some(slot) = last.nodes.get_mut(node as usize) {
            *slot = u32::MAX;
        }
    }
    last
}

/// The nodes whose values a run reads to compute a node of `kind`: for a loop, what it reads
/// before its first pass and after each.
fn reads(kind: &CheckedSourceBodyKind, into: &mut Vec<u32>) {
    use CheckedSourceBodyKind as K;
    match kind {
        K::Binary { left, right, .. } => into.extend([*left, *right]),
        K::Load { pointer, index } | K::ElementBorrow { pointer, index } => {
            into.extend([*pointer, *index])
        }
        K::SubArray { base, start } => into.extend([*base, *start]),
        K::Wrap { operand } | K::Widen { operand } => into.push(*operand),
        K::Field { record, .. } => into.push(*record),
        K::VariantField { subject, .. } => into.push(*subject),
        K::Part { bundle, .. } => into.push(*bundle),
        K::RepeatArray { element, .. } => into.push(*element),
        K::Construct { fields, .. } => into.extend(fields),
        K::Call { arguments, .. } | K::BoundCall { arguments, .. } => into.extend(arguments),
        K::ArrayLiteral { elements } => into.extend(elements),
        K::Bundle { parts } => into.extend(parts),
        K::Match { subject, arms, .. } => {
            into.push(*subject);
            into.extend(arms.iter().map(|arm| arm.body));
        }
        K::Select {
            left,
            right,
            then_branch,
            else_branch,
            ..
        } => into.extend([*left, *right, *then_branch, *else_branch]),
        K::Store {
            pointer,
            index,
            value,
        } => into.extend([*pointer, *index, *value]),
        K::Loop {
            start,
            end,
            carried,
            ..
        } => {
            into.extend([*start, *end]);
            into.extend(carried.iter().flat_map(|carry| [carry.initial, carry.next]));
        }
        K::While {
            left,
            right,
            carried,
            ..
        } => {
            into.extend([*left, *right]);
            into.extend(carried.iter().flat_map(|carry| [carry.initial, carry.next]));
        }
        K::Return { .. }
        | K::Parameter { .. }
        | K::Integer(_)
        | K::Text(_)
        | K::Unit
        | K::Hole
        | K::Undefined
        | K::TextBytes { .. }
        | K::Layout { .. }
        | K::NumberParameter { .. }
        | K::LoopCounter
        | K::LoopCarried
        | K::LoopResult { .. }
        | K::CallOut { .. }
        | K::Block { .. } => {}
    }
}

/// Whether a write of memory, or a call that may make one, sits in an arm of a choice, or may: every
/// node of a choice is evaluated, so the run would make the writes of the arm not taken too.
fn effects_in_arms(body: &CheckedSourceBody) -> bool {
    let writes = |node: usize| {
        matches!(
            body.expressions[node].kind,
            CheckedSourceBodyKind::Store { .. }
                | CheckedSourceBodyKind::Call { .. }
                | CheckedSourceBodyKind::BoundCall { .. }
        )
    };
    body.expressions
        .iter()
        .enumerate()
        .any(|(id, expression)| match &expression.kind {
            CheckedSourceBodyKind::Select { region, .. } => region
                .as_ref()
                .is_none_or(|region| (region.then_start as usize..id).any(writes)),
            CheckedSourceBodyKind::Match { region, .. } => region
                .as_ref()
                .is_none_or(|region| (region.member_start as usize..id).any(writes)),
            _ => false,
        })
}

/// The node whose value a body returns: the block's `result` when that is a `return`. The first
/// `return` among the statements is the same node for every recorded body (a guard that returns is
/// folded into a selection, so a block has one); that is asserted in debug builds and tested over
/// the corpus.
fn returned(body: &CheckedSourceBody) -> Option<u32> {
    let root = body.expressions.get(body.root as usize)?;
    let CheckedSourceBodyKind::Block { statements, result } = &root.kind else {
        // A body written as one expression returns that expression's value.
        return Some(body.root);
    };
    let first = statements.iter().find_map(|statement| {
        match body.expressions.get(*statement as usize)?.kind {
            CheckedSourceBodyKind::Return { value } => Some(value),
            _ => None,
        }
    });
    if let Some(CheckedSourceBodyKind::Return { value }) =
        body.expressions.get(*result as usize).map(|e| &e.kind)
    {
        debug_assert!(
            first.is_none_or(|first| first == *value),
            "the block's result is not its first return"
        );
        return Some(*value);
    }
    // A block whose result is not a return: the first one among the statements, as before.
    first
}

fn within(ty: SourceType, value: &Evaluated) -> bool {
    match (ty, value) {
        (SourceType::Integer { lower, upper }, Evaluated::Integer(value)) => {
            lower <= *value && *value <= upper
        }
        (SourceType::Aggregate { .. } | SourceType::Sum { .. }, Evaluated::Record { .. }) => true,
        (SourceType::Text, Evaluated::Text(_)) => true,
        (SourceType::Array { .. }, Evaluated::Array(_)) => true,
        _ => false,
    }
}
