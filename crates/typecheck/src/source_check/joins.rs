//! A `when` statement whose branches fall through: `when c then <block> [else <block>]` with no
//! `return`, followed by more statements.
//!
//! The statement is checked once, not once per branch: the then-block runs under the comparison,
//! the state is put back, the else-block runs under its negation, and the two ends are joined.
//! That keeps a sequence of `k` such statements at `k` joins instead of `2^k` worlds. A branch that
//! itself makes a replay choice still multiplies with the other branch's choices; isolating those is a
//! later step.
//!
//! What the join keeps: a local both branches left alone, for a local either one assigned a fresh
//! number spanning both values, and for a local either one gave a new record its place from the
//! branch point, standing as both new records do, with what it holds unknown. What it drops: the
//! comparison, every fact the branches added, and what a branch changed inside a record. What it
//! refuses: a local full at the end of one branch and empty at the end of the other, and a `mut`
//! binding a branch made and left empty, since there is no maybe-moved state and a `mut` binding
//! or parameter must hold a value wherever it ends; and (`Unsupported`) any other owner whose
//! state differs between the ends.
use super::*;
use aggregates::{EvalTask, Owner};
use sums::ValidationState;

/// The state a join carries from the branch point to its end.
pub(super) struct JoinFrame<'a> {
    when: &'a WhenStatement,
    before: ValidationState<'a>,
    assignable: Vec<&'a str>,
    /// The state at the end of the then-block, once it has run.
    then_end: Option<ValidationState<'a>>,
    /// The comparison the branch learns from: none for texts, which only compiling tells apart.
    test: Option<(guards::Relation, Value, guards::Operand)>,
    /// Whether the else path is possible, so whether there is anything to join with.
    fails: bool,
}

impl<'a> Checker<'a> {
    pub(super) fn join_tasks(
        &mut self,
        when: &'a WhenStatement,
        span: SpanId,
        expected: Option<SourceType>,
        visited: bool,
        pending: &mut Vec<EvalTask<'a>>,
        values: &mut Vec<Value>,
    ) -> Result<()> {
        let (_, leaves) =
            guards::conditions(&when.condition).ok_or(SourceCheckError::Unsupported)?;
        let [leaf] = leaves[..] else {
            return Err(SourceCheckError::Unsupported);
        };
        let relation = leaf.relation;
        if !visited {
            let blocks = std::iter::once(&when.then_block)
                .chain(when.else_branch.iter().map(|branch| &branch.block));
            for block in blocks {
                // A branch that returns is a guard; here both must fall through.
                if block
                    .value
                    .statements
                    .iter()
                    .any(|statement| matches!(statement.value, Statement::Return(_)))
                {
                    return Err(SourceCheckError::Unsupported);
                }
            }
            self.keyword(when.when_keyword, "when")?;
            self.keyword(when.then_keyword, "then")?;
            self.child(span, when.condition.span_id)?;
            self.child(span, when.then_block.span_id)?;
            if let Some(branch) = &when.else_branch {
                self.keyword(branch.else_keyword, "else")?;
                self.child(span, branch.else_keyword)?;
                self.child(span, branch.block.span_id)?;
            }
            self.condition_syntax(&when.condition)?;
            self.charge(3)?;
            pending.push(EvalTask::Join(when, span, expected, true));
            leaf.operands(pending);
            return Ok(());
        }
        let test = match values[..] {
            [.., left, right] if left.ty == SourceType::Text && right.ty == SourceType::Text => {
                self.text_relation(relation)?;
                values.truncate(values.len() - 2);
                None
            }
            _ => {
                let right = self.pop_operand(relation, values)?;
                let left = values.pop().ok_or(SourceCheckError::Malformed)?;
                // An unrestricted domain compares as the number it holds.
                let left = self.condition_number(left)?;
                self.scalar(left)?;
                Some((relation, self.ensure_identity(left)?, right))
            }
        };
        let (holds, fails) = match test {
            Some((relation, left, right)) => (
                relation.possible(left, right),
                relation.negate().possible(left, right),
            ),
            None => (true, true),
        };
        let before = self.validation_state()?;
        let frame = JoinFrame {
            when,
            before,
            assignable: self.proof.assignable.clone(),
            then_end: None,
            test,
            fails,
        };
        if holds {
            if let Some((relation, left, right)) = test {
                self.assume_relation(relation, left, right)?;
            }
            pending.push(EvalTask::JoinThen(Box::new(frame)));
            self.statement_tasks(
                when.then_block.span_id,
                &when.then_block.value.statements,
                None,
                usize::MAX,
                pending,
            )?;
            Ok(())
        } else {
            self.join_else_phase(frame, pending)
        }
    }

