//! Dependent extents: `data [element; len]` with `len` a sibling field.
//!
//! The type of such a field is an array of the `Slice` head: its extent is not part of the
//! type but a property of each value, kept in `Owner::extent` as the identity of the number it
//! equals. A record's `data` child gets the identity of its `len` child when the record is
//! materialized, so `self.len` read twice and `index < self.len` talk about one number, and the
//! ordinary fact machinery (`entails`) proves `index < len`. `base.[0; n]` makes a slice whose
//! extent is `n`, after proving `n` fits the source.
//!
//! v1 limits: a slice starts at the constant `0`; elements read through a slice are fresh
//! unknown values of the (unrestricted) element type; only slices of borrowed arrays (or any
//! `Slice` value) are indexed by a variable, so owned fixed arrays keep their exact slots.
use super::*;
use state::Part;

/// How long an array value is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Extent {
    /// Known from the type.
    Const(u32),
    /// Equal to the number with this identity.
    Scalar(u32),
}

impl<'a> Checker<'a> {
    /// The contents of the text literal `written`, its escapes read.
    pub(super) fn text_contents(&mut self, written: &'a str) -> Result<Cow<'a, str>> {
        quoted(written).ok_or_else(|| {
            let detail = format!(
                "{written} has a backslash that starts no escape: a text has `\\n`, `\\r`, `\\t`, `\\0`, `\\\\`, `\\\"` and `\\'`"
            );
            self.explain(SourceCheckError::Unsupported, SourceCheckCode::InvalidEscape, detail, explain::Support::Fix("write `\\\\` for a backslash".to_owned()))
        })
    }

    /// What the text `expression` says: a literal's contents, or for `#target` the triple the
    /// program is compiled for.
    pub(super) fn written_text(&mut self, expression: &'a Expression) -> Result<Cow<'a, str>> {
        let Expr::Query { name, .. } = &expression.value else {
            let written = literal_spelling(expression)?;
            return self.text_contents(written);
        };
        self.name(name)?;
        self.charge(self.target.len() + 1)?;
        Ok(Cow::Owned(self.target.clone()))
    }

    pub(super) fn slice_type(&mut self, element: SourceType) -> Result<SourceType> {
        self.intern_instance(CheckedSourceInstanceHead::Slice, vec![element])
    }

    /// Whether `ty` is written `[element; name]` with `name` a sibling field (not a type
    /// parameter). Uncharged: it only looks at the shape.
    pub(super) fn names_sibling_length(
        ty: &Expression,
        scope: &[(&str, SourceType)],
        siblings: &[&str],
    ) -> bool {
        let Expr::Array(array) = &ty.value else {
            return false;
        };
        let Some(ArrayLength { value, .. }) = &array.length else {
            return false;
        };
        let Expr::Name(name) = &value.value else {
            return false;
        };
        !scope.iter().any(|(other, _)| other == name) && siblings.iter().any(|other| other == name)
    }

    /// `[element; len]` where `len` names a field of the same record: the element type and the
    /// sibling's position. `None` when `ty` is not written that way.
    pub(super) fn dependent_array(
        &mut self,
        ty: &'a Expression,
        scope: &[(&'a str, SourceType)],
        siblings: &[&str],
    ) -> Result<Option<(SourceType, u32)>> {
        let Expr::Array(array) = &ty.value else {
            return Ok(None);
        };
        let Some(length) = &array.length else {
            return Ok(None);
        };
        let Expr::Name(name) = &length.value.value else {
            return Ok(None);
        };
        if scope.iter().any(|(other, _)| *other == name) {
            return Ok(None);
        }
        let Some(position) = siblings.iter().position(|other| *other == name) else {
            return Ok(None);
        };
        if array.elements.len() != 1 {
            return Err(Flaw::unexplained(SourceCheckError::Type));
        }
        let element = self.resolve_type(&array.elements[0], scope)?;
        Ok(Some((self.slice_type(element)?, position as u32)))
    }

    /// Every dependent array names an integer field of its record.
    pub(super) fn check_length_fields(&mut self, fields: &[CheckedSourceField]) -> Result<()> {
        for field in fields {
            if let Some(position) = field.length {
                let sibling = fields
                    .get(position as usize)
                    .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
                // A number, or a named integer domain (`len Length`): then the length is the
                // number the domain holds.
                let named_domain = matches!(sibling.ty, SourceType::Aggregate { id }
                    if self.module.layouts[self.module.instances[id as usize].schema()].schema.kind
                        == AggregateKind::Domain);
                if !matches!(sibling.ty, SourceType::Integer { .. }) && !named_domain {
                    let detail = format!(
                        "`{}` is the length of `{}` but is not a number",
                        sibling.name, field.name
                    );
                    return Err(self.explain(
                        SourceCheckError::Type,
                        SourceCheckCode::InvalidLength,
                        detail,
                        explain::Support::Fix("declare it as a number".to_owned()),
                    ));
                }
            }
        }
        Ok(())
    }

    /// Give each dependent array of a record the identity of its length child. A length known
    /// exactly has none of its own, so it is given one.
    pub(super) fn set_input_extents(&mut self, id: u32, children: &[Value]) -> Result<()> {
        let schema = self.module.instances[id as usize].schema();
        for (index, child) in children.iter().enumerate() {
            let Some(position) = self.module.layouts[schema].schema.fields[index].length else {
                continue;
            };
            // A length held in a named domain is the number inside it.
            let length = *children
                .get(position as usize)
                .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
            let length = self.domain_number(length)?;
            let length = self.ensure_identity(length)?;
            if let Some(owner) = child.owner {
                let owned = self.module.layouts[schema].schema.fields[index].owns_memory();
                self.proof.owners[owner].extent = length.identity;
                self.proof.owners[owner].memory = owned;
            }
        }
        Ok(())
    }

    /// The bounds of the length of `value` when it is a view: an array whose length belongs to
    /// the value and not to its type.
    pub(super) fn view_length(&mut self, value: Value) -> Result<Option<(I256, I256)>> {
        let SourceType::Array { id } = value.ty else {
            return Ok(None);
        };
        if self.module.instances[id as usize].head != CheckedSourceInstanceHead::Slice {
            return Ok(None);
        }
        let Some(identity) = value
            .owner
            .and_then(|owner| self.proof.owners[owner].extent)
        else {
            return Ok(None);
        };
        self.scalar_bounds(identity).map(Some)
    }

    /// A view going where `[element; n]` is expected is one when its length is proved to be `n`.
    pub(super) fn view_of_length(
        &mut self,
        mut value: Value,
        expected: SourceType,
    ) -> Result<Value> {
        let (SourceType::Array { id: wanted }, SourceType::Array { id: held }) =
            (expected, value.ty)
        else {
            return Ok(value);
        };
        let wanted = &self.module.instances[wanted as usize];
        let held = &self.module.instances[held as usize];
        if held.head != CheckedSourceInstanceHead::Slice || held.arguments[0] != wanted.arguments[0]
        {
            return Ok(value);
        }
        let fits = match wanted.head {
            CheckedSourceInstanceHead::Array { extent } => {
                let extent = I256::from(extent);
                self.view_length(value)? == Some((extent, extent))
            }
            CheckedSourceInstanceHead::Sized => {
                let number = wanted.arguments[1];
                self.is_as_long_as(value, number)?
            }
            _ => false,
        };
        if fits {
            value.ty = expected;
        }
        Ok(value)
    }

    /// Whether the view `value` is proved to be as long as the number parameter `number`.
    fn is_as_long_as(&mut self, value: Value, number: SourceType) -> Result<bool> {
        let Some(length) = self
            .is_number_generic(number)
            .and_then(|number| number.value)
        else {
            return Ok(false);
        };
        let extent = self.extent_of(value)?;
        self.proves_equal(length, extent)
    }

    /// The type of `[element; n]` a view given for one is, where its length is known while
    /// checking: the length it was sliced to, written with number parameters, or the number
    /// parameter or the number it is proved to be.
    pub(super) fn measured_view(
        &mut self,
        argument: &'a Expression,
        value: Value,
    ) -> Result<Option<SourceType>> {
        let Some((lower, upper)) = self.view_length(value)? else {
            return Ok(None);
        };
        let (element, _) = self.array_layout(value.ty)?;
        let scope = self.generic_scope();
        if let Expr::Select(select) = &argument.value
            && let Some(length) = &select.length
            && self.names_a_number(&length.value, &scope)
        {
            match self.length_type(&length.value, &scope) {
                Ok(number) => return self.sized_array(element, number).map(Some),
                Err(Flaw {
                    kind: SourceCheckError::Budget,
                    ..
                }) => return Err(Flaw::unexplained(SourceCheckError::Budget)),
                // Not a sum of number parameters: what is proved of it may still do.
                Err(_) => {}
            }
        }
        if lower == upper {
            let number = SourceType::Integer { lower, upper };
            return self.apply_sized(&[element, number]);
        }
        self.charge(self.proof.numbers.len() + 1)?;
        for index in 0..self.proof.numbers.len() {
            let number = SourceType::Generic {
                index: self.proof.numbers[index].index,
            };
            if self.is_as_long_as(value, number)? {
                return self.sized_array(element, number).map(Some);
            }
        }
        Ok(None)
    }

    pub(super) fn extent_of(&mut self, value: Value) -> Result<Extent> {
        self.charge(1)?;
        let SourceType::Array { id } = value.ty else {
            return Err(Flaw::unexplained(SourceCheckError::Type));
        };
        if let Some(identity) = value
            .owner
            .and_then(|owner| self.proof.owners[owner].extent)
        {
            return Ok(Extent::Scalar(identity));
        }
        match self.module.instances[id as usize].head {
            CheckedSourceInstanceHead::Array { extent } => Ok(Extent::Const(extent)),
            _ => Err(Flaw::unexplained(SourceCheckError::Unsupported)),
        }
    }

    fn scalar_bounds(&mut self, identity: u32) -> Result<(I256, I256)> {
        self.charge(1)?;
        self.proof
            .scalars
            .get(identity)
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))
    }

    /// Whether `number < extent` is known.
    pub(super) fn proves_below(&mut self, number: Value, extent: Extent) -> Result<bool> {
        let number = self.scalar_facts(number)?;
        match extent {
            Extent::Const(length) => Ok(number.upper < I256::from(length)),
            Extent::Scalar(identity) => {
                let (lower, _) = self.scalar_bounds(identity)?;
                if number.upper < lower {
                    return Ok(true);
                }
                match number.identity {
                    Some(own) => Ok(self.entails(BinaryOperator::Less, own, identity)?
                        || self.linear_entails(BinaryOperator::Less, own, identity)?),
                    None => Ok(false),
                }
            }
        }
    }

    /// An index known exactly, into an array whose length is a number of the value and not of its
    /// type: that number has to be proved above it.
    pub(super) fn within_length(&mut self, array: Value, index: I256) -> Result<()> {
        let SourceType::Array { id } = array.ty else {
            return Ok(());
        };
        if matches!(
            self.module.instances[id as usize].head,
            CheckedSourceInstanceHead::Array { .. }
        ) {
            return Ok(());
        }
        self.prove_within(Value::integer(index, index), array)
    }

    /// Works out each index `place` steps through, from the first, and keeps what it came to.
    /// Finding the place reads it from there, however often the place is gone through: an index
    /// that calls something is run once, and one that a later index changes stays what it was.
    /// Each time the place is reached, this comes first.
    pub(super) fn work_out_indexes(&mut self, place: &'a Expression) -> Result<()> {
        let visiting = self.visiting;
        for select in Place::of(place).selects() {
            self.keep_index(&select.index, self.proof.relate_always)?;
            if let Some(length) = &select.length {
                // `m - 1` is kept as what it is of `m`, so it can be proved to be a length written
                // so.
                let relate = self.proof.relate_always
                    || self.names_a_number(&length.value, &self.generic_scope());
                self.keep_index(&length.value, relate)?;
            }
        }
        self.visiting = visiting;
        Ok(())
    }

    fn keep_index(&mut self, index: &'a Expression, relate: bool) -> Result<()> {
        // A name is read where it is: what it holds is not used up.
        let value = match places::ungrouped(index).value {
            Expr::Name(_) | Expr::Literal(..) => self.expression(index)?,
            _ => self.relating(relate, |checker| checker.evaluate(index, None))?,
        };
        self.proof.indexes.insert(std::ptr::from_ref(index), value);
        Ok(())
    }

    /// What an index, or the length of a slice, came to when its place was reached.
    pub(super) fn index_value(&mut self, index: &'a Expression) -> Result<Value> {
        let kept = self.proof.indexes.get(&std::ptr::from_ref(index)).copied();
        kept.ok_or_else(|| {
            self.miswritten(
                SourceCheckError::Unsupported,
                SourceCheckCode::NotSupported,
                "this index is not worked out here",
                "bind the element to a name first",
            )
            .at(index.span_id)
        })
    }

    /// The number an index is. A linear domain keeps its number to its own methods.
    pub(super) fn index_number(&mut self, index: Value) -> Result<Value> {
        let index = self.open_number(index)?;
        let index = self.scalar_facts(index)?;
        self.scalar(index)?;
        Ok(index)
    }

    /// Refuse `index` unless `0 <= index < length of array` is known.
    pub(super) fn prove_within(&mut self, index: Value, array: Value) -> Result<()> {
        let extent = self.extent_of(array)?;
        if index.lower >= I256::ZERO && self.proves_below(index, extent)? {
            return Ok(());
        }
        let detail = "cannot prove the index is within the array".to_owned();
        Err(self.explain(
            SourceCheckError::Unproved,
            SourceCheckCode::IndexMayBeOutside,
            detail,
            explain::Support::test_index(),
        ))
    }

    /// Whether `number <= extent` is known.
    pub(super) fn proves_at_most(&mut self, number: Value, extent: Extent) -> Result<bool> {
        let number = self.scalar_facts(number)?;
        match extent {
            Extent::Const(length) => Ok(number.upper <= I256::from(length)),
            Extent::Scalar(identity) => {
                let (lower, _) = self.scalar_bounds(identity)?;
                if number.upper <= lower {
                    return Ok(true);
                }
                match number.identity {
                    Some(own) if own == identity => Ok(true),
                    Some(own) => Ok(self.entails(BinaryOperator::LessOrEqual, own, identity)?
                        || self.linear_entails(BinaryOperator::LessOrEqual, own, identity)?),
                    None => Ok(false),
                }
            }
        }
    }

    /// Whether `length` is known to be exactly `extent`.
    pub(super) fn proves_equal(&mut self, length: Value, extent: Extent) -> Result<bool> {
        let length = self.scalar_facts(length)?;
        match extent {
            Extent::Const(count) => {
                Ok(length.lower == length.upper && length.lower == I256::from(count))
            }
            Extent::Scalar(identity) => {
                if length.identity == Some(identity) {
                    return Ok(true);
                }
                let (lower, upper) = self.scalar_bounds(identity)?;
                if lower == upper && length.lower == length.upper && length.lower == lower {
                    return Ok(true);
                }
                match length.identity {
                    Some(own) => Ok(self.entails(BinaryOperator::Equal, own, identity)?
                        || self.linear_entails(BinaryOperator::Equal, own, identity)?),
                    None => Ok(false),
                }
            }
        }
    }

    /// A record's dependent arrays are as long as the sibling fields say.
    pub(super) fn lengths_agree(&mut self, schema: usize, children: &[Value]) -> Result<()> {
        for index in 0..children.len() {
            let Some(position) = self.module.layouts[schema].schema.fields[index].length else {
                continue;
            };
            let field = self.module.layouts[schema].schema.fields[index]
                .name
                .clone();
            let length = self.module.layouts[schema].schema.fields[position as usize]
                .name
                .clone();
            let extent = self.extent_of(children[index])?;
            let held = self.domain_number(children[position as usize])?;
            if !self.proves_equal(held, extent)? {
                let detail = format!("`{field}` is not proved to have length `{length}`");
                return Err(self.explain(
                    SourceCheckError::Type,
                    SourceCheckCode::LengthNotShown,
                    detail,
                    explain::Support::Fix("give the length of that array itself".to_owned()),
                ));
            }
        }
        Ok(())
    }

    /// `base.[0; n]` lent where a borrow is declared: borrow the array `base` and view its first
    /// `n` elements. The loan is on the whole of `base`'s root.
    pub(super) fn slice_handle(
        &mut self,
        select: &'a SelectExpression,
        exclusive: bool,
    ) -> Result<(Value, Part)> {
        let length = select
            .length
            .as_ref()
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Unsupported))?;
        let start = self.index_value(&select.index)?;
        let start = self.open_number(start)?;
        self.scalar(start)?;
        if start.lower < I256::ZERO {
            let detail = "the start of a sub-view is not shown to be at least 0".to_owned();
            return Err(self.explain(
                SourceCheckError::Unproved,
                SourceCheckCode::IndexMayBeOutside,
                detail,
                explain::Support::Fix("test it first, as in `when start >= 0`".to_owned()),
            ));
        }
        let zero = start.lower == I256::ZERO && start.upper == I256::ZERO;
        let count = self.index_value(&length.value)?;
        let count = self.open_number(count)?;
        self.scalar(count)?;
        let count = self.ensure_identity(count)?;
        let count = self.scalar_facts(count)?;
        // The sub-view ends inside the array: `start + count <= extent`, related to its operands.
        let reach = if zero {
            count
        } else {
            let start = self.ensure_identity(start)?;
            let sum = self.relating(true, |checker| {
                checker.arithmetic(CheckedArithmetic::Add, start, count)
            })?;
            self.ensure_identity(sum)?
        };
        let (source, part) = self.lend_part(&select.base, exclusive, (start, reach))?;
        let Some(handle) = source.borrow else {
            let kind = SourceCheckError::Unsupported;
            return Err(self.not_an_array(kind, source.ty, select.base.span_id));
        };
        let SourceType::Array { .. } = source.ty else {
            return Err(self.not_an_array(SourceCheckError::Type, source.ty, select.base.span_id));
        };
        let extent = self.extent_of(source)?;
        if count.lower < I256::ZERO || !self.proves_at_most(reach, extent)? {
            let detail = "cannot prove the slice length is within the array".to_owned();
            return Err(self.explain(
                SourceCheckError::Unproved,
                SourceCheckCode::IndexMayBeOutside,
                detail,
                explain::Support::Fix(
                    "test first that the start and the length together fit the array".to_owned(),
                ),
            ));
        }
        let (element, _) = self.array_layout(source.ty)?;
        let ty = self.slice_type(element)?;
        let mut value = self.fresh_value(ty)?;
        let owner = value
            .owner
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
        self.proof.owners[owner].extent = count.identity;
        self.proof.owners[owner].passing = if exclusive {
            calls::Passing::Mut
        } else {
            calls::Passing::Ref
        };
        value.borrow = Some(handle);
        Ok((value, part))
    }

