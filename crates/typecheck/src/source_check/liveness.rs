//! Last uses: a loan ends where the last local holding it is last read, on every path from there,
//! not where the local's block ends.
//!
//! What each statement of a body may still read is worked out from the text alone, once for every
//! world of the body, backwards from its end (`Liveness`). A statement reads every name written in
//! it; a binding, or a value taken apart, declares names that no statement before it reads; a
//! `return` reads nothing after it; and both blocks of a `when` go on to what follows the `when`.
//! A block inside an expression, such as a loop's body or an arm of a case, may run again or be
//! left from anywhere in it, so it goes on to every name its statement reads as well as to what
//! follows the statement.
//!
//! Before each statement, where a branch of a `when` ends, and where a block inside an expression
//! ends, a local that holds a loan, owes no ending of its own, and is read by nothing from there on
//! ends (`retire`): its loans end with it, and the places they are on may be read, lent, moved or
//! ended again. A place lent `mut` holds what the local left in it, the local's own value when the
//! local was the place itself; a place lent to a call's result, or through a loan that another
//! holder shared, holds a value of its type nothing is known of. A `mut` binding moved out of and
//! not filled again is refused where it ends, since it must hold a value wherever it ends.
use super::*;
use loans::{Loan, LoanRef};
use std::collections::HashMap;