    /// The then-block has run. If the else path is possible, run it from the branch point.
    pub(super) fn join_then(
        &mut self,
        mut frame: JoinFrame<'a>,
        pending: &mut Vec<EvalTask<'a>>,
    ) -> Result<()> {
        if !frame.fails {
            // The then path is the only one: it continues as it is, keeping what it learned.
            self.leave_scope(&frame);
            return Ok(());
        }
        frame.then_end = Some(self.validation_state()?);
        self.join_else_phase(frame, pending)
    }

    fn join_else_phase(
        &mut self,
        frame: JoinFrame<'a>,
        pending: &mut Vec<EvalTask<'a>>,
    ) -> Result<()> {
        self.proof.restore_validation(frame.before.clone());
        self.proof.assignable = frame.assignable.clone();
        if let Some((relation, left, right)) = frame.test {
            self.assume_relation(relation.negate(), left, right)?;
        }
        let when = frame.when;
        pending.push(EvalTask::JoinElse(Box::new(frame)));
        if let Some(branch) = &when.else_branch {
            self.statement_tasks(
                branch.block.span_id,
                &branch.block.value.statements,
                None,
                usize::MAX,
                pending,
            )?;
        }
        Ok(())
    }

    /// The else-block has run (or was empty): join its end with the then-block's.
    ///
    /// A `mut` binding a branch made ends with it, and must hold a value by then. A local full at
    /// the end of one branch and empty at the end of the other is refused, a binding that borrows
    /// named before the place it borrows, since there is no maybe-moved state. A local given a
    /// new value in a branch keeps its owner from the branch point, standing as both new values
    /// do, its old value ended and kept by no other name; it holds nothing either branch tells
    /// apart, so nothing it holds may be a loan that keeps a place borrowed.
    pub(super) fn join_else(&mut self, mut frame: JoinFrame<'a>) -> Result<()> {
        let Some(then_end) = frame.then_end.take() else {
            // Only the else path was possible.
            self.leave_scope(&frame);
            return Ok(());
        };
        let count = frame.before.names.len();
        let owners = frame.before.owners.len();
        self.charge(count + owners + then_end.owners.len() + self.proof.owners.len())?;
        let else_owners = self.proof.owners.clone();
        let before = &frame.before.owners;
        for end in [&then_end.owners, &else_owners] {
            if let Some(name) = emptied_in_branch(before, end) {
                return Err(self.still_empty(&name));
            }
        }
        let else_names = self.proof.names[..count].to_vec();
        let mut merged = Vec::with_capacity(count);
        let mut spans = Vec::new();
        let mut replaced = Vec::new();
        for (index, (_, b)) in else_names.iter().copied().enumerate().take(count) {
            let (name, original) = frame.before.names[index];
            let a = then_end.names[index].1;
            // A literal has no identity, so a changed number is told apart by its bounds.
            let untouched = |value: Value| {
                value.identity == original.identity
                    && value.lower == original.lower
                    && value.upper == original.upper
                    && value.owner == original.owner
                    && value.borrow == original.borrow
                    && value.available == original.available
            };
            if untouched(a) && untouched(b) {
                merged.push((name, original));
                continue;
            }
            let joinable = |ty: SourceType| match original.ty {
                SourceType::Integer { .. } => matches!(ty, SourceType::Integer { .. }),
                SourceType::Text => ty == SourceType::Text,
                _ => false,
            };
            if joinable(a.ty) && joinable(b.ty) {
                spans.push((index, a, b));
            } else {
                replaced.push((index, a, b));
            }
            merged.push((name, original));
        }
        let uneven = replaced
            .iter()
            .filter(|(_, a, b)| a.available != b.available)
            .map(|&(index, _, _)| (index, frame.before.names[index]))
            .min_by_key(|(_, (_, value))| {
                let owed = value
                    .owner
                    .is_some_and(|owner| before[owner].passing == calls::Passing::Mut);
                (value.borrow.is_none(), !owed)
            });
        if let Some((_, (name, value))) = uneven {
            let owed = value
                .owner
                .is_some_and(|owner| before[owner].passing == calls::Passing::Mut);
            if value.borrow.is_some() || owed {
                return Err(self.still_empty(name));
            }
            let detail = format!(
                "`{name}` holds a value at the end of one branch of this `when` and is empty at the end of the other: both must leave it the same way"
            );
            return Err(self.explain(SourceCheckError::Unconsumed, detail));
        }
        let mut renewed = Vec::new();
        let mut copies = Vec::new();
        let mut held: [Vec<usize>; 2] = [Vec::new(), Vec::new()];
        for &(index, a, b) in &replaced {
            merged[index].1.available = a.available;
            if !a.available {
                continue;
            }
            let original = frame.before.names[index].1;
            let (Some(place), Some(then_owner), Some(else_owner)) =
                (original.owner, a.owner, b.owner)
            else {
                return Err(SourceCheckError::Unsupported);
            };
            let kept = matches!(
                original.ty,
                SourceType::Aggregate { .. } | SourceType::Sum { .. } | SourceType::Generic { .. }
            );
            if !kept || a.ty != original.ty || b.ty != original.ty {
                return Err(SourceCheckError::Unsupported);
            }
            let handles = holds_handles(before, place, HANDLE_DEPTH)
                || holds_handles(&then_end.owners, then_owner, HANDLE_DEPTH)
                || holds_handles(&else_owners, else_owner, HANDLE_DEPTH);
            if handles {
                return Err(SourceCheckError::Unsupported);
            }
            if before[place].unrestricted {
                if original.borrow.is_some() || a.borrow.is_some() || b.borrow.is_some() {
                    return Err(SourceCheckError::Unsupported);
                }
                copies.push(index);
                continue;
            }
            let ends = [
                (&then_end.owners, then_owner, a.borrow),
                (&else_owners, else_owner, b.borrow),
            ];
            for (side, (end, owner, borrow)) in ends.into_iter().enumerate() {
                if !same_loan(before, original.borrow, end, borrow) || !end[owner].moved.is_empty()
                {
                    return Err(SourceCheckError::Unsupported);
                }
                if owner == place {
                    continue;
                }
                if owner < owners {
                    return Err(SourceCheckError::Unsupported);
                }
                if end[place].live {
                    return Err(SourceCheckError::Unconsumed);
                }
                held[side].push(owner);
            }
            let (t, e) = (&then_end.owners[then_owner], &else_owners[else_owner]);
            if t.live != e.live
                || t.passing != e.passing
                || t.unrestricted != e.unrestricted
                || t.drained != e.drained
                || t.droppable != e.droppable
            {
                return Err(SourceCheckError::Unsupported);
            }
            renewed.push((place, else_owner, t.active == e.active));
        }
        // An owner created inside a branch must be gone by its end, unless a local holds it.
        for (end, held) in [(&then_end.owners, &held[0]), (&else_owners, &held[1])] {
            let left = (owners..end.len()).any(|owner| end[owner].live && !held.contains(&owner));
            if left {
                return Err(SourceCheckError::Unconsumed);
            }
        }
        // Owners must be in the same state at both ends: there is no maybe-moved state. What a
        // branch changed inside a value is not known after the join.
        let mut forgotten = Vec::new();
        for index in 0..owners {
            if renewed.iter().any(|&(place, _, _)| place == index) {
                continue;
            }
            let (original, a, b) = (&before[index], &then_end.owners[index], &else_owners[index]);
            let same = a.live == b.live
                && a.moved == b.moved
                && a.slots == b.slots
                && a.drained == b.drained
                && a.stored == b.stored;
            if !same {
                return Err(SourceCheckError::Unsupported);
            }
            if same_contents(original, a) && same_contents(original, b) {
                continue;
            }
            let settled = settled(before, original)
                && settled(&then_end.owners, a)
                && settled(&else_owners, b)
                && !holds_handles(before, index, HANDLE_DEPTH)
                && !holds_handles(&then_end.owners, index, HANDLE_DEPTH)
                && !holds_handles(&else_owners, index, HANDLE_DEPTH);
            if !settled {
                return Err(SourceCheckError::Unsupported);
            }
            forgotten.push(index);
        }
        // Back to the branch point, minus what the comparison taught, plus the joined values.
        let next_identity = then_end.next_identity.max(self.proof.next_identity);
        let before = frame.before;
        self.proof.restore_validation(before);
        self.proof.next_identity = next_identity;
        self.proof.assignable = frame.assignable;
        self.proof.names = merged.into();
        for (index, end) in else_owners.iter().enumerate().take(owners) {
            let owner = &mut self.proof.owners[index];
            for (loan, now) in owner.lent.iter_mut().zip(&end.lent) {
                loan.emptied.clone_from(&now.emptied);
            }
            if renewed.iter().any(|&(place, _, _)| place == index) {
                continue;
            }
            owner.live = end.live;
            owner.moved.clone_from(&end.moved);
            owner.slots.clone_from(&end.slots);
            owner.drained = end.drained;
            owner.stored = end.stored;
        }
        for index in forgotten {
            let active = self.proof.owners[index].active;
            self.forget_contents(index);
            self.proof.owners[index].active = active;
        }
        for (place, else_owner, same_active) in renewed {
            let end = &else_owners[else_owner];
            let owner = &mut self.proof.owners[place];
            owner.live = end.live;
            owner.passing = end.passing;
            owner.unrestricted = end.unrestricted;
            owner.drained = end.drained;
            owner.droppable = end.droppable;
            owner.stored = end.stored;
            owner.claims.clear();
            let active = end.active.filter(|_| same_active);
            self.forget_contents(place);
            self.proof.owners[place].active = active;
        }
        for index in copies {
            let value = self.proof.names[index].1;
            let owner = value.owner.ok_or(SourceCheckError::Malformed)?;
            let copy = self.clone_owner(owner)?;
            self.forget_contents(copy);
            self.proof.owners[copy].claims.clear();
            self.proof.names[index].1 = Value {
                owner: Some(copy),
                ..value
            };
        }
        for (index, a, b) in spans {
            let lower = a.lower.min(b.lower);
            let upper = a.upper.max(b.upper);
            let original = self.proof.names[index].1;
            // A text is one of the two, whose byte length is one of theirs.
            if original.ty == SourceType::Text {
                let mut fresh = self.fresh_value(SourceType::Text)?;
                (fresh.lower, fresh.upper, fresh.integer_domain) =
                    (lower, upper, Some((lower, upper)));
                self.proof.names[index].1 = fresh;
                continue;
            }
            let fresh = self.fresh_value(SourceType::Integer { lower, upper })?;
            self.proof.names[index].1 = Value {
                integer_domain: original.integer_domain,
                available: true,
                affine: None,
                ..fresh
            };
        }
        Ok(())
    }