    /// Lend `base` for the elements of `part` only. Of a part of a part, the inner one counts: it
    /// is the one written in terms of the array the loan is on.
    pub(super) fn lend_part(
        &mut self,
        base: &'a Expression,
        exclusive: bool,
        part: Part,
    ) -> Result<(Value, Part)> {
        let outer = self.proof.part.replace(part);
        let lent = self.lend_place(base, exclusive);
        self.proof.part = outer;
        let (source, inner) = lent?;
        Ok((source, inner.unwrap_or(part)))
    }

    /// `base.[index]` on a borrowed or sliced array: a read of one element, accepted when
    /// `0 <= index < extent` is proved. The element is a fresh unknown value of its type.
    pub(super) fn dynamic_select(
        &mut self,
        select: &'a SelectExpression,
        index: Value,
    ) -> Result<Value> {
        let array = self.project_place(&select.base)?;
        let SourceType::Array { id } = array.ty else {
            {
                let detail = "only an array has elements to read".to_owned();
                let support =
                    explain::Support::Here(format!("this is {}", self.type_phrase(array.ty)));
                return Err(self.explain(
                    SourceCheckError::Unsupported,
                    SourceCheckCode::NotAnArray,
                    detail,
                    support,
                ));
            }
        };
        let dynamic = matches!(
            self.module.instances[id as usize].head,
            CheckedSourceInstanceHead::Slice
                | CheckedSourceInstanceHead::Sized
                | CheckedSourceInstanceHead::Array { .. }
        ) || array.borrow.is_some()
            || array
                .owner
                .is_some_and(|owner| self.proof.owners[owner].passing.borrows());
        if !dynamic {
            return Err(Flaw::unexplained(SourceCheckError::Unsupported));
        }
        self.element_at(array, index)
    }