/// The names read at or after the statements of one body, worked out once for all its worlds.
#[derive(Default)]
pub(super) struct Liveness<'a> {
    body: Option<&'a Expression>,
    worked_out: bool,
    /// By statement: the names it, or a statement after it, may read. Sorted.
    before: HashMap<*const Spanned<Statement>, Rc<[&'a str]>>,
    /// By block: the names a statement after it may read. Sorted.
    after: HashMap<*const Block, Rc<[&'a str]>>,
}

impl<'a> Liveness<'a> {
    /// The body whose statements are asked about from here on.
    pub(super) fn prepare(&mut self, body: &'a Expression) {
        if self.body.is_some_and(|known| std::ptr::eq(known, body)) {
            return;
        }
        self.body = Some(body);
        self.worked_out = false;
    }

    /// The names read in the expression at `place` of the body.
    pub(super) fn read_at(&self, place: SpanId) -> Option<Vec<&'a str>> {
        let mut pending = vec![Part::Expression(self.body?)];
        while let Some(part) = pending.pop() {
            match part {
                Part::Expression(expression) if expression.span_id == place => {
                    return Some(names_in(expression));
                }
                Part::Expression(expression) => parts(expression, &mut pending),
                Part::Block(block) => {
                    for statement in &block.statements {
                        statement_parts(&statement.value, &mut pending, &mut Vec::new());
                    }
                }
                Part::Pattern(pattern) => pattern_parts(pattern, &mut pending),
            }
        }
        None
    }

    /// Work out what each statement of the body may read, unless that is done already. A body
    /// that takes no loan never asks.
    fn work_out(&mut self) {
        let Some(body) = self.body.filter(|_| !self.worked_out) else {
            return;
        };
        self.worked_out = true;
        self.before.clear();
        self.after.clear();
        match &body.value {
            Expr::Block(block) => {
                self.block(block, Vec::new());
            }
            _ => {
                let read = names(vec![Part::Expression(body)], Vec::new());
                self.nested(body, &read);
            }
        }
    }

    /// The names the statements of `block` read, the first on, given what follows it reads `exit`.
    fn block(&mut self, block: &'a Block, exit: Vec<&'a str>) -> Vec<&'a str> {
        self.after
            .insert(std::ptr::from_ref(block), Rc::from(exit.as_slice()));
        let mut live = exit;
        for statement in block.statements.iter().rev() {
            live = self.statement(statement, live);
            self.before
                .insert(std::ptr::from_ref(statement), Rc::from(live.as_slice()));
        }
        live
    }

    /// The names `statement` and the statements after it read, given those after it read `out`.
    fn statement(&mut self, statement: &'a Spanned<Statement>, out: Vec<&'a str>) -> Vec<&'a str> {
        let mut start = Vec::new();
        let mut declared = Vec::new();
        statement_parts(&statement.value, &mut start, &mut declared);
        let read = names(start, declared);
        let onward = joined(&read, &out);
        match &statement.value {
            Statement::Binding(binding) => {
                if let Some(value) = &binding.value {
                    self.nested(&value.expression, &onward);
                }
                let mut live = out;
                live.retain(|name| *name != binding.name.value);
                joined(&live, &read)
            }
            Statement::Destructure(destructure) => {
                self.nested(&destructure.value, &onward);
                let binders = destructured(&destructure.pattern.value);
                let mut live = out;
                live.retain(|name| !binders.contains(name));
                joined(&live, &read)
            }
            Statement::Assign(assign) => {
                self.nested(&assign.place, &onward);
                self.nested(&assign.value, &onward);
                onward
            }
            Statement::Expression(value) => {
                self.nested(value, &onward);
                onward
            }
            Statement::Return(returned) => {
                if let Some(value) = &returned.value {
                    self.nested(value, &read);
                }
                read
            }
            Statement::When(when) => {
                self.nested(&when.condition, &onward);
                let condition = names(vec![Part::Expression(&when.condition)], Vec::new());
                let then = self.block(&when.then_block.value, out.clone());
                let otherwise = match &when.else_branch {
                    Some(branch) => self.block(&branch.block.value, out),
                    None => out,
                };
                joined(&joined(&condition, &then), &otherwise)
            }
            Statement::WhenIs(when) => {
                self.nested(&when.subject, &onward);
                let tested = names(
                    vec![
                        Part::Expression(&when.subject),
                        Part::Pattern(&when.pattern.value),
                    ],
                    Vec::new(),
                );
                let then = self.block(&when.then_block.value, out.clone());
                let otherwise = match &when.else_branch {
                    Some(branch) => self.block(&branch.block.value, out),
                    None => out,
                };
                joined(&joined(&tested, &then), &otherwise)
            }
            Statement::Error | Statement::Template(_) => out,
        }
    }

    /// Each block inside `expression` that no other block inside it holds, going on to `exit`.
    fn nested(&mut self, expression: &'a Expression, exit: &[&'a str]) {
        // TODO(loan-in-block): work out a loop body's or an arm's last reads statement by
        // statement, a loop's later passes as a fixpoint, so a holder read only early in the block
        // ends there rather than where the block ends.
        let mut pending = vec![Part::Expression(expression)];
        while let Some(part) = pending.pop() {
            match part {
                Part::Expression(expression) => parts(expression, &mut pending),
                Part::Block(block) => {
                    self.block(block, exit.to_vec());
                }
                Part::Pattern(pattern) => pattern_parts(pattern, &mut pending),
            }
        }
    }
}

pub(super) fn names_in(expression: &Expression) -> Vec<&str> {
    names(vec![Part::Expression(expression)], Vec::new())
}