    /// Drop what the branches declared: locals bound inside them end with the statement.
    fn leave_scope(&mut self, frame: &JoinFrame<'a>) {
        self.proof.names.truncate(frame.before.names.len());
        self.proof
            .assignable
            .retain(|name| frame.assignable.contains(name));
    }
}

/// The name of a `mut` binding a branch made and left empty: a loan taken in the branch that
/// still holds the mark `empty_handle` set.
fn emptied_in_branch(before: &[Owner], end: &[Owner]) -> Option<String> {
    end.iter().enumerate().find_map(|(index, owner)| {
        let kept = before.get(index).map_or(0, |owner| owner.lent.len());
        owner
            .lent
            .iter()
            .skip(kept)
            .find_map(|loan| loan.emptied.clone())
    })
}

/// Whether a handle at the end of a branch borrows the place it borrowed at the branch point:
/// a place filled whole holds its loan on the new value.
fn same_loan(
    before: &[Owner],
    original: Option<loans::LoanRef>,
    end: &[Owner],
    now: Option<loans::LoanRef>,
) -> bool {
    let (Some(original), Some(now)) = (original, now) else {
        return original.is_none() && now.is_none();
    };
    let loan = |owners: &[Owner], at: loans::LoanRef| {
        owners
            .get(at.owner)
            .and_then(|owner| owner.lent.get(at.index as usize))
            .map(|loan| (loan.exclusive, loan.raw, loan.depth, loan.path.clone()))
    };
    let first = loan(before, original);
    first.is_some() && first == loan(end, now)
}

