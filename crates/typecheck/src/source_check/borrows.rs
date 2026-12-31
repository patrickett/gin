//! `deref value`, only in an `#unchecked` function: what a borrow refers to, handed over.
//! Anywhere else a copy needs no `deref`: the type of what receives the value decides.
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
                let owner = borrowed
                    .owner
                    .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
                if !borrowed.available {
                    return Err(self.used_after_move("what this borrows".to_owned(), None));
                }
                // A type's own `copy` is where a linear value is duplicated: it is how the type
                // grants copying, so `deref self` there is the primitive.
                let granting = self.proof.in_copy && Some(borrowed.ty) == self.proof.receiver;
                if !self.proof.owners[owner].unrestricted && !granting {
                    return Err(self.miswritten(
                        SourceCheckError::MoveOutOfBorrow,
                        SourceCheckCode::CopyOfLinear,
                        format!(
                            "{} is linear, so it cannot be copied",
                            self.type_phrase(borrowed.ty)
                        ),
                        "use the borrow as it is, without `deref`",
                    ));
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
            _ => Err(self.miswritten(
                SourceCheckError::Type,
                SourceCheckCode::CopyOfLinear,
                format!(
                    "{} is not copied out of a borrow",
                    self.type_phrase(borrowed.ty)
                ),
                "use the borrow as it is, without `deref`",
            )),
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
        // An array an element was moved out of is one held here, not memory at an address.
        if let Expr::Name(name) = &select.base.value
            && let Some(index) = self.local_position(name)?
            && let Some(owner) = self.proof.names[index].1.owner
            && !self.proof.owners[owner].owed.moved.is_empty()
        {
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
            return Err(Flaw::unexplained(SourceCheckError::Malformed));
        };
        let index = self.expression(&select.index)?;
        let index = self.domain_number(index)?;
        let index = self.scalar_facts(index)?;
        self.scalar(index)?;
        let view = self.project_place(&select.base)?;
        let extent = self.extent_of(view)?;
        if index.lower < I256::ZERO || !self.proves_below(index, extent)? {
            let detail = "cannot prove the index is within the array".to_owned();
            return Err(self.explain(
                SourceCheckError::Unproved,
                SourceCheckCode::IndexMayBeOutside,
                detail,
                explain::Support::test_index(),
            ));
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
            return Err(Flaw::unexplained(SourceCheckError::Malformed));
        };
        let view = self.project_place(&select.base)?;
        let exclusive = view
            .borrow
            .and_then(|handle| self.loan_of(handle))
            .is_some_and(|loan| loan.exclusive);
        if !exclusive {
            let detail = "moving a value out of memory empties its slot".to_owned();
            return Err(self
                .explain(
                    SourceCheckError::Immutable,
                    SourceCheckCode::NotMutable,
                    detail,
                    explain::Support::Fix("view the address as `mut`".to_owned()),
                )
                .at(place.span_id));
        }
        self.require_acceptance(span, "moving a linear value out of memory")?;
        let value = self.fresh_value(element)?;
        // A value of an unknown type is made by the machine here, as an instruction makes one.
        if matches!(element, SourceType::Generic { .. })
            && let Some(owner) = value.owner
        {
            self.proof.owners[owner].owed.drained = true;
        }
        Ok(value)
    }
}
