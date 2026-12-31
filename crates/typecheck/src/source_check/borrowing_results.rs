//! Results that borrow: `f(...) ref T` and `f(...) mut T`.
//!
//! The written prefix says the result is a borrow of a `T` place (not a `T`). Which arguments
//! it borrows from is inferred from the verified body (`Summary`-style, see `result_loans`
//! below) and replayed at each call, so the sources stay borrowed while the result is live.
use super::loans::LoanRef;
use super::*;
use state::Part;

/// One argument a borrowing result keeps borrowed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ResultSource {
    /// Position among the value parameters.
    pub(super) argument: usize,
    pub(super) exclusive: bool,
}

impl ResultSource {
    /// Adds the source to `sources`, which name each argument once, `mut` if any says so.
    pub(super) fn add_to(self, sources: &mut Vec<Self>) {
        match sources
            .iter_mut()
            .find(|source| source.argument == self.argument)
        {
            Some(source) => source.exclusive |= self.exclusive,
            None => sources.push(self),
        }
    }
}

impl<'a> Checker<'a> {
    /// A function's written result: `ref T` / `mut T` records its borrow kind in the proof
    /// state and yields `T`.
    pub(super) fn result_annotation(
        &mut self,
        annotation: &'a Spanned<Annotation>,
    ) -> Result<SourceType> {
        if let Some((ty, kind)) = self.borrow_annotation(annotation, false)? {
            self.proof.result_borrow = Some(kind);
            return Ok(ty);
        }
        self.annotation_type(annotation)
    }

    /// A type written `ref T` / `mut T` for a result or a binding: `T` and the borrow, or `None`
    /// for any other type. A binding's (`local`) array may be as long as a number in scope,
    /// `region ref [Byte; len]`, which the value it is given is proved to be (`local_length`).
    pub(super) fn borrow_annotation(
        &mut self,
        annotation: &'a Spanned<Annotation>,
        local: bool,
    ) -> Result<Option<(SourceType, BorrowKind)>> {
        let Annotation::Expression(expression) = &annotation.value else {
            return Ok(None);
        };
        let Expr::PrefixedType(prefix) = &expression.value else {
            return Ok(None);
        };
        if !Self::is_borrow_prefix(prefix) {
            return Ok(None);
        }
        let kind = if prefix.keyword.value == TypePrefixKind::Mut {
            BorrowKind::Exclusive
        } else {
            BorrowKind::Shared
        };
        self.charge(self.proof.generics.len())?;
        let scope: Vec<_> = self
            .proof
            .generics
            .iter()
            .enumerate()
            .map(|(index, name)| {
                (
                    *name,
                    SourceType::Generic {
                        index: index as u32,
                    },
                )
            })
            .collect();
        if local && let Some((array, _)) = self.local_length(annotation)? {
            if array.elements.len() != 1 {
                return Err(Flaw::unexplained(SourceCheckError::Type));
            }
            let element = self.resolve_type(&array.elements[0], &scope)?;
            return Ok(Some((self.slice_type(element)?, kind)));
        }
        let ty = self
            .resolve_type(&prefix.target, &scope)
            .map_err(|flaw| self.unknown_type(flaw, &prefix.target))?;
        Ok(Some((ty, kind)))
    }

    /// `ref [element; len]` / `mut [element; len]` with `len` a local: the array and the length.
    pub(super) fn local_length(
        &mut self,
        annotation: &'a Spanned<Annotation>,
    ) -> Result<Option<(&'a ArrayExpression, &'a Expression)>> {
        let Annotation::Expression(expression) = &annotation.value else {
            return Ok(None);
        };
        let Expr::PrefixedType(prefix) = &expression.value else {
            return Ok(None);
        };
        let Expr::Array(array) = &prefix.target.value else {
            return Ok(None);
        };
        let Some(length) = &array.length else {
            return Ok(None);
        };
        let Expr::Name(name) = &length.value.value else {
            return Ok(None);
        };
        Ok(self
            .local_position(name)?
            .map(|_| (&**array, &length.value)))
    }

