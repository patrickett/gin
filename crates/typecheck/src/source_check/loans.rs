//! Loans: what `v ref T := x` / `v mut T: x` mean while the handle `v` is read.
//!
//! A handle is a `Value` whose `borrow` names a `Loan` stored on the owner it borrows
//! (`Owner::lent`, so every snapshot of owners carries its loans). A loan has no end event: it
//! is live exactly while some available name, or a value inside one (a view's fields), still
//! holds its handle. A name holding a handle ends where it is last read (`liveness.rs`), on every
//! path from there, or where its block ends if that is sooner; a place lent `mut` then holds what
//! was written through the handle.
//!
//! Loans are whole-root: they cover the owner of the local a place starts at, whatever field or
//! range of it was named. A shared loan allows reads and further shared loans; an exclusive
//! loan allows nothing else. Moving, ending, writing or lending `mut` needs no loan at all.
//!
//! A call whose result borrows from an argument gives the result the loans of that argument
//! (inferred from the verified body: `borrowing_results.rs`).
//!
//! Nothing forgets a loan while its holder lives: a loop forgets what a local holds but keeps
//! the handles inside it, forgetting instead what a `mut` one may have written
//! (`forget_keeping_loans`); a pass of a loop must leave each local holding loans only of places
//! it held at the pass's head, which is what the code after the loop sees (`pass_kept_loans`);
//! and a record given a new owner, copied to be written or forgotten by a loop, stays lent with
//! the record it was (`carry_loans`).
use super::*;

/// What a loan was taken on, which decides whether a returned handle may leave the function.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LoanOrigin {
    /// A local, or a parameter taken by value: dies with the function.
    Local,
    /// A `ref`/`mut` parameter: the caller's place, which outlives the call.
    Param,
    /// An array known while compiling, in read-only memory: it outlives everything.
    Static,
}

#[derive(Debug, Clone)]
pub(super) struct Loan {
    pub(super) exclusive: bool,
    pub(super) origin: LoanOrigin,
    /// Position of the borrowed local in `proof.names` when the loan was taken. A value that
    /// holds the loan may be stored only in a local declared after it.
    pub(super) depth: usize,
    /// The name of the borrowed local, for messages.
    pub(super) source: String,
    /// The fields below the local that were borrowed (`x.a.b` is `["a", "b"]`; empty for all
    /// of `x`). Two places overlap when one path is a prefix of the other, so a loan on `x.a`
    /// does not block `x.b`.
    pub(super) path: Vec<String>,
    /// Loans that stay borrowed exactly while this one is: a result that borrows from several
    /// arguments holds one handle and ties the others to it.
    pub(super) tied: Vec<LoanRef>,
    /// The loan of memory viewed from an address: what the memory holds is the word of
    /// whoever made the view.
    pub(super) raw: bool,
    /// For such a view, the address it starts at and the address just past its end, when both
    /// could be worked out.
    pub(super) memory: Option<(Value, Value)>,
    /// The `mut` binding that holds this loan, while its value is moved out (`empty_handle`)
    /// and not yet put back (`refill_lent`). A binding holds a value whenever it ends, so a mark
    /// left when the function leaves, or when the branch that made the binding ends, is refused.
    pub(super) emptied: Option<String>,
    /// Whether a holder may hold something other than the place itself: a loan given to a call's
    /// result, joined from two places, or held by more than one holder. When such a loan ends,
    /// what its place holds is forgotten rather than given what the holder held.
    pub(super) opaque: bool,
    /// For a loan of a part of an array, its first element and the one past its last.
    pub(super) part: Option<(Value, Value)>,
}

/// A field given a place reached through a handle, which holds the handle's own loan: the place
/// tells two such fields apart.
#[derive(Debug, Clone)]
pub(super) struct Reborrow {
    loan: LoanRef,
    exclusive: bool,
    place: Vec<String>,
    part: Option<(Value, Value)>,
}

impl Loan {
    /// The loan of a value made where it is lent, `source`: it dies with the function.
    pub(super) fn temporary(source: &str) -> Self {
        Self {
            exclusive: false,
            origin: LoanOrigin::Local,
            depth: 0,
            source: source.to_owned(),
            path: Vec::new(),
            tied: Vec::new(),
            raw: false,
            memory: None,
            emptied: None,
            opaque: false,
            part: None,
        }
    }
}

/// Whether two field paths below one local name overlapping places.
fn overlaps(left: &[String], right: &[String]) -> bool {
    left.iter().zip(right).all(|(a, b)| a == b)
}

/// The loan a handle holds: the owner it is stored on and its position there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct LoanRef {
    pub(super) owner: usize,
    pub(super) index: u32,
}

/// The live loans on one owner, by kind.
#[derive(Default)]
struct Held {
    shared: Option<String>,
    exclusive: Option<String>,
}

impl<'a> Checker<'a> {
    pub(super) fn loan_of(&self, loan: LoanRef) -> Option<&Loan> {
        self.proof
            .owners
            .get(loan.owner)?
            .lent
            .get(loan.index as usize)
    }

