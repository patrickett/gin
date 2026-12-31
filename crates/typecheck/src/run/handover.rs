//! Which arrays a run hands over instead of sharing. An array is copied when it is written while
//! someone else still holds it, so whoever reads a value last gives up its own hold on it.
use std::collections::HashMap;

use crate::source_check::{CheckedSourceBody, CheckedSourceBodyKind as Kind, SourceType};

/// By node of a body that writes.
#[derive(Default)]
pub(super) struct Handover {
    /// The node's array is read by one node only, which never runs again without this one.
    once: Vec<bool>,
    /// The node alone takes its array out of what a call, a loop or the caller left for it.
    alone: Vec<bool>,
}

/// Where a node that is not worked out from operands gets its value.
#[derive(PartialEq, Eq, Hash)]
enum Origin {
    Argument(u32),
    Left(u32, u32),
}

impl Handover {
    pub(super) fn new(body: &CheckedSourceBody) -> Self {
        if !body.effects {
            return Self::default();
        }
        let nodes = &body.expressions;
        let mut looped: Vec<Option<usize>> = vec![None; nodes.len()];
        let mut readers: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
        let mut origins: HashMap<Origin, Vec<usize>> = HashMap::new();
        for (id, node) in nodes.iter().enumerate() {
            // An inner loop comes before the loop around it, so the first to claim a node keeps it.
            if let Kind::Loop { body_start, .. } | Kind::While { body_start, .. } = node.kind {
                for inside in &mut looped[body_start as usize..id] {
                    inside.get_or_insert(id);
                }
            }
            operands(&node.kind, &mut |operand| {
                readers[operand as usize].push(id)
            });
            if let Some(origin) = origin(&node.kind) {
                origins.entry(origin).or_default().push(id);
            }
        }
        // Whoever asks for the result and the `mut` outputs is a reader too.
        for asked in body.outputs.iter().chain([&body.root]) {
            readers[*asked as usize].push(nodes.len());
        }
        let array = |id: usize| matches!(nodes[id].ty, SourceType::Array { .. });
        let once = (0..nodes.len()).map(|id| {
            array(id)
                && matches!(readers[id][..], [reader] if looped.get(reader) == Some(&looped[id]))
        });
        let alone = (0..nodes.len()).map(|id| {
            array(id)
                && origin(&nodes[id].kind).is_some_and(|origin| {
                    let made = match origin {
                        Origin::Argument(_) => None,
                        Origin::Left(from, _) => looped[from as usize],
                    };
                    looped[id] == made && origins[&origin].len() == 1
                })
        });
        Self {
            once: once.collect(),
            alone: alone.collect(),
        }
    }

    pub(super) fn once(&self, id: u32) -> bool {
        self.once.get(id as usize) == Some(&true)
    }

    pub(super) fn alone(&self, id: u32) -> bool {
        self.alone.get(id as usize) == Some(&true)
    }
}

fn origin(kind: &Kind) -> Option<Origin> {
    match *kind {
        Kind::Parameter { index } => Some(Origin::Argument(index)),
        Kind::CallOut { call, index } => Some(Origin::Left(call, index)),
        Kind::LoopResult { looped, index } => Some(Origin::Left(looped, index)),
        _ => None,
    }
}

/// Each node a run may ask for to work out a node of `kind`.
fn operands(kind: &Kind, read: &mut dyn FnMut(u32)) {
    match kind {
        Kind::Parameter { .. }
        | Kind::Integer(_)
        | Kind::Unit
        | Kind::Layout { .. }
        | Kind::NumberParameter { .. }
        | Kind::LoopCounter
        | Kind::LoopCarried
        | Kind::FunctionReference { .. }
        | Kind::Undefined => {}
        Kind::IndirectCall {
            function,
            arguments,
        } => {
            read(*function);
            arguments.iter().for_each(|id| read(*id));
        }
        Kind::Return { value: one }
        | Kind::Wrap { operand: one }
        | Kind::Widen { operand: one }
        | Kind::Field { record: one, .. }
        | Kind::VariantField { subject: one, .. }
        | Kind::CallOut { call: one, .. }
        | Kind::RepeatArray { element: one, .. }
        | Kind::RepeatSized { element: one, .. }
        | Kind::LoopResult { looped: one, .. }
        | Kind::Part { bundle: one, .. }
        // The statements of a block run for their effects, or when what they give is asked for.
        | Kind::Block { result: one, .. } => read(*one),
        Kind::Binary { left, right, .. }
        | Kind::Load {
            pointer: left,
            index: right,
        }
        | Kind::ElementBorrow {
            pointer: left,
            index: right,
        }
        | Kind::SubArray {
            base: left,
            start: right,
        } => {
            read(*left);
            read(*right);
        }
        Kind::ArraysEqual {
            left,
            right,
            lengths,
        } => [left, right]
            .into_iter()
            .chain(lengths)
            .for_each(|id| read(*id)),
        Kind::Store {
            pointer,
            index,
            value,
        } => [pointer, index, value].into_iter().for_each(|id| read(*id)),
        Kind::Construct { fields: many, .. }
        | Kind::Call {
            arguments: many, ..
        }
        | Kind::BoundCall {
            arguments: many, ..
        }
        | Kind::ArrayLiteral { elements: many }
        | Kind::StaticArray { elements: many }
        | Kind::Bundle { parts: many } => many.iter().for_each(|id| read(*id)),
        Kind::Match { subject, arms, .. } => {
            read(*subject);
            arms.iter().for_each(|arm| read(arm.body));
        }
        Kind::Select {
            left,
            right,
            then_branch,
            else_branch,
            ..
        } => [left, right, then_branch, else_branch]
            .into_iter()
            .for_each(|id| read(*id)),
        Kind::Loop {
            start: left,
            end: right,
            carried,
            ..
        }
        | Kind::While {
            left,
            right,
            carried,
            ..
        } => {
            read(*left);
            read(*right);
            for slot in carried {
                read(slot.initial);
                read(slot.next);
            }
        }
    }
}