    /// A binding declared `ref [element; len]` is given an array proved to be `len` long.
    pub(super) fn local_length_agrees(&mut self, local: &'a Binding, value: Value) -> Result<()> {
        let Some(annotation) = &local.annotation else {
            return Ok(());
        };
        let Some((_, length)) = self.local_length(annotation)? else {
            return Ok(());
        };
        let extent = self.extent_of(value)?;
        let held = self.expression(length)?;
        let held = self.domain_number(held)?;
        if !self.proves_equal(held, extent)? {
            let detail = format!(
                "`{}` is not proved to have length `{}`",
                local.name.value,
                self.quoted(length)
            );
            return Err(self.explain(
                SourceCheckError::Type,
                SourceCheckCode::LengthNotShown,
                detail,
                self.declared_at(&local.name.value),
            ));
        }
        Ok(())
    }

    /// The task that evaluates `expression` where its declared type is a borrow of `kind` (a
    /// result or a binding), or as it is written where none is declared.
    pub(super) fn lend_task(
        expression: &'a Expression,
        expected: Option<SourceType>,
        kind: Option<BorrowKind>,
    ) -> aggregates::EvalTask<'a> {
        match kind {
            Some(kind) => {
                aggregates::EvalTask::Lend(expression, expected, kind == BorrowKind::Exclusive)
            }
            None => aggregates::EvalTask::Expression(expression, expected, false),
        }
    }

    /// Where a borrow is declared, each value the expression may end in is lent: the expression
    /// itself, the arms of a choice, the last line of a block. Each is marked here and lent where
    /// it is reached (`lend_leaf`).
    pub(super) fn lend(
        &mut self,
        expression: &'a Expression,
        expected: Option<SourceType>,
        exclusive: bool,
        pending: &mut Vec<aggregates::EvalTask<'a>>,
    ) -> Result<()> {
        let mut stack = vec![expression];
        while let Some(next) = stack.pop() {
            self.charge(1)?;
            match &next.value {
                Expr::Group(inner) => stack.push(inner),
                Expr::Conditional(case) => stack.extend([&case.then_branch, &case.else_branch]),
                Expr::Match(case) => {
                    stack.extend(case.arms.value.iter().map(|arm| &arm.value.body))
                }
                Expr::Chain(chain) => {
                    stack.extend(chain.arms.iter().map(|arm| &arm.value.value));
                    stack.push(&chain.otherwise);
                }
                Expr::Block(block) => {
                    if let Some(Statement::Expression(tail)) =
                        block.statements.last().map(|last| &last.value)
                    {
                        stack.push(tail);
                    }
                }
                _ => {
                    self.proof
                        .lent_leaves
                        .entry(next.span_id)
                        .or_insert(exclusive);
                }
            }
        }
        pending.push(aggregates::EvalTask::Expression(
            expression, expected, false,
        ));
        Ok(())
    }

    /// Whether `expression` is one of the values a declared borrow lends, and of which kind.
    pub(super) fn lent_leaf(&self, span: SpanId) -> Option<bool> {
        self.proof.lent_leaves.get(&span).copied()
    }

    /// A value a declared borrow lends, reached: a place, a part of an array or one element of
    /// it is lent (`true`); anything else is evaluated as it is written and must be a call
    /// whose result is a borrow (`LentCall`).
    pub(super) fn lend_leaf(
        &mut self,
        expression: &'a Expression,
        expected: Option<SourceType>,
        exclusive: bool,
        pending: &mut Vec<aggregates::EvalTask<'a>>,
        values: &mut Vec<Value>,
    ) -> Result<bool> {
        if self.is_static(expression)? {
            values.push(self.static_handle(expression, expected, exclusive)?);
            return Ok(true);
        }
        let place = match &expression.value {
            Expr::Select(select) => {
                let base = match &select.length {
                    None => rows::whole_array(&select.base),
                    Some(_) => &select.base,
                };
                self.is_place(base)? || self.is_static(base)? || self.is_row(&select.base)?
            }
            _ => self.is_place(expression)?,
        };
        if place {
            if exclusive {
                self.lent_writable(expression)?;
                self.lendable_mut(expression)?;
            }
            values.push(self.borrow_handle(expression, exclusive)?);
            return Ok(true);
        }
        if !matches!(
            expression.value,
            Expr::Missing | Expr::Loop(_) | Expr::Block(_)
        ) {
            pending.push(aggregates::EvalTask::LentCall(expression, exclusive));
        }
        Ok(false)
    }

    /// A place lent where `mut` is declared must be writable: not reached through a `ref`
    /// parameter or a `ref` borrow held in a local, whatever its type.
    pub(super) fn lent_writable(&mut self, place: &'a Expression) -> Result<()> {
        let mut root = place;
        loop {
            self.charge(1)?;
            match &root.value {
                Expr::Member { base, .. } => root = base,
                Expr::Select(select) => root = &select.base,
                Expr::Group(inner) => root = inner,
                _ => break,
            }
        }
        let Expr::Name(name) = &root.value else {
            return Ok(());
        };
        let Some(index) = self.local_position(name)? else {
            return Ok(());
        };
        let held = self.proof.names[index].1;
        let shared = match held.borrow {
            Some(handle) => self.loan_of(handle).is_some_and(|loan| !loan.exclusive),
            None => held
                .owner
                .is_some_and(|owner| self.proof.owners[owner].passing == calls::Passing::Ref),
        };
        if shared {
            let written = self.quoted(place);
            let detail = if written == name.as_str() {
                format!("`{name}` is lent `ref`: it cannot be lent where `mut` is declared")
            } else {
                format!(
                    "`{written}` is reached through `{name}`, which is lent `ref`: it cannot be lent where `mut` is declared"
                )
            };
            return Err(self.explain(
                SourceCheckError::BorrowConflict,
                SourceCheckCode::NotMutable,
                detail,
                self.declared_at(name),
            ));
        }
        Ok(())
    }

    /// A place lent where `mut` is declared must be one `::` could assign: its root is a `:`
    /// local or a `mut` parameter (`require_assignable`). A `mut` field taken out by a pattern is
    /// lent on too: the name is fixed, but what it holds is the borrow itself.
    pub(super) fn lendable_mut(&mut self, place: &'a Expression) -> Result<()> {
        let mut root = place;
        loop {
            self.charge(1)?;
            match &root.value {
                Expr::Member { base, .. } => root = base,
                Expr::Select(select) => root = &select.base,
                Expr::Group(inner) => root = inner,
                _ => break,
            }
        }
        let Expr::Name(name) = &root.value else {
            return Ok(());
        };
        let Some(index) = self.local_position(name)? else {
            return Ok(());
        };
        self.charge(self.proof.assignable.len())?;
        if self.proof.assignable.contains(&name.as_str()) {
            return Ok(());
        }
        let parameters = self
            .proof
            .parameter_roles
            .iter()
            .filter(|role| matches!(role, calls::Parameter::Value(_)))
            .count();
        if index >= parameters && self.holds_mut_borrow(self.proof.names[index].1) {
            return Ok(());
        }
        let held = if index < parameters {
            format!("`{name}` is a parameter that is not `mut`")
        } else {
            format!("`{name}` is bound with `:=`")
        };
        let written = self.quoted(place);
        let detail = if written == name.as_str() {
            format!("{held}, so it cannot be lent where `mut` is declared")
        } else {
            format!(
                "`{written}` is part of `{name}`, and {held}, so it cannot be lent where `mut` is declared"
            )
        };
        let fix = if index < parameters {
            format!("take `{name}` as `mut`")
        } else {
            format!("bind `{name}` with `:`")
        };
        Err(self
            .explain(
                SourceCheckError::Immutable,
                SourceCheckCode::NotMutable,
                detail,
                explain::Support::Fix(fix),
            )
            .at(place.span_id))
    }

    /// Whether `value` is itself a `mut` borrow, not a value that holds one.
    pub(super) fn holds_mut_borrow(&self, value: Value) -> bool {
        match value.borrow {
            Some(handle) => self.loan_of(handle).is_some_and(|loan| loan.exclusive),
            None => value
                .owner
                .is_some_and(|owner| self.proof.owners[owner].passing == calls::Passing::Mut),
        }
    }

    /// A call whose result is a borrow is remembered, so a binding given it holds that borrow.
    pub(super) fn note_borrowed_result(
        &mut self,
        span: SpanId,
        result_borrow: Option<BorrowKind>,
    ) -> Result<()> {
        let Some(kind) = result_borrow else {
            return Ok(());
        };
        self.charge(self.proof.borrowed_results.len())?;
        if !self.proof.borrowed_results.contains(&(span, kind)) {
            self.proof.borrowed_results.push((span, kind));
        }
        Ok(())
    }

    /// The borrow a binding with no written type holds, from the value it is given: a handle
    /// the value carries, or the result of a call that is a borrow.
    pub(super) fn given_borrow(
        &mut self,
        given: &'a Expression,
        value: Value,
    ) -> Result<Option<BorrowKind>> {
        if let Some(loan) = value.borrow.and_then(|handle| self.loan_of(handle)) {
            return Ok(Some(if loan.exclusive {
                BorrowKind::Exclusive
            } else {
                BorrowKind::Shared
            }));
        }
        let mut given = given;
        while let Expr::Group(inner) = &given.value {
            given = inner;
        }
        self.charge(self.proof.borrowed_results.len())?;
        Ok(self
            .proof
            .borrowed_results
            .iter()
            .find(|(at, _)| *at == given.span_id)
            .map(|(_, kind)| *kind))
    }

    /// A binding that holds a borrow is bound as its kind says. A loan is a value moved into the
    /// name, and a `mut` one is given back to the place it is lent from when the name ends: a
    /// `ref` one is bound with `:=`, since a `:` name whose changes are not given back is a copy
    /// (`h T: x`); a `mut` one with `:`, since given back unchanged it is a `ref` that also
    /// keeps others from reading. `written` is the type written for the binding, if any.
    pub(super) fn bound_as_borrow(
        &mut self,
        name: &str,
        kind: BorrowKind,
        operator: BindingOperator,
        written: Option<SpanId>,
        given: &'a Expression,
    ) -> Result<()> {
        let value = self.quoted(given);
        let ty = written.and_then(|span| self.text_of(span));
        let (detail, fix) = match (kind, operator) {
            (BorrowKind::Shared, BindingOperator::Colon) => {
                let (held, loan, copy) = match &ty {
                    Some(ty) => {
                        let held = ty.strip_prefix("ref").unwrap_or(ty).trim_start();
                        let within = if held.starts_with("domain of ") {
                            "in "
                        } else {
                            ""
                        };
                        (
                            format!("`{name}` is a `ref` borrow"),
                            format!("{name} {ty} := {value}"),
                            format!("`{name} {within}{held}: {value}`"),
                        )
                    }
                    None => (
                        format!("`{name}` is given a `ref` borrow by `{value}`"),
                        format!("{name} := {value}"),
                        format!("give `{name}` its type without `ref`"),
                    ),
                };
                (
                    format!(
                        "{held}, whose changes would not be given back, so a `:` binding of it is a copy of its own"
                    ),
                    format!("write `{loan}` for the loan, or {copy} for a copy"),
                )
            }
            (BorrowKind::Exclusive, BindingOperator::ColonEquals) => {
                let held = match &ty {
                    Some(_) => format!("`{name}` is a `mut` borrow"),
                    None => format!("`{name}` is given a `mut` borrow by `{value}`"),
                };
                let shared = ty
                    .as_ref()
                    .and_then(|ty| ty.strip_prefix("mut"))
                    .map(|target| format!(", or write `{name} ref{target} := {value}`"))
                    .unwrap_or_default();
                (
                    format!(
                        "{held}, given back to the place it is lent from when `{name}` ends; given back unchanged it is a `ref` that also keeps others from reading"
                    ),
                    format!("bind it with `:`{shared}"),
                )
            }
            _ => return Ok(()),
        };
        Err(self.explain(
            SourceCheckError::Type,
            SourceCheckCode::WrongBorrowBinding,
            detail,
            explain::Support::Fix(fix),
        ))
    }

    /// A call reached where a borrow is declared hands its result on when the result is a
    /// borrow: a `mut` one wherever a borrow is declared, a `ref` one where `ref` is.
    pub(super) fn note_lent_call(
        &mut self,
        span: SpanId,
        result_borrow: Option<BorrowKind>,
    ) -> Result<()> {
        let Some(exclusive) = self.lent_leaf(span) else {
            return Ok(());
        };
        match result_borrow {
            None => Ok(()),
            Some(BorrowKind::Shared) if exclusive => {
                let detail = format!(
                    "`{}` returns a `ref` borrow, which cannot be lent where `mut` is declared",
                    self.text_of(span).unwrap_or("this call")
                );
                Err(self.explain(
                    SourceCheckError::BorrowConflict,
                    SourceCheckCode::NotMutable,
                    detail,
                    explain::Support::Fix("make it return `mut`, or take `ref` here".to_owned()),
                ))
            }
            Some(_) => {
                self.charge(self.proof.lent_calls.len())?;
                if !self.proof.lent_calls.contains(&span) {
                    self.proof.lent_calls.push(span);
                }
                Ok(())
            }
        }
    }

    /// After a value reached where a borrow is declared that is not a place: it is lent only
    /// when it is a call whose result is a borrow. A value made here has no place to lend.
    pub(super) fn lent_call(&mut self, expression: &'a Expression, exclusive: bool) -> Result<()> {
        self.charge(self.proof.lent_calls.len())?;
        if self.proof.lent_calls.contains(&expression.span_id) {
            return Ok(());
        }
        let detail = format!(
            "`{}` is a value, not a place, so a `{}` borrow has nothing to lend",
            self.quoted(expression),
            if exclusive { "mut" } else { "ref" }
        );
        Err(self.explain(
            SourceCheckError::Type,
            SourceCheckCode::NotAPlace,
            detail,
            explain::Support::Fix("give a place, or a call whose result is a borrow".to_owned()),
        ))
    }

    /// `base.[index]` lent where a borrow is declared: a borrow of one element of a borrowed or
    /// sliced array, accepted when `0 <= index < extent` is proved. The loan is on the root
    /// place of `base`; the element itself is a fresh value that owns nothing.
    pub(super) fn element_handle(
        &mut self,
        expression: &'a Expression,
        select: &'a SelectExpression,
        exclusive: bool,
    ) -> Result<(Value, Option<Part>)> {
        let index = self.expression(&select.index)?;
        let index = self.domain_number(index)?;
        let index = self.scalar_facts(index)?;
        self.scalar(index)?;
        let array = if self.is_static(&select.base)? {
            self.static_handle(&select.base, None, exclusive)?
        } else {
            self.project_place(&select.base)?
        };
        let SourceType::Array { id } = array.ty else {
            return Err(self.not_an_array(
                SourceCheckError::Unsupported,
                array.ty,
                select.base.span_id,
            ));
        };
        let row = matches!(self.array_layout(array.ty)?.0, SourceType::Array { .. });
        let dynamic =
            row || matches!(
                self.module.instances[id as usize].head,
                CheckedSourceInstanceHead::Slice | CheckedSourceInstanceHead::Sized
            ) || array
                .owner
                .is_some_and(|owner| self.proof.owners[owner].passing.borrows());
        let extent = self.extent_of(array)?;
        if index.lower < I256::ZERO || !self.proves_below(index, extent)? {
            let detail = "cannot prove the index is within the array".to_owned();
            return Err(self.explain(
                SourceCheckError::Unproved,
                SourceCheckCode::IndexMayBeOutside,
                detail,
                explain::Support::test_index(),
            ));
        }
        let (element, _) = self.array_layout(array.ty)?;
        let (source, part) = self.lend_place(&select.base, exclusive)?;
        let Some(handle) = source.borrow else {
            return Err(Flaw::unexplained(SourceCheckError::Unsupported));
        };
        if row {
            // The recorder lends the row where it lives, not a copy of it.
            self.note_array(expression, element);
        }
        let mut value = self.fresh_value(element)?;
        // The checker follows each element of an array held here, so one that must be consumed
        // is not lent: what is known of it would be forgotten.
        if !dynamic
            && value
                .owner
                .is_some_and(|owner| !self.proof.owners[owner].unrestricted)
        {
            {
                let detail =
                    "an element that must be ended is not lent from an array held here".to_owned();
                let support =
                    explain::Support::Fix("take it out of the array and put it back".to_owned());
                return Err(self.explain(
                    SourceCheckError::Unsupported,
                    SourceCheckCode::NotSupported,
                    detail,
                    support,
                ));
            }
        }
        if exclusive && (row || !dynamic) {
            self.forget_array(&select.base)?;
        }
        if let Some(owner) = value.owner {
            // The element lives in the lent array, not here: nothing for the body to end,
            // and callers get a fresh stand-in of its type.
            self.proof.owners[owner].owed.drained = true;
            self.proof.owners[owner].passing = if exclusive {
                calls::Passing::Mut
            } else {
                calls::Passing::Ref
            };
        }
        value.borrow = Some(handle);
        Ok((value, part))
    }
}