/// Whether an owner holds what it held at the branch point. A number that was only given an
/// identity since is the same number.
fn same_contents(original: &Owner, end: &Owner) -> bool {
    original.materialized == end.materialized
        && original.children.len() == end.children.len()
        && original
            .children
            .iter()
            .zip(&end.children)
            .all(|(before, after)| {
                before.owner == after.owner
                    && before.borrow == after.borrow
                    && before.available == after.available
                    && before.lower == after.lower
                    && before.upper == after.upper
                    && (before.identity == after.identity || before.identity.is_none())
            })
}

/// How deep `holds_handles` looks before it assumes a loan is held.
const HANDLE_DEPTH: u32 = 8;

/// Whether what an owner holds holds a loan, at any depth: forgetting it would let the place
/// the loan is on go free while the value still borrows it.
fn holds_handles(owners: &[Owner], owner: usize, depth: u32) -> bool {
    let Some(record) = owners.get(owner) else {
        return false;
    };
    record.children.iter().any(|child| {
        child.borrow.is_some()
            || child
                .owner
                .is_some_and(|inner| depth == 0 || holds_handles(owners, inner, depth - 1))
    })
}

/// Whether an owner's contents can be forgotten without losing track of a value: nothing in it
/// was moved out and nothing it holds owes an ending of its own.
fn settled(owners: &[Owner], owner: &Owner) -> bool {
    owner.moved.is_empty()
        && owner
            .children
            .iter()
            .all(|child| child.owner.is_none_or(|inner| !owners[inner].live))
}
