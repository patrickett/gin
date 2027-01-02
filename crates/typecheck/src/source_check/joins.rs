//! A `when` statement whose branches fall through: `when c then <block> [else <block>]` with no
//! `return`, followed by more statements.
//!
//! The statement is checked once, not once per branch: the then-block runs under the comparison,
//! the state is put back, the else-block runs under its negation, and the two ends are joined.
//! That keeps a sequence of `k` such statements at `k` joins instead of `2^k` worlds. A branch that
//! itself makes a replay choice still multiplies with the other branch's choices; isolating those is a
//! later step.
//!
//! A condition of several comparisons is as many statements, one inside the other: `when a and b
//! then x else y` is `when a then (when b then x else y) else y`, and `when a or b then x else y`
//! is `when a then x else (when b then x else y)`. So each comparison is made knowing what the
//! ones before it told, and the cost stays linear in their number.
//!
//! What the join keeps: a local both branches left alone, and for one either branch changed, what
//! the two ends hold joined. A number either branch wrote, a local, a field at any depth of the
//! records a local holds or an element of an array, becomes a fresh number spanning both values;
//! an element only one end read or wrote is any value of its type. A record that stays in its
//! place keeps it, its fields joined; one given a new value, or moved in from another local, gets
//! a fresh owner standing for both ends, whose fields are joined where both ends hold them and
//! unknown where they do not. A record that holds a loan holds either end's loan: every place
//! either end lends stays lent, as the stronger kind where the ends lend one place differently,
//! for as long as the record is read, and a place a `mut` loan may have written is not known after.
//! A local holding a loan that nothing after the `when` reads ends at both ends (`liveness.rs`).
//! What it drops: the comparison and every fact the branches added. What it refuses: a local full
//! at the end of one branch and empty at the end of the other, and a `mut` binding a branch made
//! and left empty, since there is no maybe-moved state and a `mut` binding or parameter must hold
//! a value wherever it ends; a value a branch made that no local holds; and (`Unsupported`) an
//! owner whose state the ends leave differently in a way no join stands for, such as a loan a
//! branch emptied or a memory view of different places.
use super::*;
use aggregates::{EvalTask, Owner};
use loans::{Loan, LoanRef};
use skipped_arms::Part;
use sums::ValidationState;

/// The state a join carries from the branch point to its end.
pub(super) struct JoinFrame<'a> {
    when: &'a WhenStatement,
    before: ValidationState<'a>,
    assignable: std::collections::HashSet<&'a str>,
    /// The state at the end of the then-block, once it has run.
    then_end: Option<ValidationState<'a>>,
    /// The comparison the branch learns from.
    test: (guards::Relation, guards::Compared),
    /// Whether the else path is possible, so whether there is anything to join with.
    fails: bool,
    /// The locals that ended at the end of the then-block, nothing after the `when` reading them.
    retired: Vec<usize>,
    /// Which comparison of the condition this joins on, and how the condition combines them.
    leaf: usize,
    connective: guards::Connective,
    last: bool,
}

impl<'a> JoinFrame<'a> {
    /// The rest of the condition, as a `when` of its own inside a branch of this one.
    fn next_comparison(&self) -> EvalTask<'a> {
        let stage = guards::GuardStage {
            leaf: self.leaf + 1,
            visited: false,
        };
        EvalTask::Join(self.when, self.when.when_keyword, stage)
    }
}

