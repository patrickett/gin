//! `look(pair.[0])`: one element of an array lent to a `ref` or `mut` parameter where it lives.
//! Nothing is taken out of the array, so it still owes the element, and a borrowed array can lend
//! one too. For a `ref`, an element that may be copied is given as a copy, as any read of it is,
//! unless the call is given its address: what it hands back may be a borrow of the element.
//! `pair.[0].n` lends the element for as long as it takes to read the field, and
//! `look(pair.[0].inner)` lends the field.
//!
//! A call reads what it was lent, and writes a `mut` back, once every argument is worked out. So
//! no later argument may use it up, write it, or lend it `mut` in its turn.
use super::places::Element;
use super::*;

/// The places lent `mut` or written so far, and how many there were when each argument
/// lent since was lent. Kept through every path checked: a write on any of them counts.
#[derive(Default)]
pub(super) struct Lending<'a> {
    written: Vec<calls::LentPart<'a>>,
    since: std::collections::HashMap<SpanId, usize>,
    /// The owner of the element each argument lent is, or lies in.
    elements: std::collections::HashMap<SpanId, Option<usize>>,
}

/// Whether two places share something: one is the other or lies inside it, unless both are parts
/// of the same array that are written apart.
pub(super) fn overlap(
    (path, elements): &calls::LentPart<'_>,
    (other, other_elements): &calls::LentPart<'_>,
) -> bool {
    let apart = path == other
        && matches!(
            (elements, other_elements),
            (Some((start, end)), Some((other_start, other_end)))
                if end <= other_start || other_end <= start
        );
    !apart && (path.starts_with(other) || other.starts_with(path))
}

impl<'a> Checker<'a> {
    pub(super) fn note_lent(&mut self, place: &'a Expression, exclusive: bool) -> Result<()> {
        if exclusive {
            self.note_written(place)?;
        }
        let lending = &mut self.module.lending;
        lending.since.insert(place.span_id, lending.written.len());
        Ok(())
    }

    pub(super) fn note_written(&mut self, place: &'a Expression) -> Result<()> {
        if let Some(part) = self.lent_part(place)? {
            self.module.lending.written.push(part);
        }
        Ok(())
    }

    /// Whether `argument` is an element lent rather than read: to a `mut` any is, to a `ref` one
    /// that would have to be moved out to be a value, or whose address is given (`addressed`). So
    /// is a field of one, to a `ref`.
    pub(super) fn is_lent_element(
        &mut self,
        argument: &'a Expression,
        exclusive: bool,
        addressed: bool,
    ) -> Result<bool> {
        let Some(element) = Place::of(argument).element() else {
            return Ok(false);
        };
        // What a call leaves in an element lent `mut` is put back where the argument says.
        if exclusive && !matches!(argument.value, Expr::Select(_)) {
            return Ok(false);
        }
        // A linear field is of a linear element.
        Ok(self.element_type(argument)?.is_some_and(|ty| {
            exclusive || addressed || self.capability_of(ty) != Capability::Unrestricted
        }))
    }

    /// The type of an element of an array held in a place, or of a field below one. Its index is
    /// not worked out.
    pub(super) fn element_type(&mut self, place: &'a Expression) -> Result<Option<SourceType>> {
        let Some(Element { select, fields, .. }) = Place::of(place).element() else {
            return Ok(None);
        };
        let array = match &select.base.value {
            // Reading the whole array would refuse one with another slot moved out.
            Expr::Name(name) => match self.local_position(name)? {
                Some(index) => self.proof.names[index].1.ty,
                None => return Ok(None),
            },
            _ if self.is_place(&select.base)? => self.project_place(&select.base)?.ty,
            // An element of a row. One of a constant is a copy.
            _ if self.is_place(Place::of(&select.base).whole_array().0)? => {
                match self.row_type(&select.base)? {
                    Some(row) => row,
                    None => return Ok(None),
                }
            }
            _ => return Ok(None),
        };
        if !matches!(array, SourceType::Array { .. }) {
            return Ok(None);
        }
        let (mut ty, _) = self.array_layout(array)?;
        // A row is a place of its own (`rows.rs`).
        if matches!(ty, SourceType::Array { .. }) {
            return Ok(None);
        }
        for field in fields {
            let SourceType::Aggregate { id } = ty else {
                return Ok(None);
            };
            ty = match self.field_index(id, &field.value) {
                Ok(index) => self.instance_fields(id)?[index],
                Err(flaw) if flaw == SourceCheckError::UnknownName => return Ok(None),
                Err(error) => return Err(error),
            };
        }
        Ok(Some(ty))
    }

    /// `pair.[0].n` where the element would have to be moved out to be a value and the field may
    /// be copied: the field, read where it is.
    pub(super) fn element_field(&mut self, expression: &'a Expression) -> Result<Option<Value>> {
        let Some(element) = Place::of(expression).element() else {
            return Ok(None);
        };
        if !self.is_lent_element(element.place, false, false)? {
            return Ok(None);
        }
        match self.element_type(expression)? {
            Some(ty) if self.capability_of(ty) == Capability::Unrestricted => {
                self.work_out_indexes(expression)?;
                self.lend_element(expression, false).map(Some)
            }
            _ => Ok(None),
        }
    }

    /// Lend the element `expression` names, or the field of one.
    pub(super) fn lend_element(
        &mut self,
        expression: &'a Expression,
        exclusive: bool,
    ) -> Result<Value> {
        let Element {
            place,
            select,
            fields,
        } = Place::of(expression)
            .element()
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
        let mut value = self.lend_whole_element(place, select, exclusive)?;
        let lending = &mut self.module.lending;
        lending.elements.insert(expression.span_id, value.owner);
        for field in fields {
            self.name(field)?;
            value = self.projection_value(value, field)?;
            value = self.scalar_facts(value)?;
        }
        Ok(value)
    }

