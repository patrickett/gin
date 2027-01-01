//! Memory a value owns at an address: `bytes [Byte; length]`, with `length` a field beside it.
//!
//! Such an array is held by the address it starts at and never copied, so moving it moves the
//! right to the memory. What the memory holds is what its type says: `bytes as [item; 1]` turns
//! bytes that hold no value into room for one `item`, with every slot moved out, and the same
//! cast turns room whose slots are all moved out back into bytes. An array that is lent is of
//! another kind (`value.borrow`, `Passing`), so neither cast reaches memory someone else owns.
use super::extents::Extent;
use super::*;

/// The most slots a cast makes: each is followed by itself.
const SLOTS_MAX: u32 = 64;

/// The array a cast is to, when `target` is written `[item; n]`.
pub(super) fn array_target(target: &Expression) -> Option<(&Expression, &Expression)> {
    let Expr::Array(array) = &target.value else {
        return None;
    };
    let [element] = array.elements.as_slice() else {
        return None;
    };
    Some((element, &array.length.as_ref()?.value))
}

impl<'a> Checker<'a> {
    pub(super) fn is_owned_memory(&self, value: Value) -> bool {
        let SourceType::Array { id } = value.ty else {
            return false;
        };
        self.module.instances[id as usize].head == CheckedSourceInstanceHead::Slice
            && value.borrow.is_none()
            && value.owner.is_some_and(|owner| {
                let owner = &self.proof.owners[owner];
                owner.memory && !owner.passing.borrows()
            })
    }

    /// Whether `ty` is an array held by its address whose elements are free to drop: owned, it may
    /// be given up without a word, which loses the memory and harms nothing. The record that holds
    /// it still has to be ended.
    pub(super) fn is_plain_memory(&self, ty: SourceType) -> bool {
        let SourceType::Array { id } = ty else {
            return false;
        };
        let instance = &self.module.instances[id as usize];
        instance.head == CheckedSourceInstanceHead::Slice
            && self.capability_of(instance.arguments[0]) == Capability::Unrestricted
    }

    /// Whether any eight bits are an `element`, which nothing has to end.
    fn is_byte(&mut self, element: SourceType) -> Result<bool> {
        Ok(self.is_open_domain(element)
            && self.domain_bounds_of(element) == Some((I256::ZERO, I256::from(255u32)))
            && self.claims_of(element).is_empty()
            && self
                .layout_of(element)?
                .is_some_and(|(size, _)| size == I256::ONE))
    }

    /// The local `value` of `value as [item; n]`, moved out of its name though its slots are
    /// empty: only such a cast takes an array none of whose slots hold anything.
    pub(super) fn emptied_memory(
        &mut self,
        value: &'a Expression,
        target: &'a Expression,
    ) -> Result<Option<Value>> {
        let Expr::Name(name) = &value.value else {
            return Ok(None);
        };
        if array_target(target).is_none() {
            return Ok(None);
        }
        let Some(index) = self.local_position(name)? else {
            return Ok(None);
        };
        let held = self.proof.names[index].1;
        let emptied = held
            .owner
            .is_some_and(|owner| !self.proof.owners[owner].owed.moved.is_empty());
        if !held.available || !emptied || !self.is_owned_memory(held) {
            return Ok(None);
        }
        self.move_guard(held, name)?;
        self.mark_moved(index, None);
        self.proof.names[index].1.available = false;
        Ok(Some(held))
    }

    /// `value as [item; n]`. `None` leaves any other cast to the ordinary rules.
    pub(super) fn memory_cast(
        &mut self,
        span: SpanId,
        value: Value,
        target: &'a Expression,
    ) -> Result<Option<Value>> {
        let Some((element, length)) = array_target(target) else {
            return Ok(None);
        };
        let whole = (I256::ZERO, I256::from(u64::MAX));
        let address =
            self.is_open_domain(value.ty) && self.domain_bounds_of(value.ty) == Some(whole);
        if !address && !self.is_owned_memory(value) {
            return Ok(None);
        }
        self.charge(4)?;
        let element = self.cast_target(element)?;
        let byte = self.is_byte(element)?;
        let count = self.memory_length(length)?;
        if address {
            self.require_acceptance(span, "owning the memory at an address")?;
            // What is there is the author's word, but no word follows a borrow into memory.
            self.layout_query(element, false)?;
            return self.memory(element, count).map(Some);
        }
        self.holds_nothing(value)?;
        self.same_size(value, count, element)?;
        self.give_up(value)?;
        let made = self.memory(element, count)?;
        if !byte {
            let slots = (count.lower == count.upper)
                .then(|| num_traits::ToPrimitive::to_u32(&count.lower))
                .flatten()
                .filter(|slots| *slots <= SLOTS_MAX);
            let (Some(slots), Some(owner)) = (slots, made.owner) else {
                return Err(self.explain(
                    SourceCheckError::Unsupported,
                    SourceCheckCode::NotSupported,
                    "room is made for a number of values known here".to_owned(),
                    explain::Support::Fix(format!("write a number up to {SLOTS_MAX}")),
                ));
            };
            self.proof.owners[owner].owed = obligation::Obligation::emptied(slots);
        }
        Ok(Some(made))
    }