impl<'a> Checker<'a> {
    /// A returned handle holds `handle`, a loan on a borrowed parameter: remember which
    /// parameter, so a call keeps that argument borrowed while its result is live. A view of
    /// memory made from an address a `ref` parameter holds lends the memory, not the parameter,
    /// so a call keeps that argument borrowed `ref` only, to keep it from changing or ending.
    pub(super) fn note_result_source(&mut self, handle: LoanRef, exclusive: bool) -> Result<()> {
        let exclusive = exclusive
            && !(self.loan_of(handle).is_some_and(|loan| loan.raw)
                && self.proof.owners[handle.owner].passing == calls::Passing::Ref);
        let parameters = self
            .proof
            .parameter_passing
            .len()
            .min(self.proof.names.len());
        self.charge(parameters)?;
        let argument = self.proof.names[..parameters]
            .iter()
            .position(|(_, value)| value.owner == Some(handle.owner));
        let Some(argument) = argument else {
            return Ok(());
        };
        ResultSource {
            argument,
            exclusive,
        }
        .add_to(&mut self.proof.result_sources);
        Ok(())
    }

    /// The sources a function publishes: what its body returned loans on; for a function with
    /// no body (machine code, a trait method) every borrowed argument, as long as the
    /// result is a borrow or a view.
    pub(super) fn published_result_sources(
        &mut self,
        bodiless: bool,
        result: SourceType,
        positions: &[calls::Parameter],
        passing: &[calls::Passing],
    ) -> Vec<ResultSource> {
        let found = std::mem::take(&mut self.proof.result_sources);
        if !bodiless {
            return found;
        }
        if self.proof.result_borrow.is_none() && !self.is_view(result) {
            return Vec::new();
        }
        positions
            .iter()
            .zip(passing)
            .filter(|(position, _)| matches!(position, calls::Parameter::Value(_)))
            .enumerate()
            .filter(|(_, (_, passing))| passing.borrows())
            .map(|(argument, (_, passing))| ResultSource {
                argument,
                exclusive: *passing == calls::Passing::Mut,
            })
            .collect()
    }