    fn lend_whole_element(
        &mut self,
        expression: &'a Expression,
        select: &'a SelectExpression,
        exclusive: bool,
    ) -> Result<Value> {
        let index = self.index_value(&select.index)?;
        let index = self.index_number(index)?;
        let place = Place::of(expression);
        if let Some(root) = place.name()
            && let Some(position) = self.local_position(root)?
        {
            let path = place.field_names();
            self.lend_guard(self.proof.names[position].1, root, exclusive, &path)?;
        }
        if index.lower == index.upper && matches!(select.base.value, Expr::Name(_)) {
            let array = self.array_local(&select.base)?;
            if let SourceType::Array { id } = array.ty
                && matches!(
                    self.module.instances[id as usize].head,
                    CheckedSourceInstanceHead::Array { .. }
                )
            {
                return self.lend_slot(array, index.lower);
            }
        }
        // Which element it is is not known, so every one of them must be there.
        let array = self.project_place(&select.base)?;
        self.prove_within(index, array)?;
        let (element, _) = self.array_layout(array.ty)?;
        let value = self.fresh_value(element)?;
        if let Some(owner) = value.owner {
            self.proof.owners[owner].owed.drained = true;
            self.proof.owners[owner].passing = if exclusive {
                calls::Passing::Mut
            } else {
                calls::Passing::Ref
            };
        }
        Ok(value)
    }

    fn lend_slot(&mut self, array: Value, index: I256) -> Result<Value> {
        if index < I256::ZERO || index >= I256::from(self.position_count(array.ty)?) {
            let detail = format!("there is no slot {index} in this array");
            let support = explain::Support::Here("slots are counted from 0".to_owned());
            return Err(self.explain(
                SourceCheckError::Type,
                SourceCheckCode::NoSuchSlot,
                detail,
                support,
            ));
        }
        let slot = index.as_u32();
        let owner = array
            .owner
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
        if self.proof.owners[owner].owed.is_moved(slot) {
            return Err(self.slot_moved(owner, slot));
        }
        let element = self.array_child(array, slot)?;
        let passing = self.proof.owners[owner].passing;
        if let Some(lent) = element.owner
            && passing.borrows()
        {
            self.proof.owners[lent].passing = passing;
        }
        self.scalar_facts(element)
    }

    /// The slot of the array `base` that holds `lent` holds something else now. `false` when it is
    /// not known to be one slot of it.
    pub(super) fn forget_slot(&mut self, base: &'a Expression, lent: Value) -> Result<bool> {
        if !matches!(base.value, Expr::Name(_)) || !self.holds_linear(lent) {
            return Ok(false);
        }
        let array = self.array_local(base)?;
        let owner = array
            .owner
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
        self.charge(self.proof.owners[owner].children.len())?;
        let Some(at) = self.proof.owners[owner]
            .children
            .iter()
            .position(|child| child.owner == lent.owner)
        else {
            return Ok(false);
        };
        let element = self.position_type(array.ty, self.proof.owners[owner].slots[at])?;
        let changed = self.input_value(element)?;
        self.proof.owners[owner].children[at] = changed;
        Ok(true)
    }

    /// An argument written after a lent one may not have used it up or written it.
    pub(super) fn still_lent(
        &mut self,
        arguments: &[(&'a Expression, SourceType)],
        passing: &[calls::Passing],
    ) -> Result<()> {
        if arguments.len() < 2 {
            return Ok(());
        }
        for ((argument, _), passing) in arguments.iter().zip(passing) {
            if !passing.borrows() {
                continue;
            }
            let Some(root) = Place::of(argument).name() else {
                continue;
            };
            let Some(index) = self.local_position(root)? else {
                continue;
            };
            let held = self.proof.names[index].1;
            let element = self.module.lending.elements.get(&argument.span_id);
            let element = element.copied().flatten();
            let taken = held.owner.is_some_and(|owner| {
                let record = &self.proof.owners[owner];
                record.owed.moved.iter().any(|slot| {
                    let child = record.slots.binary_search(slot).ok();
                    let child = child.and_then(|at| record.children[at].owner);
                    // Lent one known slot, only that slot matters.
                    let only = element.is_some()
                        && record.children.iter().any(|child| child.owner == element);
                    !only || child == element
                })
            });
            if !held.available || taken {
                let detail =
                    format!("`{root}` is lent to this call, and a later argument uses it up");
                return Err(self
                    .explain(
                        SourceCheckError::UseAfterMove,
                        SourceCheckCode::UseAfterMove,
                        detail,
                        explain::Support::Fix(
                            "work that argument out in a statement of its own".to_owned(),
                        ),
                    )
                    .at(argument.span_id));
            }
            let Some(&since) = self.module.lending.since.get(&argument.span_id) else {
                continue;
            };
            if since == self.module.lending.written.len() {
                continue;
            }
            let Some(part) = self.lent_part(argument)? else {
                continue;
            };
            let later = &self.module.lending.written[since..];
            let written = later.iter().any(|written| overlap(&part, written));
            self.charge(self.module.lending.written.len() - since)?;
            if written {
                let detail =
                    format!("`{root}` is lent to this call, and a later argument changes it");
                return Err(self
                    .explain(
                        SourceCheckError::BorrowConflict,
                        SourceCheckCode::BorrowConflict,
                        detail,
                        explain::Support::Fix(
                            "work that argument out in a statement of its own".to_owned(),
                        ),
                    )
                    .at(argument.span_id));
            }
        }
        Ok(())
    }
}