    fn memory_length(&mut self, length: &'a Expression) -> Result<Value> {
        let count = self.relating(true, |checker| checker.expression(length))?;
        let count = self.domain_number(count)?;
        self.scalar(count)?;
        let count = self.ensure_identity(count)?;
        let count = self.scalar_facts(count)?;
        if count.lower < I256::ZERO {
            return Err(self.explain(
                SourceCheckError::Unproved,
                SourceCheckCode::LengthNotShown,
                "cannot prove the length of the memory is not negative".to_owned(),
                explain::Support::Fix("test it first, as in `when length >= 0`".to_owned()),
            ));
        }
        Ok(count)
    }

    /// `bytes as Address`, a number of type `ty`. Of memory held by a name it is one number however
    /// often it is asked for, since the memory does not move while the name holds it.
    pub(super) fn memory_start(&mut self, place: &'a Expression, ty: SourceType) -> Result<Value> {
        let held = match &place.value {
            Expr::Name(name) => self
                .local_position(name)?
                .map(|index| self.proof.names[index].1)
                .filter(|held| self.is_owned_memory(*held)),
            _ => None,
        };
        let Some(owner) = held.and_then(|held| held.owner) else {
            return self.fresh_value(ty);
        };
        if let Some(start) = self.proof.owners[owner].start
            && start.ty == ty
        {
            return Ok(start);
        }
        let start = self.fresh_value(ty)?;
        self.proof.owners[owner].start = Some(start);
        Ok(start)
    }

    /// `(front, back) as [byte; n]`: two pieces of owned memory as one, where `back` is proved to
    /// start at the address `front` ends at. Both names give up what they held.
    pub(super) fn join_memory(
        &mut self,
        pieces: &'a Expression,
        target: &'a Expression,
    ) -> Result<Option<Value>> {
        let Expr::Sequence(sequence) = &pieces.value else {
            return Ok(None);
        };
        let ([front, back], Some((element, length))) =
            (sequence.elements.as_slice(), array_target(target))
        else {
            return Ok(None);
        };
        self.charge(4)?;
        let element = self.cast_target(element)?;
        if !self.is_byte(element)? {
            return Err(self.explain(
                SourceCheckError::Type,
                SourceCheckCode::InvalidMemoryView,
                "only memory that holds no value is joined".to_owned(),
                explain::Support::Fix("join it as bytes".to_owned()),
            ));
        }
        let (front, front_start, front_length) = self.piece(front, element)?;
        let (back, back_start, back_length) = self.piece(back, element)?;
        if front.owner == back.owner {
            return Err(self.used_after_move("this memory".to_owned(), None));
        }
        let count = self.memory_length(length)?;
        let (end, total) = self.relating(true, |checker| -> Result<(Value, Value)> {
            Ok((
                checker.arithmetic(CheckedArithmetic::Add, front_start, front_length)?,
                checker.arithmetic(CheckedArithmetic::Add, front_length, back_length)?,
            ))
        })?;
        let (end, total) = (self.ensure_identity(end)?, self.ensure_identity(total)?);
        if !self.proved(BinaryOperator::Equal, end, back_start)? {
            return Err(self.explain(
                SourceCheckError::Unproved,
                SourceCheckCode::LengthNotShown,
                "cannot prove the second piece starts where the first ends".to_owned(),
                explain::Support::Fix(
                    "test it first: `first as Address` and its length against `second as Address`"
                        .to_owned(),
                ),
            ));
        }
        if !self.proved(BinaryOperator::Equal, total, count)? {
            return Err(self.explain(
                SourceCheckError::Unproved,
                SourceCheckCode::LengthNotShown,
                "cannot prove the joined memory is as long as both pieces".to_owned(),
                explain::Support::Fix("give it the sum of their lengths".to_owned()),
            ));
        }
        self.give_up(front)?;
        self.give_up(back)?;
        self.memory(element, count).map(Some)
    }

