//! `[value; count]`: an array of `count` copies of `value`.
//!
//! Copying is only free for an unrestricted element; a linear element would be duplicated along
//! with its obligation. The array is as long as the closed number `count` says. What it holds
//! is not tracked per slot: reading a slot yields an unknown value of the element type.
use super::*;

impl<'a> Checker<'a> {
    pub(super) fn repeat_tasks(
        &mut self,
        expression: &'a Expression,
        array: &'a ArrayExpression,
        expected: Option<SourceType>,
        visited: bool,
        tasks: &mut Vec<aggregates::EvalTask<'a>>,
        values: &mut Vec<Value>,
    ) -> Result<()> {
        let [only] = array.elements.as_slice() else {
            return Err(self.miswritten(
                SourceCheckError::Type,
                SourceCheckCode::InvalidArrayType,
                "an array with a count repeats one value",
                "write one value before the `;`",
            ));
        };
        let length = array
            .length
            .as_ref()
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
        let scope = self.generic_scope();
        if self.names_a_number(&length.value, &scope) {
            let number = self.length_type(&length.value, &scope)?;
            if let SourceType::Generic { .. } = number {
                return self.sized_repeat_tasks(
                    expression, only, number, expected, visited, tasks, values,
                );
            }
        }
        let count = self.constant_expression(&length.value)?;
        if count < I256::ZERO {
            return Err(self
                .miswritten(
                    SourceCheckError::Type,
                    SourceCheckCode::InvalidArrayType,
                    format!("an array cannot hold {count} elements"),
                    "make the count 0 or more",
                )
                .at(length.value.span_id));
        }
        if count > I256::from(u32::MAX) {
            return Err(Flaw::unexplained(SourceCheckError::Budget));
        }
        let extent = count.as_u32();
        let element = match expected {
            Some(ty) => {
                let (element, written) = self.array_layout(ty)?;
                if written != extent {
                    let detail = format!(
                        "this repeats the value {extent} times, but {} expected",
                        if written == 1 {
                            "1 is".to_owned()
                        } else {
                            format!("{written} are")
                        }
                    );
                    let support = explain::Support::Fix(format!("repeat it {written} times"));
                    return Err(self.explain(
                        SourceCheckError::Type,
                        SourceCheckCode::WrongArrayLength,
                        detail,
                        support,
                    ));
                }
                Some(element)
            }
            None => None,
        };
        if !visited {
            self.charge(2)?;
            tasks.push(aggregates::EvalTask::Expression(expression, expected, true));
            tasks.push(aggregates::EvalTask::Expression(only, element, false));
            return Ok(());
        }
        let mut child = values
            .pop()
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
        let element = match element {
            Some(ty) => ty,
            None => self.array_infer_element(std::slice::from_ref(&child))?,
        };
        child = self.view_as(child, element)?;
        let free = self.capability_of(element) == Capability::Unrestricted;
        if extent > 1 && !free && !self.is_row_of_copies(element) {
            let detail =
                "repeating a value copies it, so its type must be `#unrestricted`".to_owned();
            return Err(self.explain(
                SourceCheckError::Type,
                SourceCheckCode::CopyOfLinear,
                detail,
                explain::Support::Fix(
                    "write each element out, or mark the type `#unrestricted`".to_owned(),
                ),
            ));
        }
        self.release(child)?;
        let ty = self.array_type(element, extent)?;
        self.note_array(expression, ty);
        let value = self.fresh_value(ty)?;
        let owner = value
            .owner
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
        if extent == 0 || free || self.is_row_of_copies(element) {
            self.proof.owners[owner].owed.drained = true;
        }
        self.obligate(owner);
        values.push(value);
        Ok(())
    }

    /// Whether `element` is an array, at any depth, of values free to copy.
    fn is_row_of_copies(&self, element: SourceType) -> bool {
        matches!(element, SourceType::Array { .. })
            && self
                .flat_element(element)
                .is_some_and(|(leaf, _)| self.capability_of(leaf) == Capability::Unrestricted)
    }

    /// `[value; capacity]` or `[value; 361 + n + m]`: as long as a number parameter, so each
    /// copy is unrestricted and the array's length is that parameter's number.
    #[allow(clippy::too_many_arguments)]
    fn sized_repeat_tasks(
        &mut self,
        expression: &'a Expression,
        only: &'a Expression,
        number: SourceType,
        expected: Option<SourceType>,
        visited: bool,
        tasks: &mut Vec<aggregates::EvalTask<'a>>,
        values: &mut Vec<Value>,
    ) -> Result<()> {
        let element = match expected {
            Some(ty) => Some(self.array_layout(ty)?.0),
            None => None,
        };
        if !visited {
            self.charge(2)?;
            tasks.push(aggregates::EvalTask::Expression(expression, expected, true));
            tasks.push(aggregates::EvalTask::Expression(only, element, false));
            return Ok(());
        }
        let mut child = values
            .pop()
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
        let element = match element {
            Some(ty) => ty,
            None => self.array_infer_element(std::slice::from_ref(&child))?,
        };
        child = self.view_as(child, element)?;
        if self.capability_of(element) != Capability::Unrestricted {
            let detail =
                "repeating a value copies it, so its type must be `#unrestricted`".to_owned();
            return Err(self.explain(
                SourceCheckError::Type,
                SourceCheckCode::CopyOfLinear,
                detail,
                explain::Support::Fix(
                    "write each element out, or mark the type `#unrestricted`".to_owned(),
                ),
            ));
        }
        self.release(child)?;
        let ty = self.sized_array(element, number)?;
        if expected.is_some_and(|expected| expected != ty) {
            return Err(self.another_type(expected.unwrap_or(ty), ty));
        }
        self.note_type(expression, ty);
        let value = self.fresh_value(ty)?;
        let owner = value
            .owner
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
        self.bind_sized_extent(owner, ty);
        self.proof.owners[owner].owed.drained = true;
        self.obligate(owner);
        values.push(value);
        Ok(())
    }
}
