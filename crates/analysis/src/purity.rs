//! What a function touches and whether it always returns, from its checked body, and so whether
//! a call to it may be merged, dropped, moved or run before it is known to be needed.

use crate::Facts;
use crate::mono;

use num_traits::ToPrimitive;
use typecheck::{
    CheckedArithmetic, CheckedSourceBody, CheckedSourceBodyKind, CheckedSourceCallee, SourceType,
};

/// The most nodes a function of another module may have for its definition to be copied into a
/// module that calls it, for LLVM to inline; see [`Facts::copyable`].
pub const INLINE_NODES_MAX: usize = 48;

/// The most calls deep a copied function may reach into functions copied with it; see
/// [`Facts::copyable`].
pub const COPY_DEPTH_MAX: usize = 4;

/// What LLVM may assume of a function from what the checker knows of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Purity {
    /// It reads and writes no memory but its own stack.
    pub memory_free: bool,
    /// It always returns: no loop, no recursion, and it calls only functions that return.
    pub returns: bool,
}

impl Purity {
    pub const NONE: Self = Self {
        memory_free: false,
        returns: false,
    };
}

impl Facts<'_> {
    /// What `callee` touches and whether it returns, from its checked body: no effects (which
    /// count the calls it makes), nothing passed or given back through memory, and so on through
    /// every function it calls. A function of another module is judged in its own module.
    pub fn purity(&self, callee: CheckedSourceCallee) -> Purity {
        self.purity_within(callee, &mut Vec::new())
    }

    pub fn purity_within(&self, callee: CheckedSourceCallee, visiting: &mut Vec<u32>) -> Purity {
        let function = match callee {
            CheckedSourceCallee::Local { function } => function,
            CheckedSourceCallee::Dependency {
                dependency,
                function,
            } => {
                return self.dependency(dependency).map_or(Purity::NONE, |there| {
                    there.purity_within(CheckedSourceCallee::Local { function }, &mut Vec::new())
                });
            }
        };
        let (Some(signature), Some(Some(body))) = (
            self.file.functions.get(function as usize),
            self.file.bodies.get(function as usize),
        ) else {
            return Purity::NONE;
        };
        if body.effects || !signature.mutated.is_empty() || !signature.addressed.is_empty() {
            return Purity::NONE;
        }
        // A call back into a function being judged: memory is decided by the others, and a
        // recursion is not known to return.
        if visiting.contains(&function) {
            return Purity {
                memory_free: true,
                returns: false,
            };
        }
        let in_registers = |ty: &SourceType| {
            *ty == SourceType::Unit
                || (self.register_width(ty).is_some()
                    && self.slotted_record(ty).is_none()
                    && self.array_slots(ty).is_some_and(|slots| slots.is_empty()))
        };
        if !signature
            .parameters
            .iter()
            .chain(std::iter::once(&signature.result))
            .all(in_registers)
        {
            return Purity::NONE;
        }
        visiting.push(function);
        let mut purity = Purity {
            memory_free: true,
            returns: true,
        };
        for expr in &body.expressions {
            match &expr.kind {
                CheckedSourceBodyKind::Loop { .. } | CheckedSourceBodyKind::While { .. } => {
                    purity.returns = false;
                }
                CheckedSourceBodyKind::Call { callee, .. } => {
                    let called = self.purity_within(*callee, visiting);
                    purity.memory_free &= called.memory_free;
                    purity.returns &= called.returns;
                }
                CheckedSourceBodyKind::Load { .. }
                | CheckedSourceBodyKind::ElementBorrow { .. }
                | CheckedSourceBodyKind::ArraysEqual { .. }
                | CheckedSourceBodyKind::Store { .. }
                // Which function it reaches is known only where it was passed.
                | CheckedSourceBodyKind::IndirectCall { .. } => purity = Purity::NONE,
                _ => {}
            }
        }
        visiting.pop();
        purity
    }

    /// Whether any node in `range` has an effect, directly or through a call that does.
    pub fn range_effectful(&self, body: &CheckedSourceBody, range: std::ops::Range<usize>) -> bool {
        range
            .into_iter()
            .any(|id| self.guarded(&body.expressions[id].kind))
    }

    /// Whether running this node where its operands are not the ones it was checked for could be
    /// wrong: a memory access, a call that may reach one or divide, a division, a wide shift.
    pub fn guarded(&self, kind: &CheckedSourceBodyKind) -> bool {
        match kind {
            CheckedSourceBodyKind::Load { .. }
            | CheckedSourceBodyKind::ElementBorrow { .. }
            | CheckedSourceBodyKind::ArraysEqual { .. }
            | CheckedSourceBodyKind::Store { .. }
            | CheckedSourceBodyKind::IndirectCall { .. } => true,
            CheckedSourceBodyKind::Call { callee, .. } => self.callee_has_effects(*callee),
            CheckedSourceBodyKind::Binary { operator, .. } => !operator.speculation_safe(),
            _ => false,
        }
    }

    /// Whether evaluating the arms reaches an unsafe operation not already evaluated before
    /// the condition or subject. Reusing its value does not repeat its effects.
    pub fn reaches_effect(
        &self,
        body: &CheckedSourceBody,
        roots: impl IntoIterator<Item = u32>,
        available_through: u32,
    ) -> bool {
        let mut pending: Vec<u32> = roots.into_iter().collect();
        let mut seen = vec![false; body.expressions.len()];
        while let Some(id) = pending.pop() {
            if id <= available_through {
                continue;
            }
            let Some(expr) = body.expressions.get(id as usize) else {
                continue;
            };
            if std::mem::replace(&mut seen[id as usize], true) {
                continue;
            }
            match &expr.kind {
                CheckedSourceBodyKind::Layout { .. }
                | CheckedSourceBodyKind::NumberParameter { .. } => {}
                CheckedSourceBodyKind::SubArray { base, start } => pending.extend([*base, *start]),
                CheckedSourceBodyKind::RepeatArray { element, .. }
                | CheckedSourceBodyKind::RepeatSized { element, .. } => pending.push(*element),
                CheckedSourceBodyKind::ArrayLiteral { elements }
                | CheckedSourceBodyKind::StaticArray { elements } => pending.extend(elements),
                CheckedSourceBodyKind::Load { .. }
                | CheckedSourceBodyKind::ElementBorrow { .. }
                | CheckedSourceBodyKind::ArraysEqual { .. }
                | CheckedSourceBodyKind::Store { .. }
                | CheckedSourceBodyKind::IndirectCall { .. } => return true,
                CheckedSourceBodyKind::FunctionReference { .. } => {}
                CheckedSourceBodyKind::Call {
                    callee, arguments, ..
                } => {
                    if self.callee_has_effects(*callee) {
                        return true;
                    }
                    pending.extend(arguments);
                }
                CheckedSourceBodyKind::Return { value } => pending.push(*value),
                CheckedSourceBodyKind::Binary {
                    operator,
                    left,
                    right,
                } => {
                    // A division by a number that is at least 1 cannot trap (not zero, not -1),
                    // a shift by an amount in 0..=63 cannot be undefined: either may be speculated.
                    let divisor = match body.expressions[*right as usize].ty {
                        SourceType::Integer { lower, upper } => (lower.to_i128(), upper.to_i128()),
                        _ => (None, None),
                    };
                    let harmless = match operator {
                        CheckedArithmetic::Divide | CheckedArithmetic::Remainder => {
                            divisor.0.is_some_and(|lower| lower >= 1)
                        }
                        CheckedArithmetic::ShiftLeft | CheckedArithmetic::ShiftRight => {
                            divisor.0.is_some_and(|lower| lower >= 0)
                                && divisor.1.is_some_and(|upper| upper <= 63)
                        }
                        _ => operator.speculation_safe(),
                    };
                    if !harmless {
                        return true;
                    }
                    pending.extend([*left, *right])
                }
                CheckedSourceBodyKind::Wrap { operand } => pending.push(*operand),
                CheckedSourceBodyKind::Construct { fields, .. } => pending.extend(fields),
                CheckedSourceBodyKind::Field { record, .. } => pending.push(*record),
                CheckedSourceBodyKind::Bundle { parts } => pending.extend(parts),
                CheckedSourceBodyKind::Undefined => {}
                CheckedSourceBodyKind::Part { bundle, .. } => pending.push(*bundle),
                CheckedSourceBodyKind::VariantField { subject, .. } => pending.push(*subject),
                CheckedSourceBodyKind::Match { subject, arms, .. } => {
                    pending.push(*subject);
                    pending.extend(arms.iter().map(|arm| arm.body));
                }
                CheckedSourceBodyKind::Select {
                    left,
                    right,
                    then_branch,
                    else_branch,
                    ..
                } => pending.extend([*left, *right, *then_branch, *else_branch]),
                CheckedSourceBodyKind::Block { statements, result } => {
                    pending.extend(statements);
                    pending.push(*result);
                }
                CheckedSourceBodyKind::Widen { operand } => pending.push(*operand),
                CheckedSourceBodyKind::CallOut { call, .. } => pending.push(*call),
                CheckedSourceBodyKind::LoopResult { looped, .. } => pending.push(*looped),
                // A loop runs its whole body, which is every node up to it.
                CheckedSourceBodyKind::Loop {
                    start,
                    end,
                    body_start,
                    carried,
                    ..
                } => {
                    pending.extend([*start, *end]);
                    pending.extend(carried.iter().flat_map(|carry| [carry.initial, carry.next]));
                    pending.extend(*body_start..id);
                }
                CheckedSourceBodyKind::While {
                    left,
                    right,
                    body_start,
                    carried,
                    ..
                } => {
                    pending.extend([*left, *right]);
                    pending.extend(carried.iter().flat_map(|carry| [carry.initial, carry.next]));
                    pending.extend(*body_start..id);
                }
                CheckedSourceBodyKind::BoundCall { .. } => return true,
                CheckedSourceBodyKind::LoopCounter
                | CheckedSourceBodyKind::LoopCarried
                | CheckedSourceBodyKind::Parameter { .. }
                | CheckedSourceBodyKind::Integer(_)
                | CheckedSourceBodyKind::Unit => {}
            }
        }
        false
    }

    /// Whether a function's recorded body reaches an instruction. A function with no
    /// recorded body is assumed to, since nothing says otherwise.
    pub fn callee_has_effects(&self, callee: CheckedSourceCallee) -> bool {
        let bodies = match callee {
            CheckedSourceCallee::Local { function } => self.file.bodies.get(function as usize),
            CheckedSourceCallee::Dependency {
                dependency,
                function,
            } => self
                .dependencies
                .get(dependency as usize)
                .and_then(|module| module.checked().bodies.get(function as usize)),
        };
        bodies
            .and_then(Option::as_ref)
            .is_none_or(|body| body.effects || self.body_speculation_unsafe(body, 0))
    }

    /// Whether running `body` on operands it was not checked for could be undefined: it divides,
    /// takes a remainder or shifts, or calls something that does.
    pub fn body_speculation_unsafe(&self, body: &CheckedSourceBody, depth: usize) -> bool {
        body.expressions.iter().any(|expr| match &expr.kind {
            CheckedSourceBodyKind::Binary { operator, .. } => !operator.speculation_safe(),
            CheckedSourceBodyKind::Call { callee, .. } => {
                let found = match callee {
                    CheckedSourceCallee::Local { function } => {
                        self.file.bodies.get(*function as usize)
                    }
                    CheckedSourceCallee::Dependency {
                        dependency,
                        function,
                    } => self
                        .dependencies
                        .get(*dependency as usize)
                        .and_then(|module| module.checked().bodies.get(*function as usize)),
                };
                depth >= 8
                    || found
                        .and_then(Option::as_ref)
                        .is_none_or(|inner| self.body_speculation_unsafe(inner, depth + 1))
            }
            _ => false,
        })
    }

    /// Whether function `function` of module `dependency` may be copied into a module that
    /// calls it, for LLVM to inline: it is small, touches no memory, always returns, and calls
    /// only functions of its own module that may be copied too, which are copied with it. Rust
    /// inlines across crates only with `#[inline]` or link-time optimization; here the compiler
    /// has the checked body anyway.
    pub fn copyable(&self, dependency: u32, function: usize) -> bool {
        if self.world {
            return false;
        }
        let purity = self.purity(CheckedSourceCallee::Dependency {
            dependency,
            function: function as u32,
        });
        purity.memory_free
            && purity.returns
            && self
                .dependency(dependency)
                .is_some_and(|there| there.copyable_here(function, 0))
    }

    /// [`Self::copyable`] for a function of this file, which is already known to touch no memory
    /// and to return; `depth` functions call down to it.
    fn copyable_here(&self, function: usize, depth: usize) -> bool {
        let (Some(signature), Some(Some(body))) = (
            self.file.functions.get(function),
            self.file.bodies.get(function),
        ) else {
            return false;
        };
        signature.type_parameters.is_empty()
            && !signature.name.starts_with(mono::ABSOLUTE)
            && body.expressions.len() <= INLINE_NODES_MAX
            && body.expressions.iter().all(|expr| match expr.kind {
                CheckedSourceBodyKind::Call {
                    callee: CheckedSourceCallee::Local { function },
                    ..
                } => depth < COPY_DEPTH_MAX && self.copyable_here(function as usize, depth + 1),
                CheckedSourceBodyKind::Call { .. } => false,
                _ => true,
            })
    }
}