    /// The element of `array` at `index`, proved to be within it: a fresh unknown value.
    pub(super) fn element_at(&mut self, array: Value, index: Value) -> Result<Value> {
        let (element, _) = self.array_layout(array.ty)?;
        if self.capability_of(element) != Capability::Unrestricted {
            // A linear element cannot be copied out of a borrowed array.
            return Err(self.linear_element(array));
        }
        let index = self.scalar_facts(index)?;
        self.prove_within(index, array)?;
        self.fresh_value(element)
    }
}

impl<'a> Checker<'a> {
    /// `#unchecked(address as ref [item; n])` (or `mut`): the array of `n` elements that
    /// starts at `address`. The one trusted step from a number-derived origin to an array; the
    /// rest of the program indexes it with the ordinary bounds proof (`index < n`).
    ///
    /// * the address is read from a place (a field of the receiver, a local), and the array
    ///   holds a loan on that place's root, so a result that returns it keeps the root borrowed;
    /// * the address is a plain value and the place is only read: a `mut` view writes the memory
    ///   behind the address, never the place, so any place an address can be read from may be
    ///   viewed `mut` (`view_handle`);
    /// * the source is an unrestricted domain over a number (an origin), never a plain number
    ///   or a linear domain;
    /// * `n` is a number in scope; the array's extent is that number.
    ///
    /// `None` leaves any other cast to the ordinary rules.
    pub(super) fn view_cast(
        &mut self,
        expression: &'a Expression,
        value: &'a Expression,
        target: &'a Expression,
    ) -> Result<Option<Value>> {
        let Expr::PrefixedType(prefixed) = &target.value else {
            return Ok(None);
        };
        let Expr::Array(array) = &prefixed.target.value else {
            return Ok(None);
        };
        if !matches!(
            prefixed.keyword.value,
            TypePrefixKind::Ref | TypePrefixKind::Mut
        ) || prefixed.group.is_some()
            || array.length.is_none()
            || array.elements.len() != 1
        {
            return Ok(None);
        }
        let Expr::Cast { .. } = &expression.value else {
            return Ok(None);
        };
        let exclusive = prefixed.keyword.value == TypePrefixKind::Mut;
        self.charge(4)?;
        self.require_acceptance(expression.span_id, "viewing an address as an array")?;
        if !self.is_place(value)? {
            let detail =
                "the address of a view is read from a place, so the view can borrow it".to_owned();
            return Err(self.explain(
                SourceCheckError::Unsupported,
                SourceCheckCode::NotAPlace,
                detail,
                explain::Support::Fix("bind the address to a name first".to_owned()),
            ));
        }
        let source = self.project_place(value)?;
        let origin = match source.ty {
            ty if self.is_open_domain(ty) => {
                self.capability_of(ty) == Capability::Unrestricted
                    && self.domain_bounds_of(ty).is_some_and(|(lower, upper)| {
                        lower >= I256::ZERO && upper <= I256::from(u64::MAX)
                    })
            }
            _ => false,
        };
        if !origin {
            let detail =
                "only an address (an unrestricted domain over a number) can be viewed as an array"
                    .to_owned();
            return Err(self.explain(
                SourceCheckError::Type,
                SourceCheckCode::InvalidMemoryView,
                detail,
                explain::Support::Here("this is not an address".to_owned()),
            ));
        }
        let element = self.cast_target(&array.elements[0])?;
        let length = array
            .length
            .as_ref()
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
        let count = self.evaluate(&length.value, None)?;
        let count = self.open_number(count)?;
        self.scalar(count)?;
        let count = self.ensure_identity(count)?;
        let count = self.scalar_facts(count)?;
        if count.lower < I256::ZERO {
            let detail = "cannot prove the length of the view is not negative".to_owned();
            return Err(self.explain(
                SourceCheckError::Unproved,
                SourceCheckCode::LengthNotShown,
                detail,
                explain::Support::Fix("test it first, as in `when length >= 0`".to_owned()),
            ));
        }
        let handle = self.view_handle(value, exclusive)?;
        let ty = self.slice_type(element)?;
        let mut view = self.fresh_value(ty)?;
        let owner = view
            .owner
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
        self.proof.owners[owner].extent = count.identity;
        self.proof.owners[owner].passing = if exclusive {
            calls::Passing::Mut
        } else {
            calls::Passing::Ref
        };
        let memory = self.view_memory(source, count, element)?;
        self.views_apart(handle, exclusive, memory)?;
        let loan = &mut self.proof.owners[handle.owner].lent[handle.index as usize];
        loan.raw = true;
        loan.memory = memory;
        view.borrow = Some(handle);
        Ok(Some(view))
    }
}

