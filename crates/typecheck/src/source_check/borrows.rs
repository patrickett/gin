//! `deref value`: a copy of what a borrow refers to.
//!
//! A copy of a number is the number. A copy of a record is a new owner with the same contents,
//! allowed only when the record can be copied at all (`#unrestricted`); a linear value would be
//! duplicated along with its obligation, so it cannot be moved out of a borrow.
use super::*;

impl<'a> Checker<'a> {
    pub(super) fn copy_out(&mut self, borrowed: Value) -> Result<Value> {
        self.charge(1)?;
        match borrowed.ty {
            SourceType::Integer { .. } => Ok(Value {
                owner: None,
                available: true,
                borrow: None,
                ..borrowed
            }),
            SourceType::Aggregate { .. } | SourceType::Sum { .. } => {
                let owner = borrowed.owner.ok_or(SourceCheckError::Type)?;
                if !borrowed.available {
                    return Err(SourceCheckError::UseAfterMove);
                }
                // A type's own `copy` is where a linear value is duplicated: it is how the type
                // grants copying, so `deref self` there is the primitive.
                let granting = self.proof.in_copy && Some(borrowed.ty) == self.proof.receiver;
                if !self.proof.owners[owner].unrestricted && !granting {
                    return Err(SourceCheckError::MoveOutOfBorrow);
                }
                let copy = self.clone_owner(owner)?;
                self.proof.owners[copy].passing = calls::Passing::Owner;
                Ok(Value {
                    owner: Some(copy),
                    available: true,
                    borrow: None,
                    ..borrowed
                })
            }
            _ => Err(SourceCheckError::Type),
        }
    }
}

impl<'a> Checker<'a> {
    /// The element type of `place` when it is one linear element of memory viewed from an
    /// address: the only place whose contents the writer may vouch for with `#unchecked`.
    pub(super) fn raw_linear_element(
        &mut self,
        place: &'a Expression,
    ) -> Result<Option<SourceType>> {
        let Expr::Select(select) = &place.value else {
            return Ok(None);
        };
        if select.length.is_some() || !self.is_place(&select.base)? {
            return Ok(None);
        }
        let view = self.project_place(&select.base)?;
        let raw = view
            .borrow
            .and_then(|handle| self.loan_of(handle))
            .is_some_and(|loan| loan.raw);
        if !raw || !matches!(view.ty, SourceType::Array { .. }) {
            return Ok(None);
        }
        let (element, _) = self.array_layout(view.ty)?;
        Ok((self.capability_of(element) != Capability::Unrestricted).then_some(element))
    }

    /// `view.[index]` of raw memory, with `0 <= index < extent` proved as for any element.
    pub(super) fn raw_slot(&mut self, place: &'a Expression) -> Result<()> {
        let Expr::Select(select) = &place.value else {
            return Err(SourceCheckError::Malformed);
        };
        self.child(place.span_id, select.base.span_id)?;
        self.child(place.span_id, select.index.span_id)?;
        for (span, token) in [(select.dot, "."), (select.open, "["), (select.close, "]")] {
            self.child(place.span_id, span)?;
            self.token(span, token)?;
        }
        let index = self.expression(&select.index)?;
        let index = self.domain_number(index)?;
        let index = self.scalar_facts(index)?;
        self.scalar(index)?;
        let view = self.project_place(&select.base)?;
        let extent = self.extent_of(view)?;
        if index.lower < I256::ZERO || !self.proves_below(index, extent)? {
            let detail = "cannot prove the index is within the array".to_owned();
            return Err(self.explain(SourceCheckError::Unproved, detail));
        }
        Ok(())
    }

    /// `deref view.[index]` of a linear element: the value stored in raw memory leaves with its
    /// obligation while the memory still holds its bytes. Nothing here can prove that safe: the
    /// writer accepts that the slot is from now on empty, which is a change to the memory, so
    /// the view must be `mut`.
    pub(super) fn take_out(
        &mut self,
        span: SpanId,
        place: &'a Expression,
        element: SourceType,
    ) -> Result<Value> {
        self.raw_slot(place)?;
        let Expr::Select(select) = &place.value else {
            return Err(SourceCheckError::Malformed);
        };
        let view = self.project_place(&select.base)?;
        let exclusive = view
            .borrow
            .and_then(|handle| self.loan_of(handle))
            .is_some_and(|loan| loan.exclusive);
        if !exclusive {
            self.culprit = Some(place.span_id);
            let detail = "moving a value out of memory empties its slot: view the address as `mut`"
                .to_owned();
            return Err(self.explain(SourceCheckError::Immutable, detail));
        }
        self.require_acceptance(span, "moving a linear value out of memory")?;
        let value = self.fresh_value(element)?;
        // A value of an unknown type is made by the machine here, as an instruction makes one.
        if matches!(element, SourceType::Generic { .. })
            && let Some(owner) = value.owner
        {
            self.proof.owners[owner].drained = true;
        }
        Ok(value)
    }

    /// `#target.<field>`. The compiler reports only primitive facts of the machine; the rest is
    /// left to be worked out in Gin from them and from the ranges types declare.
    pub(super) fn target_fact(
        &mut self,
        expression: &'a Expression,
        base: &'a Expression,
        name: &'a Name,
    ) -> Result<Value> {
        let Expr::Query { hash, name: query } = &base.value else {
            return Err(SourceCheckError::Malformed);
        };
        self.child(expression.span_id, base.span_id)?;
        self.child(expression.span_id, name.span_id)?;
        self.child(base.span_id, *hash)?;
        self.child(base.span_id, query.span_id)?;
        self.token(*hash, "#")?;
        self.name(query)?;
        self.name(name)?;
        self.charge(4)?;
        if query.value != "target" {
            return Err(SourceCheckError::Unsupported);
        }
        match name.value.as_str() {
            "triple" => self.fresh_value(SourceType::Text),
            "register_bits" => {
                let bits = I256::from(self.target.register_bits);
                Ok(Value::integer(bits, bits))
            }
            _ => Err(SourceCheckError::UnknownName),
        }
    }
}