    /// Whether some available name holds a handle for `target`, directly or inside a value.
    pub(super) fn loan_is_live(&mut self, target: LoanRef) -> Result<bool> {
        Ok(self.loan_is_named(target)? || self.loan_is_unnamed(target)?)
    }

    /// Whether some available name holds `target`.
    fn loan_is_named(&mut self, target: LoanRef) -> Result<bool> {
        self.charge(self.proof.names.len() + 1)?;
        let holders = self
            .proof
            .names
            .iter()
            .filter(|(_, value)| value.available)
            .map(|(_, value)| *value)
            .collect();
        self.is_held(target, holders)
    }

    /// Whether a value of the expression being checked holds `target` before any name does.
    fn loan_is_unnamed(&mut self, target: LoanRef) -> Result<bool> {
        if self.proof.unnamed.is_empty() {
            return Ok(false);
        }
        self.charge(self.proof.unnamed.len())?;
        self.is_held(target, self.proof.unnamed.clone())
    }

    fn is_held(&mut self, target: LoanRef, mut pending: Vec<Value>) -> Result<bool> {
        let mut seen: Vec<usize> = Vec::new();
        let mut held: Vec<LoanRef> = Vec::new();
        while let Some(value) = pending.pop() {
            self.charge(1)?;
            if value.borrow == Some(target) {
                return Ok(true);
            }
            if let Some(handle) = value.borrow
                && !held.contains(&handle)
            {
                held.push(handle);
            }
            // A handle's owner is the source's own, which holds no handles of its own kind.
            if value.borrow.is_some() {
                continue;
            }
            let Some(owner) = value.owner else {
                continue;
            };
            if seen.contains(&owner) {
                continue;
            }
            seen.push(owner);
            self.charge(self.proof.owners[owner].children.len())?;
            pending.extend(self.proof.owners[owner].children.iter().copied());
        }
        // A loan tied to a held one is held with it.
        while let Some(handle) = held.pop() {
            self.charge(1)?;
            let tied = self.loan_of(handle).map(|loan| loan.tied.clone());
            for next in tied.unwrap_or_default() {
                if next == target {
                    return Ok(true);
                }
                if !held.contains(&next) {
                    held.push(next);
                }
            }
        }
        Ok(false)
    }

    /// A view of memory from `start` up to `end` is being made. Every other view made from an
    /// address that is still held must be proved to lie wholly before or after it, unless both
    /// only read. `memory` is `None` when the ends of the new view could not be worked out.
    /// Whether `left operator right` is proved. Only running out of budget is an error: any
    /// other failure is a claim not shown, and leaves nothing behind for the message.
    fn proved(&mut self, operator: BinaryOperator, left: Value, right: Value) -> Result<bool> {
        let culprit = self.culprit;
        match self.compare(operator, left, right) {
            Ok(()) => Ok(true),
            Err(SourceCheckError::Budget) => Err(SourceCheckError::Budget),
            Err(_) => {
                self.culprit = culprit;
                Ok(false)
            }
        }
    }

    /// Whether two parts of one array are proved to share no element.
    fn parts_apart(
        &mut self,
        left: Option<(Value, Value)>,
        right: Option<(Value, Value)>,
    ) -> Result<bool> {
        let (Some((start, end)), Some((other_start, other_end))) = (left, right) else {
            return Ok(false);
        };
        Ok(self.proved(BinaryOperator::LessOrEqual, end, other_start)?
            || self.proved(BinaryOperator::LessOrEqual, other_end, start)?)
    }

    /// The values the expression being checked has made so far, after the first `outer`, which
    /// belong to the expressions around it.
    pub(super) fn hold_unnamed(&mut self, outer: usize, values: &[Value]) -> Result<()> {
        self.proof.part = None;
        self.proof.unnamed.truncate(outer);
        if self.proof.loaned && !values.is_empty() {
            self.charge(values.len())?;
            let holders = values.iter().filter(|value| Self::may_hold(value));
            self.proof.unnamed.extend(holders);
        }
        Ok(())
    }

    /// A field is given `expression`, reached through the handle that holds `loan`: refused when
    /// another value of the same expression was given an overlapping place through it.
    fn reborrow_guard(
        &mut self,
        expression: &'a Expression,
        loan: LoanRef,
        exclusive: bool,
        part: Option<(Value, Value)>,
    ) -> Result<()> {
        let mut root = expression;
        while let Expr::Group(inner) = &root.value {
            root = inner;
        }
        while let Expr::Select(select) = &root.value {
            root = &select.base;
            while let Expr::Group(inner) = &root.value {
                root = inner;
            }
        }
        let mut place = sums::place_fields(root);
        while let Expr::Member { base, .. } = &root.value {
            root = base;
        }
        if let Expr::Name(name) = &root.value {
            place.insert(0, name.to_string());
        }
        for reborrow in std::mem::take(&mut self.proof.reborrows) {
            self.charge(1)?;
            if !self.loan_is_unnamed(reborrow.loan)? {
                continue;
            }
            if reborrow.loan == loan
                && (exclusive || reborrow.exclusive)
                && overlaps(&reborrow.place, &place)
                && !(reborrow.place == place && self.parts_apart(reborrow.part, part)?)
            {
                let source = self.text_of(expression.span_id).unwrap_or_default();
                let detail =
                    format!("`{source}` is already borrowed `mut`; a second borrow would overlap");
                return Err(self.explain(SourceCheckError::BorrowConflict, detail));
            }
            self.proof.reborrows.push(reborrow);
        }
        self.proof.reborrows.push(Reborrow {
            loan,
            exclusive,
            place,
            part,
        });
        Ok(())
    }

