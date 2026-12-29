//! Where a recorded array comes from: the nodes that made it, or were given it, before it was
//! lent, chosen between or carried by a loop.
//!
//! One definition, used by the checker (a loop carries an array only while it stays where it is)
//! and by the lowering (an array handed back may be at another parameter's place).
use std::collections::BTreeSet;

use super::body::{CheckedSourceBodyExpr, CheckedSourceBodyKind as Kind};
use super::{CheckedSourceCallee, SourceType};

/// The nodes `node` may be, followed back through whatever leaves an array where it is. `lent`
/// says which parameter of a callee its given `mut` output is, `None` when what comes back may be
/// elsewhere; the call then counts as where the array comes from.
pub fn origins(
    nodes: &[CheckedSourceBodyExpr],
    node: u32,
    lent: &dyn Fn(CheckedSourceCallee, u32) -> Option<u32>,
) -> BTreeSet<u32> {
    let mut found = BTreeSet::new();
    let mut seen = BTreeSet::new();
    // A node, and which part of it when it is a bundle.
    let mut pending = vec![(node, None)];
    while let Some((node, part)) = pending.pop() {
        if !seen.insert((node, part)) {
            continue;
        }
        match (&nodes[node as usize].kind, part) {
            (Kind::CallOut { call, index }, None) => {
                let given = match &nodes[*call as usize].kind {
                    Kind::Call {
                        callee, arguments, ..
                    } => lent(*callee, *index)
                        .and_then(|parameter| arguments.get(parameter as usize).copied()),
                    _ => None,
                };
                match given {
                    Some(given) => pending.push((given, None)),
                    None => {
                        found.insert(node);
                    }
                }
            }
            (Kind::Widen { operand }, None)
                if matches!(nodes[*operand as usize].ty, SourceType::Array { .. }) =>
            {
                pending.push((*operand, None));
            }
            (Kind::Part { bundle, index }, None) => pending.push((*bundle, Some(*index))),
            (Kind::Bundle { parts }, Some(index)) => pending.push((parts[index as usize], None)),
            (
                Kind::Select {
                    then_branch,
                    else_branch,
                    ..
                },
                _,
            ) => pending.extend([(*then_branch, part), (*else_branch, part)]),
            (Kind::Match { arms, .. }, _) => {
                pending.extend(arms.iter().map(|arm| (arm.body, part)));
            }
            (Kind::LoopResult { looped, index }, None) => {
                let (Kind::Loop { carried, .. } | Kind::While { carried, .. }) =
                    &nodes[*looped as usize].kind
                else {
                    unreachable!("a loop result names its loop")
                };
                let carry = &carried[*index as usize];
                // What a pass is given is what the loop was, or what a pass left.
                seen.insert((carry.placeholder, None));
                pending.extend([(carry.initial, None), (carry.next, None)]);
            }
            _ => {
                found.insert(node);
            }
        }
    }
    found
}