    /// A piece `join_memory` takes out of its name, the number it starts at and its length.
    fn piece(
        &mut self,
        piece: &'a Expression,
        element: SourceType,
    ) -> Result<(Value, Value, Value)> {
        let named = match &piece.value {
            Expr::Name(name) => self.local_position(name)?.map(|index| (name, index)),
            _ => None,
        };
        let held = named.map(|(name, index)| (name, index, self.proof.names[index].1));
        let Some((name, index, held)) = held.filter(|(_, _, held)| self.is_owned_memory(*held))
        else {
            return Err(self.explain(
                SourceCheckError::Type,
                SourceCheckCode::InvalidMemoryView,
                "only owned memory that has a name is joined".to_owned(),
                explain::Support::Fix("take both pieces out of what owns them first".to_owned()),
            ));
        };
        if !held.available {
            return Err(self.already_moved(name));
        }
        self.array_complete(held)?;
        if self.array_layout(held.ty)?.0 != element {
            return Err(self.element_still_there());
        }
        self.move_guard(held, name)?;
        let start = match held.owner.and_then(|owner| self.proof.owners[owner].start) {
            Some(start) => self.domain_number(start)?,
            None => self.fresh_value(address_type())?,
        };
        let start = self.ensure_identity(start)?;
        let length = self.length_of(held)?;
        self.mark_moved(index, None);
        Ok((held, start, length))
    }

    /// The number the memory `value` is as long as.
    fn length_of(&mut self, value: Value) -> Result<Value> {
        let (lower, upper) = self
            .view_length(value)?
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
        let mut length = Value::integer(lower, upper);
        length.identity = value
            .owner
            .and_then(|owner| self.proof.owners[owner].extent);
        Ok(length)
    }

    /// All of the memory `value` is another value's now.
    fn give_up(&mut self, value: Value) -> Result<()> {
        self.release(value)?;
        if let Some(owner) = value.owner {
            self.proof.owners[owner].owed.drained = true;
        }
        Ok(())
    }

    /// `count` elements of owned memory.
    fn memory(&mut self, element: SourceType, count: Value) -> Result<Value> {
        let ty = self.slice_type(element)?;
        let made = self.fresh_value(ty)?;
        let owner = made
            .owner
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
        self.proof.owners[owner].extent = count.identity;
        self.proof.owners[owner].memory = true;
        self.obligate(owner);
        Ok(made)
    }

    /// How many slots the memory `value` has, when that is a number known here.
    pub(super) fn slot_count(&mut self, value: Value) -> Result<Option<u32>> {
        if !self.is_owned_memory(value) {
            return Ok(None);
        }
        let length = self.view_length(value)?;
        Ok(length
            .filter(|(lower, upper)| lower == upper)
            .and_then(|(lower, _)| num_traits::ToPrimitive::to_u32(&lower)))
    }

    /// The memory has nothing in it that a change of its type would lose.
    fn holds_nothing(&mut self, value: Value) -> Result<()> {
        let (element, _) = self.array_layout(value.ty)?;
        if self.is_byte(element)? {
            return Ok(());
        }
        let owner = value
            .owner
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
        let moved = self.proof.owners[owner].owed.moved.len();
        if self
            .slot_count(value)?
            .is_some_and(|slots| slots as usize == moved)
        {
            return Ok(());
        }
        Err(self.element_still_there())
    }

    /// The `count` elements take exactly the bytes the memory `value` has.
    fn same_size(&mut self, value: Value, count: Value, element: SourceType) -> Result<()> {
        let (held, _) = self.array_layout(value.ty)?;
        let length = self.length_of(value)?;
        let before = self.bytes_of(length, held)?;
        let after = self.bytes_of(count, element)?;
        if self.proved(BinaryOperator::Equal, before, after)? {
            return Ok(());
        }
        let taken = self.type_phrase(element);
        Err(self.explain(
            SourceCheckError::Unproved,
            SourceCheckCode::LengthNotShown,
            format!(
                "cannot prove the memory is exactly as long as the array of {taken} it is to be"
            ),
            explain::Support::Fix("keep its length in a field equal to `#size` of it".to_owned()),
        ))
    }