    /// A call starts: its arguments are its own now, and what it writes through them conflicts
    /// only with what the expression around it still holds.
    pub(super) fn give_arguments(
        &mut self,
        expressions: &[(&'a Expression, SourceType)],
        passing: &[calls::Passing],
        actual: &[Value],
    ) -> Result<()> {
        if !self.proof.unnamed.is_empty() {
            let given = actual.iter().filter(|value| Self::may_hold(value)).count();
            let kept = self.proof.unnamed.len().saturating_sub(given);
            self.proof.unnamed.truncate(kept);
        }
        self.arguments_apart(expressions, passing, actual)
    }

    fn may_hold(value: &Value) -> bool {
        value.owner.is_some() || value.borrow.is_some()
    }

    /// A place a call is lent may not overlap a loan another of its arguments already holds,
    /// unless both only read. Two places are compared as written (`check_call_borrows`).
    fn arguments_apart(
        &mut self,
        expressions: &[(&'a Expression, SourceType)],
        passing: &[calls::Passing],
        actual: &[Value],
    ) -> Result<()> {
        if !self.proof.loaned || expressions.len() < 2 {
            return Ok(());
        }
        let mut places = Vec::with_capacity(expressions.len());
        for (argument, _) in expressions {
            places.push(self.is_lent_place(argument)?);
        }
        for (index, (argument, _)) in expressions.iter().enumerate() {
            if !places[index] || !passing[index].borrows() {
                continue;
            }
            let mut root = *argument;
            loop {
                match &root.value {
                    Expr::Member { base, .. } => root = base,
                    Expr::Select(select) => root = &select.base,
                    Expr::Group(inner) => root = inner,
                    _ => break,
                }
            }
            let Expr::Name(name) = &root.value else {
                continue;
            };
            let Some(position) = self.local_position(name)? else {
                continue;
            };
            let local = self.proof.names[position].1;
            let path = match (&argument.value, local.borrow) {
                (Expr::Name(_) | Expr::Member { .. }, None) => sums::place_fields(argument),
                _ => Vec::new(),
            };
            for (other, value) in actual.iter().enumerate() {
                if other == index || places[other] {
                    continue;
                }
                for handle in self.handles_in(*value)? {
                    let Some(loan) = self.loan_of(handle) else {
                        continue;
                    };
                    if Some(handle.owner) == local.owner
                        && !loan.raw
                        && (loan.exclusive || passing[index] == calls::Passing::Mut)
                        && overlaps(&loan.path, &path)
                    {
                        let detail = format!(
                            "`{name}` is lent to this call while another argument holds a borrow of it"
                        );
                        return Err(self.explain(SourceCheckError::BorrowConflict, detail));
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn views_apart(
        &mut self,
        made: LoanRef,
        exclusive: bool,
        memory: Option<(Value, Value)>,
    ) -> Result<()> {
        for owner in 0..self.proof.owners.len() {
            for index in 0..self.proof.owners[owner].lent.len() {
                self.charge(1)?;
                let target = LoanRef {
                    owner,
                    index: index as u32,
                };
                let other = self.proof.owners[owner].lent[index].clone();
                if target == made || !other.raw || !(exclusive || other.exclusive) {
                    continue;
                }
                if !self.loan_is_live(target)? {
                    continue;
                }
                let apart = match (memory, other.memory) {
                    (Some((start, end)), Some((other_start, other_end))) => {
                        self.proved(BinaryOperator::LessOrEqual, end, other_start)?
                            || self.proved(BinaryOperator::LessOrEqual, other_end, start)?
                    }
                    _ => false,
                };
                if !apart {
                    let detail = "cannot prove this view and another view that is still held are apart: one must end at or before the address the other starts at, unless both are `ref`".to_owned();
                    return Err(self.explain(SourceCheckError::BorrowConflict, detail));
                }
            }
        }
        Ok(())
    }

    /// The live loans on `owner` that overlap the place at `path` below it.
    fn held_at(&mut self, owner: usize, path: &[String]) -> Result<Held> {
        let count = self.proof.owners[owner].lent.len();
        let mut held = Held::default();
        for index in 0..count {
            let target = LoanRef {
                owner,
                index: index as u32,
            };
            let loan = self.proof.owners[owner].lent[index].clone();
            // A view made from an address holds nothing: the address is a number, still read
            // and viewed again while the view lives.
            if loan.raw || !overlaps(&loan.path, path) {
                continue;
            }
            let slot = if loan.exclusive {
                &held.exclusive
            } else {
                &held.shared
            };
            if slot.is_some() {
                continue;
            }
            if !self.loan_is_named(target)? {
                if !self.loan_is_unnamed(target)? {
                    continue;
                }
                if loan.path == path && self.parts_apart(loan.part, self.proof.part)? {
                    continue;
                }
            }
            if loan.exclusive {
                held.exclusive = Some(loan.source);
            } else {
                held.shared = Some(loan.source);
            }
        }
        Ok(held)
    }

    /// Reading `value` (a local, by name): refused while an exclusive loan on it is live,
    /// unless `value` is that very handle.
    pub(super) fn read_guard(&mut self, value: Value) -> Result<()> {
        self.read_guard_at(value, &[])
    }

    /// [`Self::read_guard`] for the place at `path` below the local.
    pub(super) fn read_guard_at(&mut self, value: Value, path: &[String]) -> Result<()> {
        let Some(owner) = value.owner else {
            return Ok(());
        };
        if value.borrow.is_some() || self.proof.owners[owner].lent.is_empty() {
            return Ok(());
        }
        let held = self.held_at(owner, path)?;
        if let Some(source) = held.exclusive {
            let detail = format!("`{source}` is read while a `mut` borrow of it is still held");
            return Err(self.explain(SourceCheckError::BorrowConflict, detail));
        }
        Ok(())
    }

    /// Moving or ending the local `name`: refused while any loan on it is live.
    pub(super) fn move_guard(&mut self, value: Value, name: &str) -> Result<()> {
        let Some(owner) = value.owner else {
            return Ok(());
        };
        if value.borrow.is_some() || self.proof.owners[owner].lent.is_empty() {
            return Ok(());
        }
        let held = self.held_at(owner, &[])?;
        if held.exclusive.is_some() || held.shared.is_some() {
            let detail = format!("`{name}` cannot be moved or ended while it is borrowed");
            return Err(self.explain(SourceCheckError::BorrowConflict, detail));
        }
        Ok(())
    }

    /// Lending the local `name` (whole or in part), shared or exclusive.
    pub(super) fn lend_guard(
        &mut self,
        value: Value,
        name: &str,
        exclusive: bool,
        path: &[String],
    ) -> Result<()> {
        if let Some(handle) = value.borrow {
            // A reborrow through a handle: a shared handle cannot be lent out exclusively.
            if exclusive && self.loan_of(handle).is_some_and(|loan| !loan.exclusive) {
                let detail = format!("`{name}` is a shared borrow and cannot be lent `mut`");
                return Err(self.explain(SourceCheckError::BorrowConflict, detail));
            }
            return Ok(());
        }
        let Some(owner) = value.owner else {
            return Ok(());
        };
        if self.proof.owners[owner].lent.is_empty() {
            return Ok(());
        }
        let held = self.held_at(owner, path)?;
        if held.exclusive.is_some() {
            let detail =
                format!("`{name}` is already borrowed `mut`; a second borrow would overlap");
            return Err(self.explain(SourceCheckError::BorrowConflict, detail));
        }
        if exclusive && held.shared.is_some() {
            let detail =
                format!("`{name}` is borrowed by a live `ref`; a `mut` borrow would overlap");
            return Err(self.explain(SourceCheckError::BorrowConflict, detail));
        }
        Ok(())
    }

    /// Writing into the local `root`: only through a `mut` handle, and never while a loan on
    /// it is live.
    pub(super) fn write_guard(&mut self, root: &str, index: usize, path: &[String]) -> Result<()> {
        let value = self.proof.names[index].1;
        self.ref_field_guard(root, value.ty, path)?;
        if let Some(handle) = value.borrow {
            if self.loan_of(handle).is_some_and(|loan| !loan.exclusive) {
                let detail = format!("`{root}` is a `ref` borrow and cannot be written through");
                return Err(self.explain(SourceCheckError::Immutable, detail));
            }
            return Ok(());
        }
        let Some(owner) = value.owner else {
            return Ok(());
        };
        if self.proof.owners[owner].lent.is_empty() {
            return Ok(());
        }
        let held = self.held_at(owner, path)?;
        if held.exclusive.is_some() || held.shared.is_some() {
            let detail = format!("`{root}` is changed while a borrow of it is still held");
            return Err(self.explain(SourceCheckError::BorrowConflict, detail));
        }
        Ok(())
    }

    /// Writing through a `ref` field of a view is refused, at any depth of the path.
    fn ref_field_guard(&mut self, root: &str, mut ty: SourceType, path: &[String]) -> Result<()> {
        for name in path {
            let SourceType::Aggregate { id } = ty else {
                return Ok(());
            };
            let Some(layout) = self
                .module
                .instances
                .get(id as usize)
                .and_then(|instance| self.module.layouts.get(instance.schema()))
            else {
                return Ok(());
            };
            let Some(field) = layout
                .schema
                .fields
                .iter()
                .find(|field| field.name == *name)
            else {
                return Ok(());
            };
            // A field that sets the length of an array is fixed once the record is built.
            let position = layout
                .schema
                .fields
                .iter()
                .position(|other| other.name == *name);
            if position.is_some_and(|position| {
                layout
                    .schema
                    .fields
                    .iter()
                    .any(|other| other.length == Some(position as u32))
            }) {
                let detail =
                    format!("`{root}.{name}` sets the length of an array and cannot be assigned");
                return Err(self.explain(SourceCheckError::Immutable, detail));
            }
            if field.borrow == Some(BorrowKind::Shared) {
                let detail =
                    format!("`{root}.{name}` is a `ref` borrow and cannot be written through");
                return Err(self.explain(SourceCheckError::Immutable, detail));
            }
            ty = field.ty;
        }
        Ok(())
    }

    /// A place given where its declared type is a borrow: lend the place and keep the loan in
    /// the handle. Integer roots have no owner to lend and stay call-scoped copies.
    pub(super) fn borrow_handle(
        &mut self,
        expression: &'a Expression,
        exclusive: bool,
    ) -> Result<Value> {
        if let Expr::Select(select) = &expression.value
            && select.length.is_some()
        {
            return self.slice_handle(expression, select, exclusive);
        }
        if let Expr::Select(select) = &expression.value {
            return self.element_handle(expression, select, exclusive);
        }
        let mut root = expression;
        while let Expr::Member { base, .. } = &root.value {
            root = base;
        }
        let Expr::Name(name) = &root.value else {
            return Err(SourceCheckError::Unsupported);
        };
        let name: &str = name;
        if self.is_static(expression)? {
            return self.static_handle(expression, None, exclusive);
        }
        let index = self
            .local_position(name)?
            .ok_or(SourceCheckError::UnknownName)?;
        // Conflicts first (`borrow_place` also refuses `mut` of a shared place).
        let lent = self.borrow_place(expression, exclusive)?;
        let before = self.proof.names[index].1;
        if let Some(handle) = before.borrow {
            // Reborrow: the new handle holds the same loan.
            return Ok(Value {
                borrow: Some(handle),
                ..lent
            });
        }
        if before.owner.is_none() {
            return Ok(lent);
        }
        if lent.borrow.is_some() {
            // A field that is itself a handle (a view's own borrow): lend through it.
            return Ok(lent);
        }
        // A borrowed parameter's place stays the caller's when a `mut` loan forgets what it held.
        let parameter = before
            .owner
            .is_some_and(|owner| self.proof.owners[owner].passing.borrows());
        if exclusive {
            // A linear record is shared with its handle, so writes through the handle land in
            // the source. A number, or a record that is copied on write, is not: forget what
            // is known of it, since the handle may change it.
            let place = if std::ptr::eq(root, expression) {
                self.proof.names[index].1
            } else {
                self.project_place(expression)?
            };
            let shared = place
                .owner
                .is_some_and(|owner| !self.proof.owners[owner].unrestricted);
            if !shared {
                self.havoc_place(expression)?;
            }
        }
        let root_value = self.proof.names[index].1;
        let owner = root_value.owner.ok_or(SourceCheckError::Type)?;
        let value = if std::ptr::eq(root, expression) {
            root_value
        } else {
            self.project_place(expression)?
        };
        let origin = if parameter || self.proof.owners[owner].passing.borrows() {
            LoanOrigin::Param
        } else {
            LoanOrigin::Local
        };
        self.charge(1)?;
        self.proof.loaned = true;
        let position = self.proof.owners[owner].lent.len();
        self.proof.owners[owner].lent.push(Loan {
            exclusive,
            origin,
            depth: index,
            source: name.to_owned(),
            path: sums::place_fields(expression),
            tied: Vec::new(),
            raw: false,
            memory: None,
            emptied: None,
            opaque: false,
            part: self.proof.part,
        });
        Ok(Value {
            borrow: Some(LoanRef {
                owner,
                index: position as u32,
            }),
            ..value
        })
    }

    /// The loans held by `value`, itself or inside it.
    pub(super) fn handles_in(&mut self, value: Value) -> Result<Vec<LoanRef>> {
        let mut found = Vec::new();
        let mut pending = vec![value];
        let mut seen: Vec<usize> = Vec::new();
        while let Some(next) = pending.pop() {
            self.charge(1)?;
            if let Some(handle) = next.borrow {
                found.push(handle);
                continue;
            }
            let Some(owner) = next.owner else {
                continue;
            };
            if seen.contains(&owner) {
                continue;
            }
            seen.push(owner);
            self.charge(self.proof.owners[owner].children.len())?;
            pending.extend(self.proof.owners[owner].children.iter().copied());
        }
        let mut next = 0;
        while next < found.len() {
            self.charge(1)?;
            let tied = self
                .loan_of(found[next])
                .map(|loan| loan.tied.clone())
                .unwrap_or_default();
            for handle in tied {
                if !found.contains(&handle) {
                    found.push(handle);
                }
            }
            next += 1;
        }
        Ok(found)
    }

    /// A value leaves the function: it may not hold a loan on something the function owns.
    pub(super) fn return_guard(&mut self, value: Value) -> Result<()> {
        // A number read through a handle is a copy of the number, unless the result lends it.
        if !self.proof.loaned
            || (matches!(value.ty, SourceType::Integer { .. })
                && self.proof.result_borrow.is_none())
        {
            return Ok(());
        }
        // A view made from an address lends memory, not the local the address was in, so the
        // caller may be given it. Not where the function was lent something: the address may be a
        // copy of one that belongs to the lender, which would not stay borrowed.
        let lent = self
            .proof
            .parameter_passing
            .iter()
            .any(|passing| passing.borrows());
        for handle in self.handles_in(value)? {
            if let Some(loan) = self.loan_of(handle).cloned()
                && loan.origin == LoanOrigin::Local
            {
                if loan.raw && !lent {
                    continue;
                }
                let detail = format!(
                    "the returned value borrows local `{}`, which does not outlive it",
                    loan.source
                );
                return Err(self.explain(SourceCheckError::BorrowEscape, detail));
            }
            // A loan on a `ref`/`mut` parameter is legal to return: callers keep the argument
            // it came from borrowed while the result is live.
            if let Some(loan) = self.loan_of(handle).cloned() {
                self.note_result_source(handle, loan.exclusive)?;
            }
        }
        Ok(())
    }

    /// `place :: value` stores `value` where it must not outlive what it borrows: only into a
    /// local declared after the borrowed one, never into a parameter's place.
    pub(super) fn store_guard(&mut self, place: &'a Expression, value: Value) -> Result<()> {
        if !self.proof.loaned || matches!(value.ty, SourceType::Integer { .. }) {
            return Ok(());
        }
        let handles = self.handles_in(value)?;
        if handles.is_empty() {
            return Ok(());
        }
        let (root, _) = assign::split_place(place).ok_or(SourceCheckError::Malformed)?;
        let target = self
            .local_position(root)?
            .ok_or(SourceCheckError::UnknownName)?;
        let parameters = self.proof.parameter_passing.len();
        for handle in handles {
            let Some(loan) = self.loan_of(handle).cloned() else {
                continue;
            };
            if loan.origin != LoanOrigin::Static && (target < parameters || target < loan.depth) {
                let detail = format!(
                    "storing a borrow of `{}` in `{root}` would keep it borrowed after `{}` ends",
                    loan.source, loan.source
                );
                return Err(self.explain(SourceCheckError::BorrowEscape, detail));
            }
        }
        Ok(())
    }

    /// A local that is a handle, read as a value. A number is copied; a record that may be
    /// copied is copied; anything else cannot be moved out of a borrow.
    pub(super) fn handle_read(&mut self, value: Value) -> Result<Value> {
        let copy = Value {
            borrow: None,
            ..value
        };
        match value.owner {
            Some(owner) if !self.proof.owners[owner].unrestricted => {
                Err(SourceCheckError::MoveOutOfBorrow)
            }
            _ => Ok(copy),
        }
    }

    /// Whether `expression` is an array known while compiling: a constant of a module, or a text.
    /// A local costs nothing here.
    pub(super) fn is_static(&mut self, expression: &'a Expression) -> Result<bool> {
        match &expression.value {
            Expr::Group(inner) => self.is_static(inner),
            _ if extents::is_text(expression) => Ok(true),
            Expr::Name(_) => {
                let Some(constant) = self.nonlocal_name(expression)? else {
                    return Ok(false);
                };
                let Some(function) = self.call_target(constant)? else {
                    return Ok(false);
                };
                let interface = self.function_interface(function)?;
                Ok(interface.parameters.is_empty()
                    && interface.result_borrow.is_none()
                    && matches!(interface.signature.result, SourceType::Array { .. }))
            }
            _ => Ok(false),
        }
    }

    /// An array known while compiling, lent `ref` from the read-only memory it is kept in. A text
    /// is the array `expected`, as long as it is.
    pub(super) fn static_handle(
        &mut self,
        expression: &'a Expression,
        expected: Option<SourceType>,
        exclusive: bool,
    ) -> Result<Value> {
        let mut written = expression;
        while let Expr::Group(inner) = &written.value {
            self.group_syntax(written, inner)?;
            written = inner;
        }
        let source = self.text_of(written.span_id).unwrap_or_default();
        if exclusive && extents::is_text(written) {
            let detail = "a text literal is a value, not a place, so there is nothing to lend `mut`: bind it to a name first".to_owned();
            return Err(self.explain(SourceCheckError::Type, detail));
        }
        if exclusive {
            let detail = format!(
                "`{source}` is known while compiling and never changes, so it cannot be lent `mut`: bind it to a name with `:` first"
            );
            return Err(self.explain(SourceCheckError::Immutable, detail));
        }
        let array = match written.value {
            _ if extents::is_text(written) => {
                let expected = self.text_type(written, expected)?;
                self.text_elements(written, expected)?
            }
            _ => self.bare_value(written, None)?,
        };
        let owner = array.owner.ok_or(SourceCheckError::Type)?;
        self.charge(1)?;
        self.proof.loaned = true;
        let index = self.proof.owners[owner].lent.len() as u32;
        self.proof.owners[owner].live = false;
        self.proof.owners[owner].passing = calls::Passing::Ref;
        self.proof.owners[owner].lent.push(Loan {
            origin: LoanOrigin::Static,
            ..Loan::temporary(source)
        });
        Ok(Value {
            borrow: Some(LoanRef { owner, index }),
            ..array
        })
    }

    /// The handle a `ref` (`exclusive` false) or `mut` field of a borrowing record is given: a
    /// handle already held in a local (moved in; a `mut` handle's name is gone afterwards), or a
    /// loan of a place, a part of an array or one element of it. Anything else holds a value,
    /// not a borrow.
    pub(super) fn field_handle(
        &mut self,
        expression: &'a Expression,
        expected: Option<SourceType>,
        exclusive: bool,
    ) -> Result<Value> {
        self.charge(2)?;
        self.span(expression.span_id)?;
        let kind = if exclusive { "`mut`" } else { "`ref`" };
        match &expression.value {
            Expr::Group(inner) => {
                self.group_syntax(expression, inner)?;
                self.field_handle(inner, expected, exclusive)
            }
            _ if self.is_static(expression)? => self.static_handle(expression, expected, exclusive),
            Expr::Name(name) => {
                self.token(expression.span_id, name)?;
                let index = self
                    .local_position(name)?
                    .ok_or(SourceCheckError::UnknownName)?;
                let value = self.proof.names[index].1;
                let Some(handle) = value.borrow else {
                    return self.field_loan(expression, exclusive);
                };
                if !value.available {
                    return Err(SourceCheckError::UseAfterMove);
                }
                let held = self.loan_of(handle).is_some_and(|loan| loan.exclusive);
                if exclusive && !held {
                    let detail =
                        format!("`{name}` is a shared borrow; a {kind} field needs a `mut` one");
                    return Err(self.explain(SourceCheckError::Type, detail));
                }
                self.reborrow_guard(expression, handle, exclusive, None)?;
                if held {
                    // An exclusive handle moves; it is not copied.
                    self.proof.names[index].1.available = false;
                    if !exclusive {
                        self.downgrade(handle);
                    }
                }
                Ok(value)
            }
            Expr::Member { .. } | Expr::Select(_) => self.field_loan(expression, exclusive),
            _ => {
                let detail = format!("a {kind} field holds a borrow, not a value");
                Err(self.explain(SourceCheckError::Type, detail))
            }
        }
    }

    fn field_loan(&mut self, expression: &'a Expression, exclusive: bool) -> Result<Value> {
        if exclusive {
            self.lent_writable(expression)?;
            self.lendable_mut(expression)?;
        }
        self.proof.lent_part = None;
        let value = self.borrow_handle(expression, exclusive)?;
        let part = self.proof.lent_part.take();
        // A bare number has no owner to lend.
        let handle = value.borrow.ok_or(SourceCheckError::Unsupported)?;
        self.reborrow_guard(expression, handle, exclusive, part)?;
        Ok(value)
    }

    /// Forget what a loop may have changed in what `value` holds, as `forget_contents` does, but
    /// keep every loan held inside it, at any depth: a handle stays the handle it was, and what
    /// may have been written through a `mut` one is forgotten in turn, in the place itself when
    /// the handle shares it (a linear record or memory) and in the handle when it holds a copy (a
    /// number or an `#unrestricted` record), which the place is given back when the loan ends.
    /// Whether `value` holds a loan inside it; one held in an array or a union is unsupported.
    pub(super) fn forget_keeping_loans(&mut self, value: Value) -> Result<bool> {
        let value = Value {
            borrow: None,
            ..value
        };
        if self.handles_in(value)?.is_empty() {
            return Ok(false);
        }
        let mut pending = vec![value];
        let mut seen: Vec<usize> = Vec::new();
        while let Some(next) = pending.pop() {
            self.charge(1)?;
            let Some(owner) = next.owner else {
                continue;
            };
            if seen.contains(&owner) {
                continue;
            }
            seen.push(owner);
            if self.handles_in(next)?.is_empty() {
                self.forget_contents(owner);
                continue;
            }
            let record = &self.proof.owners[owner];
            // TODO(loans-across-loop): keep the loans an array or a union holds across a loop as a
            // record's are kept, instead of refusing them as unsupported.
            let SourceType::Aggregate { id } = next.ty else {
                return Err(SourceCheckError::Unsupported);
            };
            if record.active.is_some() || !record.moved.is_empty() {
                return Err(SourceCheckError::Unsupported);
            }
            self.materialize_children(next)?;
            let declared = self.instance_fields(id)?;
            let mut children = self.proof.owners[owner].children.clone();
            if declared.len() != children.len() {
                return Err(SourceCheckError::Unsupported);
            }
            self.charge(children.len())?;
            for (child, ty) in children.iter_mut().zip(declared) {
                if let Some(handle) = child.borrow {
                    let Some(loan) = self.loan_of(handle) else {
                        continue;
                    };
                    if !loan.exclusive {
                        continue;
                    }
                    let shared = child
                        .owner
                        .is_some_and(|inner| !self.proof.owners[inner].unrestricted);
                    if loan.raw || shared {
                        pending.push(Value {
                            borrow: None,
                            ..*child
                        });
                    } else {
                        *child = Value {
                            borrow: Some(handle),
                            ..self.unknown_value(child.ty)?
                        };
                    }
                    continue;
                }
                match child.owner {
                    None if matches!(child.ty, SourceType::Integer { .. }) => {
                        *child = self.unknown_value(ty)?;
                    }
                    None => {}
                    Some(_) if !self.handles_in(*child)?.is_empty() => pending.push(*child),
                    Some(inner) if self.proof.owners[inner].unrestricted => {
                        *child = self.unknown_value(ty)?;
                    }
                    Some(inner) => self.forget_contents(inner),
                }
            }
            self.field_requirements(id, &mut children, true)?;
            self.proof.owners[owner].children = children;
        }
        Ok(true)
    }

    /// The loans each of the first `count` locals holds, itself or inside it: at the head of a
    /// loop pass, what the state after the loop says each of them holds.
    pub(super) fn loans_by_local(&mut self, count: usize) -> Result<Vec<Vec<LoanRef>>> {
        let mut held = Vec::with_capacity(count);
        for index in 0..count {
            let value = self.proof.names[index].1;
            held.push(if value.available {
                self.handles_in(value)?
            } else {
                Vec::new()
            });
        }
        Ok(held)
    }

    /// At the end of a loop pass, each local declared before the loop holds loans only of places
    /// it held loans of, as strong, at the head (`head`, by position): the state after the loop
    /// is the head's, which would not keep any other place lent.
    pub(super) fn pass_kept_loans(&mut self, head: &[Vec<LoanRef>]) -> Result<()> {
        for (index, before) in head.iter().enumerate() {
            let (name, value) = self.proof.names[index];
            if !value.available {
                continue;
            }
            for handle in self.handles_in(value)? {
                self.charge(before.len() + 1)?;
                if before.contains(&handle) {
                    continue;
                }
                let Some(loan) = self.loan_of(handle).cloned() else {
                    continue;
                };
                let covered = before.iter().any(|held| {
                    self.loan_of(*held).is_some_and(|held| {
                        held.depth == loan.depth
                            && held.source == loan.source
                            && held.raw == loan.raw
                            && (held.exclusive || !loan.exclusive)
                            && loan.path.starts_with(&held.path)
                    })
                });
                if !covered {
                    let detail = format!(
                        "a pass of this loop leaves `{name}` holding a borrow of `{}` that it did not hold when the pass began, which the code after the loop would not see: a local declared before a loop must hold the same borrows after every pass",
                        loan.source
                    );
                    return Err(self.explain(SourceCheckError::BorrowConflict, detail));
                }
            }
        }
        Ok(())
    }

    /// A local's record given a new owner, `from` to `to`, copied to be written or forgotten by a
    /// loop, stays lent for as long as the record it was: each loan still held on `from` is lent
    /// again on `to`, tied to the loan its holder holds.
    pub(super) fn carry_loans(&mut self, from: usize, to: usize) -> Result<()> {
        let count = self.proof.owners[from].lent.len();
        for index in 0..count {
            let held = LoanRef {
                owner: from,
                index: u32::try_from(index).map_err(|_| SourceCheckError::Budget)?,
            };
            if !self.loan_is_live(held)? {
                continue;
            }
            let loan = Loan {
                tied: Vec::new(),
                ..self.proof.owners[from].lent[index].clone()
            };
            let lent = &mut self.proof.owners[to].lent;
            lent.push(loan);
            let carried = LoanRef {
                owner: to,
                index: u32::try_from(lent.len() - 1).map_err(|_| SourceCheckError::Budget)?,
            };
            self.proof.owners[from].lent[index].tied.push(carried);
        }
        Ok(())
    }

    /// A value of `ty` nothing is known of: a number anywhere in its declared range.
    fn unknown_value(&mut self, ty: SourceType) -> Result<Value> {
        let mut value = self.fresh_value(ty)?;
        if let SourceType::Integer { lower, upper } = ty {
            value.integer_domain = Some((lower, upper));
        }
        Ok(value)
    }

    fn downgrade(&mut self, handle: LoanRef) {
        if let Some(loan) = self
            .proof
            .owners
            .get_mut(handle.owner)
            .and_then(|owner| owner.lent.get_mut(handle.index as usize))
        {
            loan.exclusive = false;
        }
    }
}