/// What source is made of, one level down.
enum Part<'a> {
    Expression(&'a Expression),
    Block(&'a Block),
    Pattern(&'a MatchPattern),
}

/// The names read at any depth from `start`, less the names `declared` there or in a block
/// inside it, sorted. A name a pattern binds may hide one of the same name read around it, so it
/// is not taken away.
fn names<'a>(start: Vec<Part<'a>>, mut declared: Vec<&'a str>) -> Vec<&'a str> {
    let mut read = Vec::new();
    let mut pending = start;
    while let Some(part) = pending.pop() {
        match part {
            Part::Expression(expression) => {
                if let Expr::Name(name) = &expression.value {
                    read.push(name.as_str());
                }
                parts(expression, &mut pending);
            }
            Part::Block(block) => {
                for statement in &block.statements {
                    statement_parts(&statement.value, &mut pending, &mut declared);
                }
            }
            Part::Pattern(pattern) => pattern_parts(pattern, &mut pending),
        }
    }
    read.sort_unstable();
    read.dedup();
    declared.sort_unstable();
    read.retain(|name| declared.binary_search(name).is_err());
    read
}

/// The names in `left` or `right`, both sorted, sorted.
fn joined<'a>(left: &[&'a str], right: &[&'a str]) -> Vec<&'a str> {
    let mut all = Vec::with_capacity(left.len() + right.len());
    let (mut l, mut r) = (0, 0);
    while l < left.len() && r < right.len() {
        let order = left[l].cmp(right[r]);
        all.push(if order.is_le() { left[l] } else { right[r] });
        l += usize::from(order.is_le());
        r += usize::from(order.is_ge());
    }
    all.extend_from_slice(&left[l..]);
    all.extend_from_slice(&right[r..]);
    all
}

/// The names a value taken apart declares.
fn destructured(pattern: &DestructurePattern) -> Vec<&str> {
    pattern
        .fields()
        .map(|fields| {
            fields
                .binders
                .value
                .iter()
                .map(|binder| binder.value.as_str())
                .collect()
        })
        .unwrap_or_default()
}

/// What `statement` is made of, and the names it declares.
fn statement_parts<'a>(
    statement: &'a Statement,
    parts: &mut Vec<Part<'a>>,
    declared: &mut Vec<&'a str>,
) {
    match statement {
        Statement::Binding(binding) => {
            declared.push(&binding.name.value);
            if let Some(value) = &binding.value {
                parts.push(Part::Expression(&value.expression));
            }
        }
        Statement::Assign(assign) => {
            parts.push(Part::Expression(&assign.place));
            parts.push(Part::Expression(&assign.value));
        }
        Statement::Destructure(destructure) => {
            declared.extend(destructured(&destructure.pattern.value));
            parts.push(Part::Expression(&destructure.value));
            if let DestructurePattern::Case(pattern) = &destructure.pattern.value {
                variant_parts(pattern, parts);
            }
        }
        Statement::Expression(value) => parts.push(Part::Expression(value)),
        Statement::Return(returned) => parts.extend(returned.value.iter().map(Part::Expression)),
        Statement::When(when) => {
            parts.push(Part::Expression(&when.condition));
            parts.push(Part::Block(&when.then_block.value));
            if let Some(branch) = &when.else_branch {
                parts.push(Part::Block(&branch.block.value));
            }
        }
        Statement::WhenIs(when) => {
            parts.push(Part::Expression(&when.subject));
            parts.push(Part::Pattern(&when.pattern.value));
            parts.push(Part::Block(&when.then_block.value));
            if let Some(branch) = &when.else_branch {
                parts.push(Part::Block(&branch.block.value));
            }
        }
        Statement::Error | Statement::Template(_) => {}
    }
}

fn pattern_parts<'a>(pattern: &'a MatchPattern, parts: &mut Vec<Part<'a>>) {
    match pattern {
        MatchPattern::Variant(variant) => variant_parts(variant, parts),
        MatchPattern::Integer(value) | MatchPattern::Text(value) => {
            parts.push(Part::Expression(value));
        }
        MatchPattern::Domain { domain, .. } => parts.push(Part::Expression(domain)),
        MatchPattern::Else { .. } => {}
    }
}

fn variant_parts<'a>(pattern: &'a VariantPattern, parts: &mut Vec<Part<'a>>) {
    if let Some(qualifier) = &pattern.qualifier {
        parts.push(Part::Expression(qualifier));
    }
    if let Some(fields) = &pattern.fields {
        for inner in fields.nested.iter().flatten() {
            variant_parts(&inner.value, parts);
        }
    }
}