impl<'a> Checker<'a> {
    /// `bytes as Address`: where a lent array starts, as a number. Nothing is trusted: a number
    /// reaches no memory.
    pub(super) fn array_address(
        &mut self,
        value: &'a Expression,
        target: &'a Expression,
    ) -> Result<Option<Value>> {
        self.charge(1)?;
        if matches!(target.value, Expr::Array(_)) || !self.is_place(value)? {
            return Ok(None);
        }
        let SourceType::Array { .. } = self.project_place(value)?.ty else {
            return Ok(None);
        };
        let ty = self.cast_target(target)?;
        let whole = (I256::ZERO, I256::from(u64::MAX));
        if self.domain_bounds_of(ty) != Some(whole) || !self.is_open_domain(ty) {
            let detail = "an array is read as a number only where every address fits".to_owned();
            return Err(self.explain(
                SourceCheckError::Type,
                SourceCheckCode::TypeMismatch,
                detail,
                explain::Support::Fix("read it as an `Address`".to_owned()),
            ));
        }
        self.borrow_handle(value, false)?;
        self.memory_start(value, ty).map(Some)
    }

    /// The loan a view takes on the place its address is read from. The place is borrowed only
    /// to be read, as any value is, and the view's loan is a new one beside that read, of the
    /// view's own kind: what the view lends is the memory, so a `mut` view lends nothing of the
    /// place `mut`, and a place reached through a `ref` loan may still hold its address.
    fn view_handle(&mut self, place: &'a Expression, exclusive: bool) -> Result<loans::LoanRef> {
        let read = self.borrow_handle(place, false)?;
        let handle = read
            .borrow
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Unsupported))?;
        let mut loan = self
            .loan_of(handle)
            .cloned()
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
        loan.exclusive = exclusive;
        self.charge(1)?;
        let lent = &mut self.proof.owners[handle.owner].lent;
        lent.push(loan);
        Ok(loans::LoanRef {
            owner: handle.owner,
            index: u32::try_from(lent.len() - 1)
                .map_err(|_| Flaw::unexplained(SourceCheckError::Budget))?,
        })
    }

    /// The address a view of `count` elements at `address` starts at, and the address just past
    /// its end. `None` when the size of an element is not defined or the end is out of range.
    fn view_memory(
        &mut self,
        address: Value,
        count: Value,
        element: SourceType,
    ) -> Result<Option<(Value, Value)>> {
        let size = match element {
            SourceType::Generic { .. } => self.layout_query(element, false)?,
            _ => match self.layout_of(element)? {
                Some((size, _)) => Value::integer(size, size),
                None => return Ok(None),
            },
        };
        let start = self.domain_number(address)?;
        let start = self.ensure_identity(start)?;
        let end = self.relating(true, |checker| {
            // One byte each: the count is the bytes, the very number the caller's facts speak of.
            let bytes = if size.lower == I256::ONE && size.upper == I256::ONE {
                count
            } else {
                checker.arithmetic(CheckedArithmetic::Multiply, count, size)?
            };
            checker.arithmetic(CheckedArithmetic::Add, start, bytes)
        });
        match end {
            Ok(end) => Ok(Some((start, self.ensure_identity(end)?))),
            Err(Flaw {
                kind: SourceCheckError::Budget,
                ..
            }) => Err(Flaw::unexplained(SourceCheckError::Budget)),
            Err(_) => Ok(None),
        }
    }

    /// The type of the text `argument` given for `template`, an array of numbers (of any length, or
    /// of a number parameter's): as long as the text, `[Byte; 14]` for `'core.os.darwin.exit'`. It is
    /// what a call infers its number parameter from. `None` for anything but a text.
    pub(super) fn text_array_type(
        &mut self,
        argument: &'a Expression,
        template: SourceType,
    ) -> Result<Option<SourceType>> {
        let (Some(literal), SourceType::Array { id }) = (text_literal(argument), template) else {
            return Ok(None);
        };
        let element = self.module.instances[id as usize].arguments[0];
        if !self.is_range(element) {
            return Ok(None);
        }
        let length = self.written_text(literal)?.len();
        let length =
            u32::try_from(length).map_err(|_| Flaw::unexplained(SourceCheckError::Budget))?;
        self.array_type(element, length).map(Some)
    }

    /// Whether `value` is an array of numbers, which is the same as another or not.
    pub(super) fn is_number_array(&self, value: Value) -> bool {
        matches!(value.ty, SourceType::Array { id }
            if self.module.instances[id as usize]
                .arguments
                .first()
                .is_some_and(|element| self.is_range(*element)))
    }

    /// The type an argument is evaluated to. A text literal given for an array stays a text until
    /// `argument_as` knows how it is passed.
    pub(super) fn argument_context(
        argument: &'a Expression,
        expected: SourceType,
    ) -> Option<SourceType> {
        let text = matches!(expected, SourceType::Array { .. }) && text_literal(argument).is_some();
        (!text).then_some(expected)
    }

    /// An argument viewed as its parameter's type `expected`. A text literal given for an array of
    /// numbers is the array of its bytes, kept in read-only memory where it is lent `ref`.
    pub(super) fn argument_as(
        &mut self,
        argument: &'a Expression,
        value: Value,
        expected: SourceType,
        passing: calls::Passing,
    ) -> Result<Value> {
        if passing.borrows() && self.is_static(argument)? {
            self.release(value)?;
            let exclusive = passing == calls::Passing::Mut;
            let lent = self.static_handle(argument, Some(expected), exclusive)?;
            return self.view_as(lent, expected);
        }
        if self.text_array_type(argument, expected)?.is_some()
            && let Some(literal) = text_literal(argument)
        {
            self.release(value)?;
            return self.text_elements(literal, expected);
        }
        self.view_as(value, expected)
    }

    /// `'hi'` where an array is expected: `[104, 105]`, the numbers of its UTF-8 bytes, each
    /// checked against the element type as a written number is.
    pub(super) fn text_elements(
        &mut self,
        literal: &'a Expression,
        expected: SourceType,
    ) -> Result<Value> {
        let contents = self.written_text(literal)?;
        self.charge(contents.len() + 1)?;
        let (element, extent) = self.array_layout(expected)?;
        if !self.is_range(element) {
            let detail = format!(
                "a text is an array of numbers, but the elements expected here are {}",
                self.type_phrase(element)
            );
            return Err(self.explain(
                SourceCheckError::Type,
                SourceCheckCode::TypeMismatch,
                detail,
                explain::Support::Here("this is an array of numbers".to_owned()),
            ));
        }
        if extent as usize != contents.len() {
            let wanted = match extent {
                u32::MAX => "an array whose length is not known here".to_owned(),
                _ => format!(
                    "an array of {}",
                    explain::counted(extent as usize, "element")
                ),
            };
            return Err(self.explain(
                SourceCheckError::Type,
                SourceCheckCode::TypeMismatch,
                format!("{wanted} is expected here"),
                explain::Support::Here(format!(
                    "this text is {} long",
                    explain::counted(contents.len(), "byte")
                )),
            ));
        }
        let bytes = contents
            .bytes()
            .map(|byte| Value::integer(byte.into(), byte.into()))
            .collect();
        let packed = self.array_pack(bytes, Some(element))?;
        self.note_array(literal, packed.ty);
        Ok(packed)
    }

    /// The array the text `literal` is where `expected` is wanted: of its elements, as long as the
    /// text; of bytes, 0 to 255, where nothing says.
    pub(super) fn text_type(
        &mut self,
        literal: &'a Expression,
        expected: Option<SourceType>,
    ) -> Result<SourceType> {
        let element = match expected {
            Some(SourceType::Array { id }) => {
                let instance = &self.module.instances[id as usize];
                if let CheckedSourceInstanceHead::Array { .. } = instance.head {
                    return Ok(SourceType::Array { id });
                }
                *instance
                    .arguments
                    .first()
                    .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?
            }
            _ => SourceType::Integer {
                lower: I256::ZERO,
                upper: I256::from(255u32),
            },
        };
        let length = self.written_text(literal)?.len();
        let length =
            u32::try_from(length).map_err(|_| Flaw::unexplained(SourceCheckError::Budget))?;
        self.array_type(element, length)
    }

    /// A lent array of a known length going where a view is expected: a view of all of it.
    pub(super) fn whole_view(&mut self, value: Value, expected: SourceType) -> Result<Value> {
        let (SourceType::Array { id: wanted }, SourceType::Array { id: held }) =
            (expected, value.ty)
        else {
            return Ok(value);
        };
        let wanted = &self.module.instances[wanted as usize];
        let held = &self.module.instances[held as usize];
        let CheckedSourceInstanceHead::Array { extent } = held.head else {
            return Ok(value);
        };
        if value.borrow.is_none()
            || wanted.head != CheckedSourceInstanceHead::Slice
            || held.arguments != wanted.arguments
        {
            return Ok(value);
        }
        let passing = value
            .owner
            .map(|owner| self.proof.owners[owner].passing)
            .filter(|passing| passing.borrows());
        let length = self.ensure_identity(Value::integer(extent.into(), extent.into()))?;
        let mut view = self.fresh_value(expected)?;
        let owner = view
            .owner
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
        self.proof.owners[owner].extent = length.identity;
        let exclusive = value
            .borrow
            .and_then(|handle| self.loan_of(handle))
            .is_some_and(|loan| loan.exclusive);
        self.proof.owners[owner].passing = passing.unwrap_or(match exclusive {
            true => calls::Passing::Mut,
            false => calls::Passing::Ref,
        });
        view.borrow = value.borrow;
        Ok(view)
    }
}

/// Whether `expression` is a text: a literal, or `#target`, which stands for one.
pub(super) fn is_text(expression: &Expression) -> bool {
    match &expression.value {
        Expr::Literal(LiteralKind::String, _) => true,
        Expr::Query { name, .. } => name.value == "target",
        _ => false,
    }
}

/// The text literal `expression` is, inside any parentheses.
fn text_literal(expression: &Expression) -> Option<&Expression> {
    let expression = places::ungrouped(expression);
    is_text(expression).then_some(expression)
}
