//! Arrays of arrays. The rows of `[[Byte; 2]; 3]` lie one after another, so a row, `grid.[n]`,
//! is a place inside the array, and `grid.[n].[1]` is one of its elements. In a recorded body
//! such an array is flat: its elements are those of the rows, and an index counts them.
use super::*;

/// The array `place` is an element of, through every index and group: `grid` of `grid.[n].[1]`.
pub(super) fn whole_array(place: &Expression) -> &Expression {
    let mut whole = place;
    loop {
        whole = match &whole.value {
            Expr::Select(select) if select.length.is_none() => &select.base,
            Expr::Group(inner) => inner,
            _ => return whole,
        };
    }
}

/// The type at the bottom of an array of `element` and how many of it each `element` holds:
/// `Byte` and 2 for `[Byte; 2]`, `Byte` and 1 for `Byte`. `None` when a row's length is not a
/// known number.
pub fn flat_element(file: &CheckedSourceFile, element: SourceType) -> Option<(SourceType, u32)> {
    flat(element, |id| {
        let instance = file.instances.get(id as usize)?;
        Some((instance.head, *instance.arguments.first()?))
    })
}

fn flat(
    element: SourceType,
    instance: impl Fn(u32) -> Option<(CheckedSourceInstanceHead, SourceType)>,
) -> Option<(SourceType, u32)> {
    let (mut leaf, mut count) = (element, 1u32);
    while let SourceType::Array { id } = leaf {
        let (CheckedSourceInstanceHead::Array { extent }, held) = instance(id)? else {
            return None;
        };
        count = count.checked_mul(extent)?;
        leaf = held;
    }
    Some((leaf, count))
}

impl<'a> Checker<'a> {
    pub(super) fn flat_element(&self, element: SourceType) -> Option<(SourceType, u32)> {
        flat(element, |id| {
            let instance = self.module.instances.get(id as usize)?;
            Some((instance.head, *instance.arguments.first()?))
        })
    }

    /// Whether `place` is a row of an array of arrays held in a place or a constant.
    pub(super) fn is_row(&mut self, place: &'a Expression) -> Result<bool> {
        let mut depth = 0u32;
        let mut whole = place;
        loop {
            self.charge(1)?;
            whole = match &whole.value {
                Expr::Select(select) if select.length.is_none() => {
                    depth += 1;
                    &select.base
                }
                Expr::Group(inner) => inner,
                _ => break,
            };
        }
        if depth == 0 {
            return Ok(false);
        }
        let mut ty = if self.is_static(whole)? {
            if extents::is_text(whole) {
                return Ok(false);
            }
            self.bare_value(whole, None)?.ty
        } else if self.is_place(whole)? {
            self.project_place(whole)?.ty
        } else {
            return Ok(false);
        };
        for _ in 0..depth {
            let SourceType::Array { .. } = ty else {
                return Ok(false);
            };
            ty = self.array_layout(ty)?.0;
        }
        Ok(matches!(ty, SourceType::Array { .. }))
    }

    /// The row `base.[index]` as a place: an array of which only the length is known.
    pub(super) fn row_place(
        &mut self,
        expression: &'a Expression,
        select: &'a SelectExpression,
        path: &[String],
    ) -> Result<Value> {
        self.child(expression.span_id, select.base.span_id)?;
        self.child(expression.span_id, select.index.span_id)?;
        for (span, token) in [(select.dot, "."), (select.open, "["), (select.close, "]")] {
            self.child(expression.span_id, span)?;
            self.token(span, token)?;
        }
        if select.length.is_some() {
            return Err(SourceCheckError::Unsupported);
        }
        let index = self.expression(&select.index)?;
        let index = self.open_number(index)?;
        let index = self.scalar_facts(index)?;
        self.scalar(index)?;
        let array = match self.nonlocal_name(&select.base)? {
            Some(name) => self.bare_value(name, None)?,
            None => self.project_place_at(&select.base, path)?,
        };
        let SourceType::Array { .. } = array.ty else {
            return Err(SourceCheckError::Unsupported);
        };
        let (row, _) = self.array_layout(array.ty)?;
        let SourceType::Array { .. } = row else {
            return Err(SourceCheckError::Unsupported);
        };
        let extent = self.extent_of(array)?;
        if index.lower < I256::ZERO || !self.proves_below(index, extent)? {
            let detail = "cannot prove the index is within the array".to_owned();
            return Err(self.explain(SourceCheckError::Unproved, detail));
        }
        let value = self.fresh_value(row)?;
        if let Some(owner) = value.owner {
            // The row lives in the array: there is nothing here to end.
            self.proof.owners[owner].drained = true;
            self.proof.owners[owner].passing = calls::Passing::Ref;
        }
        Ok(value)
    }

    /// Forget what was known of the elements of the array `place` is inside, at any depth.
    pub(super) fn forget_array(&mut self, place: &'a Expression) -> Result<()> {
        let whole = whole_array(place);
        let array = self.project_place(whole)?;
        if let Some(owner) = array.owner {
            self.forget_contents(owner);
        }
        Ok(())
    }
}