/// What `expression` is made of, one level down.
fn parts<'a>(expression: &'a Expression, parts: &mut Vec<Part<'a>>) {
    match &expression.value {
        Expr::Name(_)
        | Expr::Literal(..)
        | Expr::Query { .. }
        | Expr::Case { .. }
        | Expr::FunctionType { .. }
        | Expr::Hole
        | Expr::Missing => {}
        Expr::PrefixedType(prefixed) => parts.push(Part::Expression(&prefixed.target)),
        Expr::Member { base: inner, .. }
        | Expr::IncompleteMember { base: inner }
        | Expr::Unary { operand: inner, .. }
        | Expr::Within { range: inner, .. }
        | Expr::Group(inner) => parts.push(Part::Expression(inner)),
        Expr::Binary { left, right, .. }
        | Expr::Range {
            start: left,
            end: right,
            ..
        }
        | Expr::Cast {
            value: left,
            target: right,
            ..
        } => {
            parts.push(Part::Expression(left));
            parts.push(Part::Expression(right));
        }
        Expr::Call { callee, arguments } => {
            parts.push(Part::Expression(callee));
            for argument in &arguments.value {
                match &argument.value {
                    Argument::Positional(value)
                    | Argument::Named { value, .. }
                    | Argument::Typed {
                        annotation: value, ..
                    } => parts.push(Part::Expression(value)),
                }
            }
        }
        Expr::IsTest(test) => {
            parts.push(Part::Expression(&test.subject));
            parts.push(Part::Pattern(&test.pattern.value));
        }
        Expr::Bind(binding) => {
            if let Some(value) = &binding.value {
                parts.push(Part::Expression(&value.expression));
            }
        }
        Expr::Block(block) => parts.push(Part::Block(block)),
        Expr::Array(array) => {
            parts.extend(array.elements.iter().map(Part::Expression));
            if let Some(length) = &array.length {
                parts.push(Part::Expression(&length.value));
            }
        }
        Expr::Sequence(sequence) => parts.extend(sequence.elements.iter().map(Part::Expression)),
        Expr::Repeat(repeat) => {
            parts.push(Part::Expression(&repeat.value));
            parts.push(Part::Expression(&repeat.length));
        }
        Expr::Select(select) => {
            parts.push(Part::Expression(&select.base));
            parts.push(Part::Expression(&select.index));
            if let Some(length) = &select.length {
                parts.push(Part::Expression(&length.value));
            }
        }
        Expr::NumericSelect(select) => {
            parts.push(Part::Expression(&select.base));
            parts.push(Part::Expression(&select.index));
        }
        Expr::Loop(looped) => match &**looped {
            LoopExpression::For {
                iterable: head,
                invariant,
                body,
                ..
            }
            | LoopExpression::While {
                condition: head,
                invariant,
                body,
                ..
            } => {
                parts.push(Part::Expression(head));
                if let Some(invariant) = invariant {
                    parts.push(Part::Expression(&invariant.condition));
                }
                parts.push(Part::Expression(body));
            }
        },
        Expr::Match(case) => {
            parts.push(Part::Expression(&case.subject));
            for arm in &case.arms.value {
                parts.push(Part::Pattern(&arm.value.pattern.value));
                if let Some(guard) = &arm.value.guard {
                    parts.push(Part::Expression(&guard.condition));
                }
                parts.push(Part::Expression(&arm.value.body));
            }
        }
        Expr::Conditional(case) => {
            parts.push(Part::Expression(&case.condition));
            parts.push(Part::Expression(&case.then_branch));
            parts.push(Part::Expression(&case.else_branch));
        }
        Expr::Chain(chain) => {
            for arm in &chain.arms {
                parts.push(Part::Expression(&arm.value.condition));
                parts.push(Part::Expression(&arm.value.value));
            }
            parts.push(Part::Expression(&chain.otherwise));
        }
    }
}

/// Whether `value` owes an ending of its own: one it holds rather than borrows.
pub(super) fn owes(owners: &[aggregates::Owner], value: Value) -> bool {
    value.borrow.is_none() && value.owner.is_some_and(|owner| owners[owner].owed.live)
}

