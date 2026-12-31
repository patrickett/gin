//! `array.[index] :: value`: a checked write to one element of an array.
//!
//! The index is proved in bounds exactly as a read of the same element is (the read is made
//! first, and it is what refuses a linear element: a write would have to end the old one, and
//! only a capability that may be dropped allows that, as for a field). The array must be held
//! exclusively: a `:` local, a `mut` parameter, or a handle made with `mut`. The value is viewed
//! as the element type. Which element was written is not tracked, so what was known of the
//! array's elements is forgotten. A linear element of memory viewed from an address is written
//! only in a function marked `#unchecked`, which takes the slot to be empty.
use super::*;

/// The local an indexed place starts at, and the fields between it and the first index.
pub(super) fn indexed_root(place: &Expression) -> Option<(&str, Vec<String>)> {
    match &place.value {
        Expr::Select(select) => indexed_root(&select.base),
        Expr::Group(inner) => indexed_root(inner),
        Expr::Name(name) => Some((name.as_str(), Vec::new())),
        Expr::Member { base, name } => {
            let (root, mut path) = indexed_root(base)?;
            path.push(name.value.clone());
            Some((root, path))
        }
        _ => None,
    }
}

impl<'a> Checker<'a> {
    pub(super) fn element_write(&mut self, assign: &'a AssignStatement) -> Result<()> {
        if assign.compound.is_some() {
            return Err(self
                .miswritten(
                    SourceCheckError::Unsupported,
                    SourceCheckCode::NotSupported,
                    "an element is not changed in place yet",
                    "write it out, as in `values.[0] :: values.[0] + 1`",
                )
                .at(assign.place.span_id));
        }
        let Expr::Select(select) = &assign.place.value else {
            return Err(self
                .miswritten(
                    SourceCheckError::Unsupported,
                    SourceCheckCode::NotSupported,
                    "a field of an element is not assigned by itself yet",
                    "assign the whole element",
                )
                .at(assign.place.span_id));
        };
        self.note_written(&assign.place)?;
        if select.length.is_some() {
            // A slice is a view, not an element.
            return Err(self
                .miswritten(
                    SourceCheckError::Unsupported,
                    SourceCheckCode::NotSupported,
                    "several elements are not assigned at once",
                    "assign them one by one",
                )
                .at(assign.place.span_id));
        }
        let (root, fields) = indexed_root(&assign.place)
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
        let position = self.written_local(root)?;
        let held = self.proof.names[position].1;
        let exclusive = self.proof.assignable.contains(&root) || self.holds_mut_borrow(held);
        if !exclusive {
            return Err(self.not_assignable(root));
        }
        // A linear value written into memory viewed from an address: the slot is taken to be
        // empty, so the write ends nothing. Nothing here can prove that. An array the function
        // owns is no such view, and asking would read all of it, a moved slot too.
        let owned = held.borrow.is_none() && matches!(select.base.value, Expr::Name(_));
        if !owned && let Some(element) = self.raw_linear_element(&assign.place)? {
            self.raw_slot(&assign.place)?;
            self.require_acceptance(assign.place.span_id, "moving a linear value into memory")?;
            let value = self.evaluate(&assign.value, Some(element))?;
            let value = self.view_as(value, element)?;
            // The value is handed to the memory, as an argument is handed to an instruction.
            if let Some(owner) = value.owner {
                self.proof.owners[owner].owed.drained = true;
            }
            self.release(value)?;
            return self.record_write(root, fields);
        }
        // A known index into a named array is one of its exact slots.
        if matches!(select.base.value, Expr::Name(_)) {
            let index = self.evaluate(&select.index, None)?;
            let index = self.open_number(index)?;
            let index = self.scalar_facts(index)?;
            self.scalar(index)?;
            if index.lower == index.upper {
                return self.exact_element_write(assign, select, index.lower, root);
            }
        }
        if self.is_row(&assign.place)? {
            let row = self.project_place(&assign.place)?.ty;
            if !self.is_plain_array(row) {
                return Err(self.drops_linear());
            }
            let value = self.evaluate(&assign.value, Some(row))?;
            let value = self.view_as(value, row)?;
            self.release(value)?;
            self.record_write(root, fields)?;
            return self.forget_array(&select.base);
        }
        // The read proves the index and shows what is there.
        let old = self
            .evaluate(&assign.place, None)
            .map_err(|flaw| match flaw.kind {
                SourceCheckError::MoveOutOfBorrow => self.element_still_there(),
                _ => flaw,
            })?;
        if self.holds_linear(old) {
            return Err(self.element_still_there());
        }
        let element = arrays::array_element_view(old);
        let value = self.evaluate(&assign.value, Some(element))?;
        let value = self.view_as(value, element)?;
        if let Some(owner) = value.owner {
            self.obligate(owner);
        }
        self.record_write(root, fields)?;
        self.forget_array(&select.base)
    }

    /// Write the slot `index` of a named array: the slot is refilled with the new value.
    fn exact_element_write(
        &mut self,
        assign: &'a AssignStatement,
        select: &'a SelectExpression,
        index: I256,
        root: &str,
    ) -> Result<()> {
        let array = self.array_local(&select.base)?;
        let extent = self.position_count(array.ty)?;
        if index < I256::ZERO || index >= I256::from(extent) {
            return Err(self.explain_type(
                SourceCheckCode::NoSuchSlot,
                format!(
                    "there is no slot {index} in `{root}`, an array of {}",
                    explain::counted(extent as usize, "element")
                ),
                explain::Support::Here("slots are counted from 0".to_owned()),
            ));
        }
        self.within_length(array, index)?;
        let slot = index.as_u32();
        let element = self.position_type(array.ty, slot)?;
        let value = self.evaluate(&assign.value, Some(element))?;
        let value = self.view_as(value, element)?;
        // Making the value may have moved the slot out, or the whole array.
        let array = self.array_local(&select.base)?;
        let owner = array
            .owner
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
        let old = self.array_child(array, slot)?;
        let taken = self.proof.owners[owner].owed.is_moved(slot);
        // A slot still holding a linear element would be overwritten, which drops it.
        if !taken && self.holds_linear(old) && !self.is_plain_array(element) {
            let detail = format!(
                "slot {slot} of `{root}` still holds a linear value, which this would drop"
            );
            return Err(self.explain(
                SourceCheckError::OverwriteLinear,
                SourceCheckCode::OverwriteLinear,
                detail,
                explain::Support::Fix("end it or move it out first".to_owned()),
            ));
        }
        // The array owes the value from here, as one built around it does.
        self.release(value)?;
        self.record_write(root, Vec::new())?;
        let at = self.proof.owners[owner]
            .slots
            .binary_search(&slot)
            .map_err(|_| Flaw::unexplained(SourceCheckError::Malformed))?;
        self.proof.owners[owner].children[at] = value;
        if taken {
            self.proof.owners[owner].owed.refill(slot);
            self.obligate(owner);
        }
        Ok(())
    }
}