    /// After a call: the result keeps its sources borrowed. A source that is itself a view (or
    /// holds handles) passes on copies of those handles; a place is borrowed afresh; a
    /// temporary has nothing to keep borrowed.
    pub(super) fn attach_result_loans(
        &mut self,
        interface: &calls::Function,
        expressions: &[(&'a Expression, SourceType)],
        actual: &[Value],
        result: Value,
    ) -> Result<Value> {
        // A borrow owes nothing: a fresh stand-in for the borrowed place is not ended here.
        if let (Some(kind), Some(owner)) = (interface.result_borrow, result.owner)
            && !actual.iter().any(|argument| argument.owner == Some(owner))
        {
            self.proof.owners[owner].owed.live = false;
            self.proof.owners[owner].passing = match kind {
                BorrowKind::Shared => calls::Passing::Ref,
                BorrowKind::Exclusive => calls::Passing::Mut,
            };
        }
        if interface.result_sources.is_empty() {
            return Ok(result);
        }
        let mut loans: Vec<LoanRef> = Vec::new();
        for source in &interface.result_sources {
            self.charge(2)?;
            let (Some((expression, _)), Some(argument)) = (
                expressions.get(source.argument),
                actual.get(source.argument),
            ) else {
                return Err(Flaw::unexplained(SourceCheckError::Malformed));
            };
            let inner = self.handles_in(*argument)?;
            let take = |loan: LoanRef, loans: &mut Vec<LoanRef>| {
                if !loans.contains(&loan) {
                    loans.push(loan);
                }
            };
            let exclusive_inner = inner
                .iter()
                .any(|handle| self.loan_of(*handle).is_some_and(|loan| loan.exclusive));
            for handle in &inner {
                take(*handle, &mut loans);
            }
            // A value made for this call lives in this function: what is lent of it stays here.
            if inner.is_empty()
                && !self.is_place(expression)?
                && !matches!(expression.value, Expr::Select(_))
                && let Some(owner) = argument.owner
            {
                let source = self.quoted(expression);
                let lent = &mut self.proof.owners[owner].lent;
                let index = lent.len() as u32;
                lent.push(loans::Loan::temporary(&source));
                take(LoanRef { owner, index }, &mut loans);
            }
            // A shared view needs no second hold on its own slot; an exclusive one does.
            let lent =
                self.is_place(expression)? || self.is_lent_element(expression, source.exclusive)?;
            if (inner.is_empty() || exclusive_inner) && lent {
                let lent = self.borrow_handle(expression, source.exclusive)?;
                if let Some(handle) = lent.borrow {
                    take(handle, &mut loans);
                }
            }
        }
        if loans.is_empty() {
            return Ok(result);
        }
        self.proof.loaned = true;
        self.give_loans(result, &loans, interface.result_borrow.is_some())
    }

    /// Hand `loans` to `result`: a borrowing result holds the first and keeps the rest tied to
    /// it; a view holds them in its borrow fields.
    fn give_loans(
        &mut self,
        mut result: Value,
        loans: &[LoanRef],
        borrowed: bool,
    ) -> Result<Value> {
        let head = loans[0];
        for loan in loans {
            if let Some(loan) = self
                .proof
                .owners
                .get_mut(loan.owner)
                .and_then(|owner| owner.lent.get_mut(loan.index as usize))
            {
                loan.opaque = true;
            }
        }
        for tied in &loans[1..] {
            if let Some(loan) = self
                .proof
                .owners
                .get_mut(head.owner)
                .and_then(|owner| owner.lent.get_mut(head.index as usize))
                && !loan.tied.contains(tied)
            {
                loan.tied.push(*tied);
            }
        }
        if borrowed {
            result.borrow = Some(head);
            return Ok(result);
        }
        self.lend_fields(result, head)?;
        Ok(result)
    }

    /// Every borrow a record holds, its own or that of a record inside it, is `head`. The fields
    /// of a result no body made (a trait's method, machine code) are first made here.
    fn lend_fields(&mut self, record: Value, head: LoanRef) -> Result<()> {
        let mut pending = vec![record];
        while let Some(record) = pending.pop() {
            if !self.may_borrow(record.ty) {
                continue;
            }
            // A union holds its borrow in the variant it is.
            let record = self.inspect_value(record)?;
            let (SourceType::Aggregate { id }, Some(owner)) = (record.ty, record.owner) else {
                continue;
            };
            self.materialize_children(record)?;
            let schema = self.module.instances[id as usize].schema();
            let count = self.proof.owners[owner].children.len();
            self.charge(count)?;
            for index in 0..count {
                if self.module.layouts[schema].schema.fields[index]
                    .borrow
                    .is_some()
                {
                    self.proof.owners[owner].children[index].borrow = Some(head);
                } else {
                    pending.push(self.proof.owners[owner].children[index]);
                }
            }
        }
        Ok(())
    }
}