    fn bytes_of(&mut self, count: Value, element: SourceType) -> Result<Value> {
        let size = self.layout_query(element, false)?;
        let one = |value: Value| value.lower == I256::ONE && value.upper == I256::ONE;
        let bytes = if one(size) {
            count
        } else if one(count) {
            size
        } else {
            self.relating(true, |checker| {
                checker.arithmetic(CheckedArithmetic::Multiply, count, size)
            })?
        };
        self.ensure_identity(bytes)
    }

    /// `bytes.[start; n]` of owned memory where a value is wanted: those elements, moved out.
    /// The parts are taken from the front on, each where the last one ended, so no two overlap;
    /// the whole is gone once they reach its end.
    pub(super) fn cut_memory(&mut self, select: &'a SelectExpression) -> Result<Option<Value>> {
        let (Expr::Name(name), Some(length)) = (&select.base.value, &select.length) else {
            return Ok(None);
        };
        let Some(index) = self.local_position(name)? else {
            return Ok(None);
        };
        let whole = self.proof.names[index].1;
        if !self.is_owned_memory(whole) {
            return Ok(None);
        }
        if !whole.available {
            return Err(self.already_moved(name));
        }
        let (Some(owner), Some(extent)) = (
            whole.owner,
            whole
                .owner
                .and_then(|owner| self.proof.owners[owner].extent),
        ) else {
            return Err(Flaw::unexplained(SourceCheckError::Type));
        };
        if !self.proof.owners[owner].owed.moved.is_empty() {
            return Err(self.slot_moved(owner, self.proof.owners[owner].owed.moved[0]));
        }
        self.move_guard(whole, name)?;
        let start = self.expression(&select.index)?;
        let start = self.domain_number(start)?;
        self.scalar(start)?;
        let start = self.ensure_identity(start)?;
        let count = self.relating(true, |checker| checker.expression(&length.value))?;
        let count = self.domain_number(count)?;
        self.scalar(count)?;
        let count = self.ensure_identity(count)?;
        let count = self.scalar_facts(count)?;
        let follows = match self.proof.owners[owner].owed.cut {
            Some(end) => self.proves_equal(start, Extent::Scalar(end))?,
            None => start.lower == I256::ZERO && start.upper == I256::ZERO,
        };
        if !follows {
            return Err(self.explain(
                SourceCheckError::Unproved,
                SourceCheckCode::IndexMayBeOutside,
                "cannot prove this part starts where the part before it ends".to_owned(),
                explain::Support::Fix("take the parts from 0 on, in order".to_owned()),
            ));
        }
        let end = if start.lower == I256::ZERO && start.upper == I256::ZERO {
            count
        } else {
            let sum = self.relating(true, |checker| {
                checker.arithmetic(CheckedArithmetic::Add, start, count)
            })?;
            self.ensure_identity(sum)?
        };
        if count.lower < I256::ZERO || !self.proves_at_most(end, Extent::Scalar(extent))? {
            return Err(self.explain(
                SourceCheckError::Unproved,
                SourceCheckCode::IndexMayBeOutside,
                "cannot prove this part is within the memory".to_owned(),
                explain::Support::Fix(
                    "test first that the start and the length together fit it".to_owned(),
                ),
            ));
        }
        self.charge_flow()?;
        self.proof.owners[owner].owed.cut = end.identity;
        if self.proves_equal(end, Extent::Scalar(extent))? {
            self.give_up(whole)?;
        }
        let (element, _) = self.array_layout(whole.ty)?;
        self.memory(element, count).map(Some)
    }

    /// Memory given away in parts is not used any more, even before the last part went.
    pub(super) fn memory_whole(&mut self, value: Value, name: &str) -> Result<()> {
        let cut = value
            .owner
            .is_some_and(|owner| self.proof.owners[owner].owed.cut.is_some());
        if cut {
            return Err(self.already_moved(name));
        }
        Ok(())
    }

    /// A field that owns memory is given memory: an array made here is on the stack, and one
    /// that is lent is someone else's.
    pub(super) fn owns_its_memory(&mut self, schema: usize, children: &[Value]) -> Result<()> {
        for (index, child) in children.iter().enumerate() {
            let field = &self.module.layouts[schema].schema.fields[index];
            if !field.owns_memory() || self.is_owned_memory(*child) {
                continue;
            }
            let detail = format!(
                "`{}` owns its memory, and this is not memory given up",
                field.name
            );
            return Err(self.explain(
                SourceCheckError::Type,
                SourceCheckCode::InvalidMemoryView,
                detail,
                explain::Support::Fix(
                    "write `ref` or `mut` before the array in the type".to_owned(),
                ),
            ));
        }
        Ok(())
    }
}