impl<'a> Checker<'a> {
    /// Before `statement` runs: the locals that hold loans and that neither it nor anything after
    /// it reads end.
    pub(super) fn retire_before(&mut self, statement: &'a Spanned<Statement>) -> Result<()> {
        // TODO(loan-within-statement): end a loan after its holder's last read inside a statement,
        // in the order the statement is worked out, so `take(x) + look(h)` on one line is accepted.
        if !self.proof.loaned {
            return Ok(());
        }
        self.liveness.work_out();
        let Some(live) = self
            .liveness
            .before
            .get(&std::ptr::from_ref(statement))
            .cloned()
        else {
            return Ok(());
        };
        self.retire(&live)?;
        Ok(())
    }

    /// Where `block` ends: the locals that hold loans and that nothing after it reads end. The
    /// positions of the locals ended.
    pub(super) fn retire_after(&mut self, block: &'a Block) -> Result<Vec<usize>> {
        if !self.proof.loaned {
            return Ok(Vec::new());
        }
        self.liveness.work_out();
        let Some(live) = self.liveness.after.get(&std::ptr::from_ref(block)).cloned() else {
            return Ok(Vec::new());
        };
        self.retire(&live)
    }

    /// End each local, not a parameter, that `live` does not name, that owes no ending of its
    /// own, that no live loan borrows and that holds a loan, then give each loan that has no
    /// holder left back to its place. The last declared go first, since a local holding a loan
    /// on another is declared after it. The positions of the locals ended.
    fn retire(&mut self, live: &[&'a str]) -> Result<Vec<usize>> {
        let first = self
            .proof
            .parameter_roles
            .iter()
            .filter(|role| matches!(role, calls::Parameter::Value(_)))
            .count();
        let count = self.proof.names.len();
        // Most locals are passed over by a flag, which is far less than a unit of work.
        self.charge(count.saturating_sub(first) / 16 + 1)?;
        let mut ended: Vec<(LoanRef, Value)> = Vec::new();
        let mut retired = Vec::new();
        for index in (first..count).rev() {
            let (name, value) = self.proof.names[index];
            let emptied = value
                .borrow
                .and_then(|handle| self.loan_of(handle))
                .is_some_and(|loan| loan.emptied.as_deref() == Some(name));
            let kept = !value.available
                || value.borrow.is_none() && value.owner.is_none()
                || owes(&self.proof.owners, value);
            if kept && !emptied {
                continue;
            }
            self.charge(1)?;
            if live.binary_search(&name).is_ok() {
                continue;
            }
            if emptied {
                return Err(self.still_empty(name));
            }
            if self.borrowed(value)? {
                continue;
            }
            let held = self.held_handles(value)?;
            if held.is_empty() {
                continue;
            }
            self.proof.names[index].1.available = false;
            retired.push(index);
            ended.extend(held);
        }
        self.charge(ended.len() * ended.len())?;
        for (at, (handle, _)) in ended.iter().enumerate() {
            if ended[..at].iter().any(|(other, _)| other == handle) {
                self.blur(*handle);
            }
        }
        for (handle, held) in ended {
            self.give_back(handle, held)?;
        }
        Ok(retired)
    }

    /// Whether a live loan is on what `value` holds, so a handle still reads it. A handle's own
    /// loan is on the place it borrows, which it does not hold.
    fn borrowed(&mut self, value: Value) -> Result<bool> {
        let Some(owner) = value.owner.filter(|_| value.borrow.is_none()) else {
            return Ok(false);
        };
        if self.proof.owners[owner].lent.is_empty() {
            return Ok(false);
        }
        let held = self.held_now()?;
        Ok(held.loans().any(|loan| loan.owner == owner))
    }

    /// Each handle `value` holds, itself or inside it, with the value held there.
    fn held_handles(&mut self, value: Value) -> Result<Vec<(LoanRef, Value)>> {
        if let Some(handle) = value.borrow {
            return Ok(vec![(handle, value)]);
        }
        let held = self.held_in(value)?;
        let children = held
            .owners()
            .flat_map(|owner| &self.proof.owners[owner].children);
        Ok(children
            .filter_map(|child| Some((child.borrow?, *child)))
            .collect())
    }

    /// A loan whose holders may not each hold what its place holds: when it ends, what the place
    /// holds is forgotten.
    fn blur(&mut self, handle: LoanRef) {
        if let Some(loan) = self
            .proof
            .owners
            .get_mut(handle.owner)
            .and_then(|owner| owner.lent.get_mut(handle.index as usize))
        {
            loan.opaque = true;
        }
    }

    /// A holder of `handle`, which held `held` there, has ended. Once no holder is left, a place
    /// lent `mut` holds what was written through the loan, and each place lent `mut` with it to a
    /// call's result holds a value nothing is known of.
    fn give_back(&mut self, handle: LoanRef, held: Value) -> Result<()> {
        let Some(loan) = self.loan_of(handle).cloned() else {
            return Ok(());
        };
        if !loan.exclusive || loan.raw {
            return Ok(());
        }
        if self.held_now()?.loan(handle) {
            self.blur(handle);
            return Ok(());
        }
        for tied in &loan.tied {
            self.charge(1)?;
            let Some(other) = self.loan_of(*tied).cloned() else {
                continue;
            };
            if other.exclusive && !other.raw && !self.held_now()?.loan(*tied) {
                self.put_back(&other, None)?;
            }
        }
        let exact = !loan.opaque && held.borrow == Some(handle);
        self.put_back(&loan, exact.then_some(held))
    }

    /// The place `loan` is on is given `held`, the value its holder left when that was the place
    /// itself, or else a value of its type nothing is known of. A record that is not copied is
    /// shared with its handle, so what was written through the handle is there already.
    fn put_back(&mut self, loan: &Loan, held: Option<Value>) -> Result<()> {
        if self.proof.names.get(loan.depth).map(|(source, _)| *source) != Some(loan.source.as_str())
        {
            return Ok(());
        }
        let root = self.proof.names[loan.depth].1;
        if !root.available || root.borrow.is_some() {
            return Ok(());
        }
        let place = self.read_at(root, &loan.path)?;
        let shared = place
            .owner
            .is_some_and(|owner| !self.proof.owners[owner].unrestricted);
        if shared && held.is_some_and(|held| held.owner == place.owner) {
            return Ok(());
        }
        let exact = held.filter(|held| {
            !shared
                && (held.ty == place.ty
                    || matches!(
                        (held.ty, place.ty),
                        (SourceType::Integer { .. }, SourceType::Integer { .. })
                    ))
        });
        let Some((last, parents)) = loan.path.split_last() else {
            return match exact {
                Some(held) => {
                    self.proof.names[loan.depth].1 = Value {
                        borrow: None,
                        available: true,
                        ..held
                    };
                    Ok(())
                }
                None => self.havoc_local(loan.depth),
            };
        };
        let holder = self.read_at(root, parents)?;
        let holder = self.owner_view(holder)?;
        let SourceType::Aggregate { id } = holder.ty else {
            return Err(Flaw::unexplained(SourceCheckError::Type));
        };
        let index = self.field_index(id, last)?;
        let owner = holder
            .owner
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
        let declared = self.instance_fields(id)?[index];
        let domain = match declared {
            SourceType::Integer { lower, upper } => Some((lower, upper)),
            _ => None,
        };
        let given = match exact {
            Some(held) => Value {
                borrow: None,
                available: true,
                integer_domain: domain.or(held.integer_domain),
                ..held
            },
            None => match (declared, place.owner) {
                (SourceType::Integer { .. }, _) => Value {
                    integer_domain: domain,
                    ..self.fresh_value(declared)?
                },
                (_, Some(inner)) if shared => {
                    self.forget_contents(inner);
                    place
                }
                (SourceType::Aggregate { .. }, _) => self.input_value(declared)?,
                _ => return Err(Flaw::unexplained(SourceCheckError::Unsupported)),
            },
        };
        self.proof.owners[owner].children[index] = given;
        let mut children = self.proof.owners[owner].children.clone();
        self.field_requirements(id, &mut children, exact.is_none())?;
        self.proof.owners[owner].children = children;
        Ok(())
    }
}