impl<'a> Checker<'a> {
    pub(super) fn join_tasks(
        &mut self,
        when: &'a WhenStatement,
        span: SpanId,
        stage: guards::GuardStage,
        pending: &mut Vec<EvalTask<'a>>,
        values: &mut Vec<Value>,
    ) -> Result<()> {
        let (connective, leaves) = guards::conditions(&when.condition)
            .ok_or_else(|| self.not_a_condition(&when.condition))?;
        let leaf = leaves[stage.leaf];
        let relation = leaf.relation;
        let visited = guards::GuardStage {
            visited: true,
            ..stage
        };
        if !stage.visited && stage.leaf > 0 {
            self.charge(3)?;
            pending.push(EvalTask::Join(when, span, visited));
            leaf.operands(self, pending);
            return Ok(());
        }
        let condition = when.condition.span_id;
        if !stage.visited {
            let blocks = std::iter::once(&when.then_block)
                .chain(when.else_branch.iter().map(|branch| &branch.block));
            for block in blocks {
                // A branch that returns is a guard; here both must fall through.
                let mut statements = block.value.statements.iter();
                if let Some(leaving) =
                    statements.find(|statement| matches!(statement.value, Statement::Return(_)))
                {
                    if statements.next().is_none() {
                        return Err(self.misplaced_return().at(leaving.span_id));
                    }
                    let message = "what follows this `return` never runs";
                    let fix = "remove it, or move the `return` to the end";
                    let kind = SourceCheckError::Unsupported;
                    return Err(self
                        .miswritten(kind, SourceCheckCode::MisplacedReturn, message, fix)
                        .at(leaving.span_id));
                }
            }
            self.condition_syntax(&when.condition)?;
            self.charge(3)?;
            pending.push(EvalTask::Join(when, span, visited));
            leaf.operands(self, pending);
            return Ok(());
        }
        let compared = self.take_compared(leaf, values)?;
        let holds = compared.possible(relation);
        let fails = compared.possible(relation.negate());
        self.skipped_arms.visit(condition, stage.leaf);
        for (part, runs) in [(Part::Then, holds), (Part::Else, fails)] {
            self.skipped_arms.note((condition, stage.leaf, part), runs);
        }
        let before = self.validation_state()?;
        let frame = JoinFrame {
            when,
            before,
            assignable: self.proof.assignable.clone(),
            then_end: None,
            test: (relation, compared),
            fails,
            retired: Vec::new(),
            leaf: stage.leaf,
            connective,
            last: stage.leaf + 1 == leaves.len(),
        };
        if holds {
            self.assume_compared(relation, compared)?;
            let next = (connective == guards::Connective::And && !frame.last)
                .then(|| frame.next_comparison());
            pending.push(EvalTask::JoinThen(Box::new(frame)));
            if let Some(next) = next {
                pending.push(next);
                return Ok(());
            }
            self.statement_tasks(&when.then_block.value.statements, None, usize::MAX, pending)?;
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
        frame.retired = self.retire_after(&frame.when.then_block.value)?;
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
        let (relation, compared) = frame.test;
        self.assume_compared(relation.negate(), compared)?;
        let when = frame.when;
        let next = (frame.connective == guards::Connective::Or && !frame.last)
            .then(|| frame.next_comparison());
        pending.push(EvalTask::JoinElse(Box::new(frame)));
        if let Some(next) = next {
            pending.push(next);
            return Ok(());
        }
        if let Some(branch) = &when.else_branch {
            self.statement_tasks(&branch.block.value.statements, None, usize::MAX, pending)?;
        }
        Ok(())
    }

    /// The else-block has run (or was empty): join its end with the then-block's.
    ///
    /// A `mut` binding a branch made ends with it, and must hold a value by then. A local full at
    /// the end of one branch and empty at the end of the other is refused, a binding that borrows
    /// named before the place it borrows, since there is no maybe-moved state. Every other local
    /// is joined from what the two ends hold (`join_value`), from the first declared on, so the
    /// place a loan is on is joined before any value that holds the loan.
    pub(super) fn join_else(&mut self, mut frame: JoinFrame<'a>) -> Result<()> {
        let retired = self.retire_after(&frame.when.then_block.value)?;
        let Some(mut then_end) = frame.then_end.take() else {
            // Only the else path was possible.
            self.leave_scope(&frame);
            return Ok(());
        };
        let count = frame.before.names.len();
        for &index in frame.retired.iter().filter(|&&index| index < count) {
            let value = self.proof.names[index].1;
            if value.available && !liveness::owes(&self.proof.owners, value) {
                self.proof.names[index].1.available = false;
            }
        }
        for &index in retired.iter().filter(|&&index| index < count) {
            let value = then_end.names[index].1;
            if value.available && !liveness::owes(&then_end.owners, value) {
                then_end.names[index].1.available = false;
            }
        }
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
        let made = [
            then_end.names[count..].to_vec(),
            self.proof.names[count..].to_vec(),
        ];
        let uneven = (0..count)
            .filter(|&index| then_end.names[index].1.available != else_names[index].1.available)
            .map(|index| frame.before.names[index])
            .min_by_key(|(_, value)| {
                let owed = value
                    .owner
                    .is_some_and(|owner| before[owner].passing == calls::Passing::Mut);
                (value.borrow.is_none(), !owed)
            });
        if let Some((name, value)) = uneven {
            let owed = value
                .owner
                .is_some_and(|owner| before[owner].passing == calls::Passing::Mut);
            if value.borrow.is_some() || owed {
                return Err(self.still_empty(name));
            }
            let detail = format!(
                "`{name}` holds a value at the end of one branch of this `when` and is empty at the end of the other"
            );
            return Err(self.moved_in_one_branch(name, detail));
        }
        let next_identity = then_end.next_identity.max(self.proof.next_identity);
        let dropped =
            self.dropped_owners(&frame.before, [&then_end.names[..count], &else_names])?;
        let mut join = Join {
            made,
            names: [then_end.names[..count].to_vec(), else_names],
            reached: [
                vec![false; then_end.owners.len()],
                vec![false; else_owners.len()],
            ],
            owners: [then_end.owners, else_owners],
            before: owners,
            lent: before.iter().map(|owner| owner.lent.len()).collect(),
            identity: frame.before.next_identity,
            done: 0,
            kept: vec![false; owners],
            loaned: vec![false; owners],
            dropped,
            pairs: Vec::new(),
        };
        // Back to the branch point, minus what the comparison taught, plus the joined values.
        self.proof.restore_validation(frame.before);
        self.proof.next_identity = next_identity;
        self.proof.assignable = frame.assignable;
        for (index, end) in join.owners[1].iter().enumerate().take(owners) {
            if end.lent.is_empty() {
                continue;
            }
            let owner = &mut self.proof.owners[index];
            for (loan, now) in owner.lent.iter_mut().zip(&end.lent) {
                loan.emptied.clone_from(&now.emptied);
            }
        }
        for index in 0..count {
            let original = self.proof.names[index].1;
            let (a, b) = (join.names[0][index].1, join.names[1][index].1);
            let joined = if !a.available {
                Value {
                    available: false,
                    ..original
                }
            } else if same_kind(a.ty, original.ty) && same_kind(b.ty, original.ty) {
                self.join_value(&mut join, a, b, original.integer_domain, JOIN_DEPTH)?
            } else {
                return Err(Flaw::unexplained(SourceCheckError::Unsupported));
            };
            self.proof.names[index].1 = joined;
            join.done = index + 1;
        }
        self.join_unreached(&mut join)
    }

    /// What one value is after the join, from `a`, what the then-block left, and `b`, what the
    /// else-block left:
    ///
    /// * a number either branch changed spans the two, within `domain`, the range declared for
    ///   it; one both left alone is kept, with all that is known of it;
    /// * a value whose owner the branch point had and both ends still hold keeps that owner, and
    ///   what it holds is joined in place (`join_kept`), so a field a branch wrote spans the two
    ///   values at any depth;
    /// * a value held by different owners at the two ends (given a new value, or a value moved in
    ///   from another local) gets a new owner standing for both (`join_owners`);
    /// * a handle borrows every place either end's handle borrows (`join_handle`).
    fn join_value(
        &mut self,
        join: &mut Join<'a>,
        a: Value,
        b: Value,
        domain: Option<(I256, I256)>,
        depth: u32,
    ) -> Result<Value> {
        self.charge(1)?;
        let depth = depth
            .checked_sub(1)
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Unsupported))?;
        if a.available != b.available || !same_kind(a.ty, b.ty) {
            return Err(Flaw::unexplained(SourceCheckError::Unsupported));
        }
        if !a.available {
            let made = b.owner.is_some_and(|owner| owner >= join.before);
            if same_value(a, b) && join.reusable(b) && !made {
                return Ok(b);
            }
            return Err(Flaw::unexplained(SourceCheckError::Unsupported));
        }
        if a.borrow.is_some() || b.borrow.is_some() {
            return self.join_handle(join, a, b, domain, depth);
        }
        match (a.owner, b.owner) {
            (None, None) => self.join_number(join, a, b, domain),
            (Some(then_owner), Some(else_owner)) => {
                let owner = if then_owner == else_owner && then_owner < join.before {
                    self.join_kept(join, then_owner, b.ty, depth)?;
                    then_owner
                } else {
                    self.join_owners(join, [then_owner, else_owner], b.ty, depth)?
                };
                let identity = self.joined_identity(join, a, b)?;
                Ok(Value {
                    owner: Some(owner),
                    identity,
                    ..b
                })
            }
            _ => Err(Flaw::unexplained(SourceCheckError::Unsupported)),
        }
    }

    /// A number either branch may have changed: the one both left, else a new one spanning both.
    fn join_number(
        &mut self,
        join: &Join<'a>,
        a: Value,
        b: Value,
        domain: Option<(I256, I256)>,
    ) -> Result<Value> {
        if same_value(a, b) && join.reusable(b) {
            return Ok(b);
        }
        let (lower, upper) = (a.lower.min(b.lower), a.upper.max(b.upper));
        match b.ty {
            SourceType::Integer { .. } => {
                let fresh = self.fresh_value(SourceType::Integer { lower, upper })?;
                Ok(Value {
                    integer_domain: domain,
                    available: true,
                    affine: None,
                    ..fresh
                })
            }
            SourceType::Unit => Ok(b),
            _ => Err(Flaw::unexplained(SourceCheckError::Unsupported)),
        }
    }

    /// The identity of a value after the join: its own when both ends hold it and the branch
    /// point had it, else a new one, since a branch's identities mean nothing after the join.
    fn joined_identity(&mut self, join: &Join<'a>, a: Value, b: Value) -> Result<Option<u32>> {
        if same_value(a, b) && join.reusable(b) {
            return Ok(b.identity);
        }
        let identity = self.proof.next_identity;
        self.proof.next_identity = identity
            .checked_add(1)
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Budget))?;
        Ok(Some(identity))
    }

    /// An owner of the branch point that holds one value at both ends. It is in one state at both
    /// ends, since there is no maybe-moved state, and each value it holds is joined: an array's at
    /// the slots both ends hold, a slot one end alone holds being any value of its type after the
    /// join. When the ends hold differently shaped contents (one read a field the other did not,
    /// two cases of a union), what it holds is forgotten, if forgetting loses no obligation and
    /// no loan.
    fn join_kept(
        &mut self,
        join: &mut Join<'a>,
        owner: usize,
        ty: SourceType,
        depth: u32,
    ) -> Result<()> {
        if join.kept[owner] {
            return Ok(());
        }
        join.kept[owner] = true;
        join.reached[0][owner] = true;
        join.reached[1][owner] = true;
        // Numbers in an owner neither branch wrote to are joined already. What it holds by
        // another owner or a loan may have changed without it, so that is still walked.
        if self.untouched(join, owner) {
            let record = &self.proof.owners[owner];
            let numbers = record
                .children
                .iter()
                .all(|child| child.available && child.owner.is_none() && child.borrow.is_none());
            if numbers {
                return self.charge(1 + 2 * record.slots.len());
            }
        }
        let [x, y] = [&join.owners[0][owner], &join.owners[1][owner]];
        self.charge(1 + x.slots.len() + y.slots.len())?;
        let array = matches!(ty, SourceType::Array { .. });
        let same = x.owed == y.owed
            && x.passing == y.passing
            && x.unrestricted == y.unrestricted
            && x.droppable == y.droppable
            && (array || x.slots == y.slots)
            && x.stored == y.stored;
        if !same {
            {
                let detail = "the branches leave a value in different states".to_owned();
                let support =
                    explain::Support::Fix("leave it the same in both branches".to_owned());
                return Err(self.explain(
                    SourceCheckError::Unsupported,
                    SourceCheckCode::BranchesDisagree,
                    detail,
                    support,
                ));
            }
        }
        let shaped = x.materialized == y.materialized
            && x.active == y.active
            && x.children.len() == y.children.len();
        let joined = if array {
            let common = common_slots(&join.owners, owner)
                .ok_or_else(|| Flaw::unexplained(SourceCheckError::Unsupported))?;
            Some(
                common
                    .into_iter()
                    .map(|(slot, a, b)| (slot, (a, b)))
                    .unzip(),
            )
        } else {
            shaped.then(|| {
                let pairs = x.children.iter().copied().zip(y.children.iter().copied());
                (y.slots.clone(), pairs.collect::<Vec<_>>())
            })
        };
        let active = if x.active == y.active { y.active } else { None };
        let (owed, stored) = (y.owed.clone(), y.stored);
        if let Some((slots, pairs)) = joined {
            let materialized = x.materialized
                && y.materialized
                && slots.len() == x.slots.len()
                && slots.len() == y.slots.len();
            let children = self.join_children(join, &pairs, depth)?;
            let record = &self.proof.owners[owner];
            let changed = !record.materialized
                || record.children.len() != children.len()
                || record
                    .children
                    .iter()
                    .zip(&children)
                    .any(|(old, new)| !same_value(*old, *new));
            // A join that gives back what is there writes nothing, so the owner stays shared.
            if record.children != children
                || record.slots != slots
                || record.materialized != materialized
                || record.active != active
            {
                let record = &mut self.proof.owners[owner];
                record.children = children;
                record.slots = slots;
                record.materialized = materialized;
                record.active = active;
            }
            if materialized && changed {
                self.assume_record(owner, ty)?;
            }
        } else {
            let forgettable = forgettable(&join.owners[0], owner, JOIN_DEPTH)
                && forgettable(&join.owners[1], owner, JOIN_DEPTH);
            if !forgettable {
                return Err(Flaw::unexplained(SourceCheckError::Unsupported));
            }
            self.forget_contents(owner);
            self.proof.owners[owner].active = active;
        }
        let record = &self.proof.owners[owner];
        if record.owed != owed || record.stored != stored {
            let record = &mut self.proof.owners[owner];
            record.owed = owed;
            record.stored = stored;
        }
        Ok(())
    }

    /// Whether both ends of the `when` hold an owner just as the branch point had it.
    fn untouched(&self, join: &Join<'a>, owner: usize) -> bool {
        let now = &self.proof.owners[owner];
        join.owners.iter().all(|end| end[owner].is(now))
    }

    /// Two owners that hold one value, one at each end, that are not one owner of the branch
    /// point: a new owner stands for both, in the state both are in, holding what their contents
    /// join to, or, when they hold differently shaped contents, nothing either end tells apart.
    /// The owners it stands for hold nothing after the join (`join_unreached`).
    fn join_owners(
        &mut self,
        join: &mut Join<'a>,
        pair: [usize; 2],
        ty: SourceType,
        depth: u32,
    ) -> Result<usize> {
        self.charge(join.pairs.len() + 1)?;
        if let Some(&(_, owner)) = join.pairs.iter().find(|(known, _)| *known == pair) {
            return Ok(owner);
        }
        let kind = matches!(
            ty,
            SourceType::Aggregate { .. }
                | SourceType::Sum { .. }
                | SourceType::Generic { .. }
                | SourceType::Sequence { .. }
        );
        if !kind {
            return Err(Flaw::unexplained(SourceCheckError::Unsupported));
        }
        let [x, y] = [&join.owners[0][pair[0]], &join.owners[1][pair[1]]];
        let same = x.owed == y.owed
            && x.passing == y.passing
            && x.unrestricted == y.unrestricted
            && x.droppable == y.droppable
            && x.owed.moved.is_empty()
            && x.slots == y.slots;
        if !same {
            return Err(Flaw::unexplained(SourceCheckError::Unsupported));
        }
        let shaped = x.materialized
            && y.materialized
            && x.active == y.active
            && x.children.len() == y.children.len();
        let forgettable = forgettable(&join.owners[0], pair[0], JOIN_DEPTH)
            && forgettable(&join.owners[1], pair[1], JOIN_DEPTH);
        if !shaped && !forgettable {
            return Err(Flaw::unexplained(SourceCheckError::Unsupported));
        }
        let pairs: Vec<(Value, Value)> = if shaped {
            x.children
                .iter()
                .copied()
                .zip(y.children.iter().copied())
                .collect()
        } else {
            Vec::new()
        };
        let template = Owner {
            owed: y.owed.clone(),
            unrestricted: y.unrestricted,
            passing: y.passing,
            children: Vec::new(),
            slots: y.slots.clone(),
            active: if x.active == y.active { y.active } else { None },
            materialized: shaped,
            stored: x.stored || y.stored,
            lent: Vec::new(),
            droppable: y.droppable,
            extent: None,
            memory: false,
            start: None,
            claims: Vec::new(),
        };
        for (side, owner) in pair.into_iter().enumerate() {
            join.reached[side][owner] = true;
        }
        let fresh = self.fresh_value(ty)?;
        let owner = fresh
            .owner
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
        self.proof.owners[owner] = template.into();
        join.pairs.push((pair, owner));
        let children = self.join_children(join, &pairs, depth)?;
        self.proof.owners[owner].children = children;
        if shaped {
            self.assume_record(owner, ty)?;
        }
        Ok(owner)
    }

    fn join_children(
        &mut self,
        join: &mut Join<'a>,
        pairs: &[(Value, Value)],
        depth: u32,
    ) -> Result<Vec<Value>> {
        let mut children = Vec::with_capacity(pairs.len());
        for &(a, b) in pairs {
            children.push(self.join_value(join, a, b, b.integer_domain, depth)?);
        }
        Ok(children)
    }

    /// A record whose fields the join gave new values holds what both ends proved of it: the
    /// claims its type makes of its fields.
    fn assume_record(&mut self, owner: usize, ty: SourceType) -> Result<()> {
        let ty = self.proof.owners[owner].active.unwrap_or(ty);
        let SourceType::Aggregate { id } = ty else {
            return Ok(());
        };
        let mut children = self.proof.owners[owner].children.clone();
        if children.len() != self.instance_fields(id)?.len() {
            return Ok(());
        }
        self.field_requirements(id, &mut children, true)?;
        self.proof.owners[owner].children = children;
        Ok(())
    }

    /// A handle at both ends. It holds the loan both held, if the branch point made it; else a
    /// new loan on each place either end borrows, on the owner the join gave that place, the
    /// others tied to the one it holds so that every place stays borrowed while the handle lives,
    /// and a place both ends borrow is lent as the stronger of the two. What it reads is the place
    /// both borrow, or a number of its own, joined as any number is, when what it borrows is a
    /// number; when they borrow different places, a value neither end tells apart, and since a
    /// `mut` handle may then write either place without the place seeing it, what each holds is
    /// forgotten.
    fn join_handle(
        &mut self,
        join: &mut Join<'a>,
        a: Value,
        b: Value,
        domain: Option<(I256, I256)>,
        depth: u32,
    ) -> Result<Value> {
        let (Some(then_loan), Some(else_loan)) = (a.borrow, b.borrow) else {
            return Err(Flaw::unexplained(SourceCheckError::Unsupported));
        };
        let [t, e] = [(0, then_loan), (1, else_loan)].map(|(side, at): (usize, LoanRef)| {
            join.owners[side]
                .get(at.owner)
                .and_then(|owner| owner.lent.get(at.index as usize))
                .cloned()
        });
        let (Some(t), Some(e)) = (t, e) else {
            return Err(Flaw::unexplained(SourceCheckError::Malformed));
        };
        let kept = then_loan == else_loan && join.made_before(then_loan);
        if t.emptied.is_some() || e.emptied.is_some() || t.raw != e.raw || (t.raw && !kept) {
            return Err(Flaw::unexplained(SourceCheckError::Unsupported));
        }
        let same_place = t.depth == e.depth && t.path == e.path;
        let exclusive = t.exclusive || e.exclusive;
        let borrow = if kept {
            join.loaned[then_loan.owner] = true;
            then_loan
        } else {
            let mut tied = self.tied_loans(join, &e.tied)?;
            let then_tied = self.tied_loans(join, &t.tied)?;
            let place = join.place(&self.proof.names, e.depth)?;
            if same_place {
                tied.extend(then_tied);
                let loan = Loan {
                    exclusive,
                    tied,
                    emptied: None,
                    opaque: t.opaque || e.opaque,
                    ..e.clone()
                };
                self.lend_joined(place, loan)?
            } else {
                let then_place = join.place(&self.proof.names, t.depth)?;
                let loan = Loan {
                    tied: then_tied,
                    emptied: None,
                    opaque: true,
                    ..t.clone()
                };
                tied.push(self.lend_joined(then_place, loan)?);
                let loan = Loan {
                    tied,
                    emptied: None,
                    opaque: true,
                    ..e.clone()
                };
                self.lend_joined(place, loan)?
            }
        };
        let value = match (a.owner, b.owner) {
            (None, None) => self.join_number(join, a, b, domain)?,
            (Some(then_owner), Some(else_owner))
                if then_owner == else_owner && then_owner < join.before =>
            {
                self.join_kept(join, then_owner, b.ty, depth)?;
                let identity = self.joined_identity(join, a, b)?;
                Value { identity, ..b }
            }
            (Some(_), Some(_)) => {
                let place = if same_place {
                    self.joined_place(join, e.depth, &e.path)?
                } else {
                    None
                };
                match place {
                    Some(place) => place,
                    None => self.unknown_target(join, [t.depth, e.depth], b, exclusive)?,
                }
            }
            _ => return Err(Flaw::unexplained(SourceCheckError::Unsupported)),
        };
        Ok(Value {
            borrow: Some(borrow),
            ..value
        })
    }

    /// The place a loan is on, as the join left it: the local the loan names and the fields below
    /// it. `None` when that is not a record or union held here.
    fn joined_place(
        &mut self,
        join: &Join<'a>,
        depth: usize,
        path: &[String],
    ) -> Result<Option<Value>> {
        if depth >= join.done {
            return Ok(None);
        }
        let mut value = self.proof.names[depth].1;
        for field in path {
            let Some(owner) = value
                .owner
                .filter(|_| value.available && value.borrow.is_none())
            else {
                return Ok(None);
            };
            let SourceType::Aggregate { id } = self.owner_view(value)?.ty else {
                return Ok(None);
            };
            let index = self.field_index(id, field)?;
            let Some(&child) = self.proof.owners[owner].children.get(index) else {
                return Ok(None);
            };
            value = child;
        }
        let held = value.available && value.borrow.is_none() && value.owner.is_some();
        Ok(held.then_some(value))
    }

    /// What a handle reads when the two ends borrow different places: a value of its type that
    /// neither end tells apart. Written through a `mut` handle, it would not show in the places,
    /// so what each place holds is forgotten.
    fn unknown_target(
        &mut self,
        join: &Join<'a>,
        places: [usize; 2],
        b: Value,
        exclusive: bool,
    ) -> Result<Value> {
        if exclusive {
            for depth in places {
                let owner = join.place(&self.proof.names, depth)?;
                if !forgettable(&self.proof.owners, owner, JOIN_DEPTH) {
                    return Err(Flaw::unexplained(SourceCheckError::Unsupported));
                }
                self.forget_contents(owner);
            }
        }
        let target = self.fresh_value(b.ty)?;
        Ok(Value {
            identity: target.identity,
            owner: target.owner,
            ..b
        })
    }

    /// Loans tied to the loan a handle holds: each must be one the branch point made, on a place
    /// the join keeps.
    fn tied_loans(&mut self, join: &mut Join<'a>, tied: &[LoanRef]) -> Result<Vec<LoanRef>> {
        self.charge(tied.len())?;
        for &loan in tied {
            if !join.made_before(loan) {
                return Err(Flaw::unexplained(SourceCheckError::Unsupported));
            }
            join.loaned[loan.owner] = true;
        }
        Ok(tied.to_vec())
    }

    fn lend_joined(&mut self, owner: usize, loan: Loan) -> Result<LoanRef> {
        self.charge(1)?;
        self.proof.loaned = true;
        let lent = &mut self.proof.owners[owner].lent;
        lent.push(loan);
        let index = u32::try_from(lent.len() - 1)
            .map_err(|_| Flaw::unexplained(SourceCheckError::Budget))?;
        Ok(LoanRef { owner, index })
    }

    /// Owners the locals did not reach at an end. One a branch made must not still owe its
    /// ending. One the branch point had that a local held at either end stands inside what the
    /// join made, and owes nothing of its own; no loan the join keeps may be on it. Any other is
    /// held by no local (a loop's iterable) and is in one state at both ends, what it holds
    /// forgotten if a branch changed it.
    fn join_unreached(&mut self, join: &mut Join<'a>) -> Result<()> {
        for side in 0..2 {
            let owners = &join.owners[side];
            self.charge(owners.len())?;
            let left = (join.before..owners.len())
                .find(|&owner| owners[owner].owed.live && !join.reached[side][owner]);
            if let Some(owner) = left {
                let mut made = join.made[side].iter();
                let name = made.find(|(_, value)| value.owner == Some(owner));
                let (name, ty) = (name.map(|(name, _)| *name), owners[owner].active);
                return Err(self.left_over_named(name, ty, "a branch of this `when` ends"));
            }
        }
        for owner in 0..join.before {
            if join.kept[owner] {
                continue;
            }
            let reached = join.reached[0][owner] || join.reached[1][owner];
            if !reached && self.untouched(join, owner) {
                continue;
            }
            let [x, y] = [&join.owners[0][owner], &join.owners[1][owner]];
            let reached = [join.reached[0][owner], join.reached[1][owner]];
            if reached[0] || reached[1] {
                if (!reached[0] && x.owed.live) || (!reached[1] && y.owed.live) {
                    return Err(self.left_over_named(
                        None,
                        join.owners[0][owner].active,
                        "a branch of this `when` ends",
                    ));
                }
                if join.loaned[owner] {
                    return Err(Flaw::unexplained(SourceCheckError::Unsupported));
                }
                self.proof.owners[owner].owed.live = false;
                continue;
            }
            let same = x.owed == y.owed && x.slots == y.slots && x.stored == y.stored;
            let original = &self.proof.owners[owner];
            let changed = !(same_contents(original, x) && same_contents(original, y));
            let forgettable = forgettable(&self.proof.owners, owner, JOIN_DEPTH)
                && forgettable(&join.owners[0], owner, JOIN_DEPTH)
                && forgettable(&join.owners[1], owner, JOIN_DEPTH);
            if !same || changed && !forgettable {
                if join.dropped.owner(owner) && !x.owed.live && !y.owed.live {
                    self.proof.owners[owner].owed.live = false;
                    continue;
                }
                return Err(Flaw::unexplained(SourceCheckError::Unsupported));
            }
            let (owed, slots, stored) = (y.owed.clone(), y.slots.clone(), y.stored);
            if changed {
                let active = self.proof.owners[owner].active;
                self.forget_contents(owner);
                self.proof.owners[owner].active = active;
            }
            let record = &self.proof.owners[owner];
            if record.owed != owed || record.slots != slots || record.stored != stored {
                let record = &mut self.proof.owners[owner];
                record.owed = owed;
                record.slots = slots;
                record.stored = stored;
            }
        }
        Ok(())
    }

    /// The owners of the branch point that only locals ended or moved at both ends reached, so
    /// that no local reaches them after the join. A handle's owner is the place it borrows,
    /// which is not the handle's own, unless it views memory.
    fn dropped_owners(
        &mut self,
        before: &ValidationState<'a>,
        ends: [&[(&'a str, Value)]; 2],
    ) -> Result<holding::Held> {
        let left = before
            .names
            .iter()
            .zip(ends[0].iter().zip(ends[1]))
            .filter(|((_, value), ((_, then), (_, otherwise)))| {
                value.available && !then.available && !otherwise.available
            })
            .map(|((_, value), _)| value);
        holding::Holding {
            owners: &before.owners,
            through: |loan| loan.raw,
        }
        .reach(left, &mut self.remaining)
    }

    /// Drop what the branches declared: locals bound inside them end with the statement.
    fn leave_scope(&mut self, frame: &JoinFrame<'a>) {
        self.proof.names.truncate(frame.before.names.len());
        self.proof
            .assignable
            .retain(|name| frame.assignable.contains(name));
    }
}

/// The two ends of a `when`, as each branch left them, read while the state after it is built
/// from the branch point.
struct Join<'a> {
    /// The locals declared before the `when`, at the end of the then-block and of the else-block.
    names: [Vec<(&'a str, Value)>; 2],
    /// The locals each block declared, for a message to name one it left over.
    made: [Vec<(&'a str, Value)>; 2],
    owners: [Vec<aggregates::SharedOwner>; 2],
    /// How many owners the branch point had, and how many loans each had.
    before: usize,
    lent: Vec<usize>,
    /// The branch point's next identity: a number made since means nothing after the join.
    identity: u32,
    /// How many locals are joined so far.
    done: usize,
    /// By end, the owners a local reached.
    reached: [Vec<bool>; 2],
    /// Owners of the branch point that hold one value at both ends.
    kept: Vec<bool>,
    /// Owners of the branch point a loan the join keeps is on.
    loaned: Vec<bool>,
    /// Owners of the branch point that no local reaches after the join (`dropped_owners`).
    dropped: holding::Held,
    /// The owner made for each pair of owners, one from each end, that hold one value.
    pairs: Vec<([usize; 2], usize)>,
}

impl Join<'_> {
    /// Whether the branch point made this loan.
    fn made_before(&self, loan: LoanRef) -> bool {
        loan.owner < self.before && (loan.index as usize) < self.lent[loan.owner]
    }

    /// Whether a value's identity means the same after the join: one the branch point had.
    fn reusable(&self, value: Value) -> bool {
        value
            .identity
            .is_none_or(|identity| identity < self.identity)
    }

    /// The owner the join gave the local at `depth`, the place a loan is on. A value holding a
    /// loan is declared after the place it borrows, so that local is joined already.
    fn place(&self, names: &[(&str, Value)], depth: usize) -> Result<usize> {
        let value = names
            .get(depth)
            .map(|(_, value)| *value)
            .filter(|value| depth < self.done && value.available && value.borrow.is_none());
        value
            .and_then(|value| value.owner)
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Unsupported))
    }
}

/// The name of a `mut` binding a branch made and left empty: a loan taken in the branch that
/// still holds the mark `empty_handle` set.
fn emptied_in_branch(
    before: &[aggregates::SharedOwner],
    end: &[aggregates::SharedOwner],
) -> Option<String> {
    end.iter().enumerate().find_map(|(index, owner)| {
        let kept = before.get(index).map_or(0, |owner| owner.lent.len());
        owner
            .lent
            .iter()
            .skip(kept)
            .find_map(|loan| loan.emptied.clone())
    })
}

/// Whether two values are one: the same number, owner and loan, both full or both empty.
fn same_value(a: Value, b: Value) -> bool {
    a.identity == b.identity
        && a.lower == b.lower
        && a.upper == b.upper
        && a.ty == b.ty
        && a.owner == b.owner
        && a.borrow == b.borrow
        && a.available == b.available
}

/// Whether two types are one, any two numbers counting as one.
fn same_kind(a: SourceType, b: SourceType) -> bool {
    a == b
        || matches!(
            (a, b),
            (SourceType::Integer { .. }, SourceType::Integer { .. })
        )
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

/// How deep a join follows values held inside values.
const JOIN_DEPTH: u32 = 16;

/// Whether what an owner holds can be forgotten without losing track of a value: nothing in it
/// was moved out, owes an ending of its own, or holds a loan that keeps a place borrowed.
fn forgettable(owners: &[aggregates::SharedOwner], owner: usize, depth: u32) -> bool {
    let Some(record) = owners.get(owner) else {
        return false;
    };
    record.owed.moved.is_empty()
        && record
            .children
            .iter()
            .all(|child| forgettable_value(owners, *child, depth))
}

fn forgettable_value(owners: &[aggregates::SharedOwner], value: Value, depth: u32) -> bool {
    value.borrow.is_none()
        && value.owner.is_none_or(|inner| {
            depth > 0
                && owners.get(inner).is_some_and(|inner| !inner.owed.live)
                && forgettable(owners, inner, depth - 1)
        })
}

/// The slots of an array that both ends hold, each with the two values held there. A slot only
/// one end holds is read as any value of its type after the join, so what it holds there must be
/// forgettable.
fn common_slots(
    ends: &[Vec<aggregates::SharedOwner>; 2],
    owner: usize,
) -> Option<Vec<(u32, Value, Value)>> {
    let [x, y] = [&ends[0][owner], &ends[1][owner]];
    let mut common = Vec::new();
    let (mut i, mut j) = (0, 0);
    loop {
        match (x.slots.get(i).copied(), y.slots.get(j).copied()) {
            (None, None) => return Some(common),
            (Some(a), Some(b)) if a == b => {
                common.push((a, *x.children.get(i)?, *y.children.get(j)?));
                i += 1;
                j += 1;
            }
            (Some(a), b) if b.is_none_or(|b| a < b) => {
                if !forgettable_value(&ends[0], *x.children.get(i)?, JOIN_DEPTH) {
                    return None;
                }
                i += 1;
            }
            _ => {
                if !forgettable_value(&ends[1], *y.children.get(j)?, JOIN_DEPTH) {
                    return None;
                }
                j += 1;
            }
        }
    }
}
