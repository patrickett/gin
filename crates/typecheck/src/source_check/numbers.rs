//! Compile-time number type parameters: `ArrayView(element, capacity Length)`.
//!
//! A parameter annotated by an integer domain (`capacity Length`) or a written range
//! (`n in 0 to 9`) takes a number known at check time instead of a type. Representation:
//!
//! * **Applied** (`ArrayView(Byte, 16)`): the argument is the singleton integer type
//!   `Integer { 16, 16 }`, so two instances with different numbers are different types by the
//!   ordinary instance arena. The argument is range-checked against the annotation.
//! * **Abstract** (inside a generic type's declaration or its methods): the argument is
//!   `Generic { index }` like any type parameter. `proof.numbers` remembers which generics
//!   are numbers and their range; in a method it also holds one scalar `Value` (a fresh
//!   identity in the parameter's range), which is what the name `capacity` evaluates to. So
//!   `len <= capacity` is an ordinary fact between two identities, and the existing extent
//!   machinery proves `n <= capacity` for a slice of an array of `capacity` elements.
//! * **Arrays** `[element; capacity]` are the `Sized` head with arguments
//!   `[element, number]`. Applying the number rewrites it to `Array { extent }` at interning,
//!   so after substitution it is the ordinary constant-extent array. While abstract, its values
//!   get `Owner::extent` = the identity of the `capacity` scalar (`bind_sized_extent`).
//! * **Claims** may mention a number parameter: `Term::Number`, resolved to the constant when
//!   a call supplies the instance, or to the scalar inside the method.
use super::contracts::{Constraint, Term};
use super::*;
use num_traits::ToPrimitive;

/// A number parameter of the schema or method being checked.
#[derive(Clone, Copy)]
pub(super) struct NumberParam {
    /// The parameter's generic index.
    pub(super) index: u32,
    pub(super) lower: I256,
    pub(super) upper: I256,
    /// In a method: the scalar the parameter's name evaluates to.
    pub(super) value: Option<Value>,
}

impl<'a> Checker<'a> {
    /// Whether a parameter's annotation is written like a number's type: a domain name or a
    /// written range. Shape only; `number_ranges` decides what it names.
    pub(super) fn number_shaped(annotation: &Annotation) -> bool {
        match annotation {
            Annotation::Expression(expression) => {
                matches!(&expression.value, Expr::Name(name) if name != "Type")
            }
            Annotation::Domain { .. } => true,
            _ => false,
        }
    }

    /// The range of each parameter of `schema` that is a number, `None` for a type parameter.
    /// Empty when no parameter is a number.
    pub(super) fn number_ranges(&mut self, schema: usize) -> Result<Vec<Option<(I256, I256)>>> {
        if schema >= self.module.schemas.len() {
            return Ok(self.module.layouts[schema].schema.numbers.clone());
        }
        let declaration = self.module.schemas[schema];
        let Some(parameters) = declaration.parameters.as_ref() else {
            return Ok(Vec::new());
        };
        // Uncharged shape look: most generic types have no number parameter at all.
        if !parameters.value.iter().any(|parameter| {
            parameter
                .value
                .annotation
                .as_ref()
                .is_some_and(|annotation| Self::number_shaped(&annotation.value))
        }) {
            return Ok(Vec::new());
        }
        self.charge(parameters.value.len())?;
        let mut output = Vec::new();
        for parameter in &parameters.value {
            output.push(self.parameter_range(parameter)?);
        }
        if output.iter().all(Option::is_none) {
            output.clear();
        }
        Ok(output)
    }

    fn parameter_range(
        &mut self,
        parameter: &'a Spanned<Parameter>,
    ) -> Result<Option<(I256, I256)>> {
        let Some(annotation) = parameter.value.annotation.as_ref() else {
            return Ok(None);
        };
        self.annotation_range(annotation)
    }

    pub(super) fn annotation_range(
        &mut self,
        annotation: &'a Spanned<Annotation>,
    ) -> Result<Option<(I256, I256)>> {
        match &annotation.value {
            Annotation::Bound { .. } => Ok(None),
            Annotation::Domain { domain, .. } => Ok(Some(self.domain_bounds(domain)?)),
            Annotation::Expression(expression) => {
                let Expr::Name(name) = &expression.value else {
                    return Err(self.number_parameter_wanted(
                        SourceCheckError::Unsupported,
                        annotation.span_id,
                    ));
                };
                let schema = self.lookup_symbol(name, false)?.ok_or_else(|| {
                    self.number_parameter_wanted(SourceCheckError::Unsupported, annotation.span_id)
                })?;
                if schema < self.module.schemas.len() {
                    if let TypeBody::Domain(written) = &self.module.schemas[schema].body.value {
                        return Ok(Some(self.domain_bounds(written)?));
                    }
                    return Err(self.number_parameter_wanted(
                        SourceCheckError::Unsupported,
                        annotation.span_id,
                    ));
                }
                let layout = &self.module.layouts[schema].schema;
                match layout.fields.first().map(|field| field.ty) {
                    Some(SourceType::Integer { lower, upper })
                        if layout.kind == AggregateKind::Domain =>
                    {
                        Ok(Some((lower, upper)))
                    }
                    _ => Err(self.number_parameter_wanted(
                        SourceCheckError::Unsupported,
                        annotation.span_id,
                    )),
                }
            }
            _ => {
                Err(self.number_parameter_wanted(SourceCheckError::Unsupported, annotation.span_id))
            }
        }
    }

    /// Methods of a type with number parameters: declare the numbers among the generics
    /// `first..`, each with a scalar the parameter's name evaluates to.
    pub(super) fn declare_numbers(&mut self, schema: usize, first: usize) -> Result<()> {
        let ranges = self.number_ranges(schema)?;
        self.charge(ranges.len())?;
        for (position, range) in ranges.into_iter().enumerate() {
            let Some((lower, upper)) = range else {
                continue;
            };
            let value = self.fresh_value(SourceType::Integer { lower, upper })?;
            self.proof.numbers.push(NumberParam {
                index: (first + position) as u32,
                lower,
                upper,
                value: Some(value),
            });
        }
        Ok(())
    }

    /// Inside a schema's declaration: the range of each number parameter, now computable.
    pub(super) fn fill_numbers(&mut self, schema: usize) -> Result<()> {
        let ranges = self.number_ranges(schema)?;
        for (position, range) in ranges.into_iter().enumerate() {
            if let Some((lower, upper)) = range
                && let Some(number) = self
                    .proof
                    .numbers
                    .iter_mut()
                    .find(|number| number.index as usize == position)
            {
                number.lower = lower;
                number.upper = upper;
            }
        }
        Ok(())
    }

    /// The scalar a number parameter's name evaluates to inside a method.
    pub(super) fn number_value(&self, name: &str) -> Option<Value> {
        if self.proof.numbers.is_empty() {
            return None;
        }
        let index = self
            .proof
            .generics
            .iter()
            .position(|other| *other == name)? as u32;
        self.proof
            .numbers
            .iter()
            .find(|number| number.index == index)
            .and_then(|number| number.value)
    }

    /// The generic index and range of the number parameter `name`, inside its function or a
    /// method of its type.
    pub(super) fn number_parameter(&self, name: &str) -> Option<(u32, I256, I256)> {
        self.number_value(name)?;
        let index = self
            .proof
            .generics
            .iter()
            .position(|other| *other == name)? as u32;
        let number = self.is_number_generic(SourceType::Generic { index })?;
        Some((index, number.lower, number.upper))
    }

    pub(super) fn is_number_generic(&self, ty: SourceType) -> Option<NumberParam> {
        let SourceType::Generic { index } = ty else {
            return None;
        };
        self.proof
            .numbers
            .iter()
            .find(|number| number.index == index)
            .copied()
    }

    /// `[element; capacity]` with `capacity` a number parameter in `scope`: that parameter.
    /// `[element; 361 + n + m]`, a length worked out from number parameters: the number
    /// parameter that length is given (`length_number`).
    pub(super) fn symbolic_extent(
        &mut self,
        array: &'a ArrayExpression,
        scope: &[(&'a str, SourceType)],
    ) -> Result<Option<SourceType>> {
        let Some(length) = &array.length else {
            return Ok(None);
        };
        if !self.names_a_number(&length.value, scope) {
            return Ok(None);
        }
        if array.elements.len() != 1 {
            return Err(Flaw::unexplained(SourceCheckError::Type));
        }
        self.length_type(&length.value, scope).map(Some)
    }

    /// Whether the length `expression` names a number parameter in `scope` (shape only).
    pub(super) fn names_a_number(
        &self,
        expression: &Expression,
        scope: &[(&'a str, SourceType)],
    ) -> bool {
        if self.proof.numbers.is_empty() {
            return false;
        }
        let numbers: Vec<(&str, u32)> = scope
            .iter()
            .filter_map(|(name, ty)| Some((*name, self.is_number_generic(*ty)?.index)))
            .collect();
        names_a_number(expression, &numbers, 0)
    }

    /// The type of the length `expression`, which names number parameters in `scope`: the
    /// parameter it is, or the one the sum it is was given, or the number it comes to.
    pub(super) fn length_type(
        &mut self,
        expression: &'a Expression,
        scope: &[(&'a str, SourceType)],
    ) -> Result<SourceType> {
        let numbers: Vec<(&'a str, u32)> = scope
            .iter()
            .filter_map(|(name, ty)| Some((*name, self.is_number_generic(*ty)?.index)))
            .collect();
        if let Expr::Name(name) = &expression.value
            && let Some((_, index)) = numbers.iter().find(|(other, _)| other == name)
        {
            return Ok(SourceType::Generic { index: *index });
        }
        let term = self.length_term(expression, &numbers)?;
        self.length_number(term)
    }

    /// `361 + n + m`: integers, module constants and the number parameters `numbers`, joined by
    /// `+`, `-`, and `*` with a constant on one side. A length that divides a number parameter
    /// has no exact number of its own, so `/` and `%` take constants only.
    fn length_term(&mut self, root: &'a Expression, numbers: &[(&'a str, u32)]) -> Result<Length> {
        self.charge(1)?;
        let mut tasks = vec![(root, false)];
        let mut values: Vec<Length> = Vec::new();
        let constant = |value: I256| Length {
            constant: value,
            terms: Vec::new(),
        };
        while let Some((expression, visited)) = tasks.pop() {
            self.charge(1)?;
            match &expression.value {
                Expr::Group(child) => {
                    tasks.push((child, false));
                }
                Expr::Binary {
                    left,
                    operator,
                    right,
                } => {
                    if !visited {
                        self.charge(3)?;
                        tasks.push((expression, true));
                        tasks.push((right, false));
                        tasks.push((left, false));
                        continue;
                    }
                    let right = values
                        .pop()
                        .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
                    let left = values
                        .pop()
                        .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
                    let combined = match operator.value {
                        BinaryOperator::Add => add_lengths(&left, &right, I256::ONE),
                        BinaryOperator::Subtract => add_lengths(&left, &right, -I256::ONE),
                        BinaryOperator::Multiply => {
                            match (left.terms.is_empty(), right.terms.is_empty()) {
                                (true, _) => scale_length(&right, left.constant),
                                (_, true) => scale_length(&left, right.constant),
                                _ => {
                                    let detail = "a length is a sum of number parameters, each times a constant: two of them multiplied are not".to_owned();
                                    return Err(self.explain(
                                        SourceCheckError::Unsupported,
                                        SourceCheckCode::InvalidLength,
                                        detail,
                                        explain::Support::Fix(
                                            "multiply only by a constant".to_owned(),
                                        ),
                                    ));
                                }
                            }
                        }
                        BinaryOperator::Divide | BinaryOperator::Remainder
                            if left.terms.is_empty() && right.terms.is_empty() =>
                        {
                            let divide = operator.value == BinaryOperator::Divide;
                            let value = if divide {
                                left.constant.checked_div(right.constant)
                            } else {
                                left.constant.checked_rem(right.constant)
                            };
                            value.map(constant)
                        }
                        BinaryOperator::Divide | BinaryOperator::Remainder => {
                            let detail = "a length is a sum of number parameters, each times a constant: dividing one gives no exact length".to_owned();
                            return Err(self.explain(
                                SourceCheckError::Unsupported,
                                SourceCheckCode::InvalidLength,
                                detail,
                                explain::Support::Fix(
                                    "write the length with sums and constant multiples".to_owned(),
                                ),
                            ));
                        }
                        _ => {
                            return Err(self
                                .miswritten(
                                    SourceCheckError::Unsupported,
                                    SourceCheckCode::InvalidLength,
                                    format!(
                                        "`{}` has no place in a length",
                                        operator.value.symbol()
                                    ),
                                    "write the length with sums and constant multiples",
                                )
                                .at(expression.span_id));
                        }
                    };
                    values.push(
                        combined.ok_or_else(|| Flaw::unexplained(SourceCheckError::Overflow))?,
                    );
                }
                Expr::Unary { operator, operand } => {
                    if !visited {
                        self.unary(operator, UnaryOperator::Negate)?;
                        tasks.push((expression, true));
                        tasks.push((operand, false));
                        continue;
                    }
                    let value = values
                        .pop()
                        .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
                    let negated = scale_length(&value, -I256::ONE);
                    values.push(
                        negated.ok_or_else(|| Flaw::unexplained(SourceCheckError::Overflow))?,
                    );
                }
                Expr::Literal(LiteralKind::Integer, _) => {
                    let text = literal_spelling(expression)?;
                    values.push(constant(self.integer(text, false)?));
                }
                Expr::Name(name) => {
                    if let Some((_, index)) = numbers.iter().find(|(other, _)| other == name) {
                        values.push(Length {
                            constant: I256::ZERO,
                            terms: vec![(*index, I256::ONE)],
                        });
                    } else {
                        let value = self.constant_number(name, expression.span_id)?;
                        values.push(constant(value));
                    }
                }
                _ => {
                    return Err(self
                        .miswritten(
                            SourceCheckError::Unsupported,
                            SourceCheckCode::InvalidLength,
                            "a length is made of numbers and number parameters",
                            "use a number parameter, a constant, or a sum of them",
                        )
                        .at(expression.span_id));
                }
            }
        }
        let [length] = <[Length; 1]>::try_from(values)
            .map_err(|_| Flaw::unexplained(SourceCheckError::Malformed))?;
        Ok(length)
    }

    /// The type a length stands for: the number when it is one, the number parameter when it is
    /// one alone, else the number parameter the length is given. Each different length (as a
    /// sum, so `n + m` and `m + n` are one) is given one, numbered after the written parameters,
    /// whose number the facts define as the sum. A parameter's own length cannot be one: a call
    /// works out the lengths from the parameters, not the parameters from a length.
    pub(super) fn length_number(&mut self, length: Length) -> Result<SourceType> {
        let length = self.written_length(&length)?;
        if length.terms.is_empty() {
            return Ok(SourceType::Integer {
                lower: length.constant,
                upper: length.constant,
            });
        }
        if length.constant == I256::ZERO
            && let [(index, coefficient)] = length.terms.as_slice()
            && *coefficient == I256::ONE
        {
            return Ok(SourceType::Generic { index: *index });
        }
        if !self.proof.lengths_open {
            let detail = "a parameter's array is as long as a number or one number parameter: a call works out other lengths from those, not the parameters from a length".to_owned();
            return Err(self.explain(
                SourceCheckError::Unsupported,
                SourceCheckCode::InvalidLength,
                detail,
                explain::Support::Fix("declare the length as one number parameter".to_owned()),
            ));
        }
        let written = self.proof.generics.len();
        self.charge(self.proof.lengths.len() + 1)?;
        if let Some(position) = self.proof.lengths.iter().position(|other| *other == length) {
            return Ok(SourceType::Generic {
                index: (written + position) as u32,
            });
        }
        let index = (written + self.proof.lengths.len()) as u32;
        self.length_parameter(index, &length)?;
        self.proof.lengths.push(length);
        Ok(SourceType::Generic { index })
    }

    /// Once the parameters are known, the lengths earlier worlds of this function met are
    /// numbers here too, each under the number it had there.
    pub(super) fn open_lengths(&mut self) -> Result<()> {
        self.proof.lengths_open = true;
        let written = self.proof.generics.len();
        let lengths = self.proof.lengths.clone();
        for (position, length) in lengths.iter().enumerate() {
            self.length_parameter((written + position) as u32, length)?;
        }
        Ok(())
    }

    /// Number parameter `index` as the length `length`: its interval from the written numbers'
    /// own, and the fact that it is their sum.
    fn length_parameter(&mut self, index: u32, length: &Length) -> Result<()> {
        let (mut lower, mut upper) = (length.constant, length.constant);
        let mut terms = Vec::with_capacity(length.terms.len());
        for (index, coefficient) in &length.terms {
            let number = self
                .is_number_generic(SourceType::Generic { index: *index })
                .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
            let low = number.lower.checked_mul(*coefficient);
            let high = number.upper.checked_mul(*coefficient);
            let (Some(low), Some(high)) = (low, high) else {
                return Err(Flaw::unexplained(SourceCheckError::Overflow));
            };
            let (low, high) = (low.min(high), low.max(high));
            lower = lower
                .checked_add(low)
                .ok_or_else(|| Flaw::unexplained(SourceCheckError::Overflow))?;
            upper = upper
                .checked_add(high)
                .ok_or_else(|| Flaw::unexplained(SourceCheckError::Overflow))?;
            let identity = number
                .value
                .and_then(|value| value.identity)
                .ok_or_else(|| Flaw::unexplained(SourceCheckError::Unsupported))?;
            let coefficient = coefficient
                .to_i128()
                .ok_or_else(|| Flaw::unexplained(SourceCheckError::Overflow))?;
            terms.push((identity, coefficient));
        }
        if lower < I256::ZERO {
            let detail = format!(
                "this length is {lower} for some of its parameters' numbers: an array is never shorter than empty"
            );
            return Err(self.explain(
                SourceCheckError::Type,
                SourceCheckCode::InvalidLength,
                detail,
                explain::Support::Fix("raise the lowest number the parameters may be".to_owned()),
            ));
        }
        if upper > I256::from(u32::MAX) {
            return Err(Flaw::unexplained(SourceCheckError::Budget));
        }
        let constant = length
            .constant
            .to_i128()
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Overflow))?;
        let value = self.fresh_value(SourceType::Integer { lower, upper })?;
        let identity = value
            .identity
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
        self.define_sum(identity, constant, terms)?;
        self.proof.numbers.push(NumberParam {
            index,
            lower,
            upper,
            value: Some(value),
        });
        Ok(())
    }

    /// The lengths a function's result is made of: the leading ones, up to the last its type
    /// names. A caller works these out to know what it is given; those only the body uses stay
    /// with the body.
    pub(super) fn result_lengths(&mut self, result: SourceType) -> Result<Vec<Length>> {
        if self.proof.lengths.is_empty() {
            return Ok(Vec::new());
        }
        let written = self.proof.generics.len();
        let mut count = 0;
        let mut seen = Vec::new();
        let mut pending = vec![result];
        while let Some(ty) = pending.pop() {
            self.charge(seen.len() + 1)?;
            let id = match ty {
                SourceType::Generic { index } => {
                    if let Some(position) = (index as usize).checked_sub(written) {
                        count = count.max(position + 1);
                    }
                    continue;
                }
                SourceType::Aggregate { id }
                | SourceType::Sum { id }
                | SourceType::Array { id }
                | SourceType::Sequence { id }
                | SourceType::Function { id } => id,
                _ => continue,
            };
            if seen.contains(&id) {
                continue;
            }
            seen.push(id);
            let instance = self
                .module
                .instances
                .get(id as usize)
                .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
            pending.extend(instance.arguments.iter().copied());
        }
        self.proof
            .lengths
            .get(..count)
            .map(<[Length]>::to_vec)
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))
    }

    /// A call's type arguments, followed by the number each length parameter of the callee is
    /// given: its sum over the numbers the call gives. Inside a function whose own numbers are
    /// abstract, that sum is a length of the caller's, and the caller's parameter for it.
    pub(super) fn call_lengths(
        &mut self,
        lengths: &[Length],
        types: &mut Vec<SourceType>,
    ) -> Result<()> {
        self.charge(lengths.len())?;
        let mut given = Vec::with_capacity(lengths.len());
        for length in lengths {
            let mut value = Length {
                constant: length.constant,
                terms: Vec::new(),
            };
            for (index, coefficient) in &length.terms {
                self.charge(1)?;
                let part = match types.get(*index as usize) {
                    Some(SourceType::Integer { lower, upper }) if lower == upper => Length {
                        constant: *lower,
                        terms: Vec::new(),
                    },
                    Some(SourceType::Generic { index }) => Length {
                        constant: I256::ZERO,
                        terms: vec![(*index, I256::ONE)],
                    },
                    _ => {
                        let detail = "a length is worked out from the numbers a call gives its number parameters".to_owned();
                        return Err(self.explain(
                            SourceCheckError::Type,
                            SourceCheckCode::InvalidLength,
                            detail,
                            explain::Support::Fix("give the numbers in the call".to_owned()),
                        ));
                    }
                };
                let scaled = scale_length(&part, *coefficient)
                    .ok_or_else(|| Flaw::unexplained(SourceCheckError::Overflow))?;
                value = add_lengths(&value, &scaled, I256::ONE)
                    .ok_or_else(|| Flaw::unexplained(SourceCheckError::Overflow))?;
            }
            given.push(self.length_number(value)?);
        }
        types.extend(given);
        Ok(())
    }

    /// `length` with each length parameter in it replaced by the sum it is given, and in order.
    fn written_length(&mut self, length: &Length) -> Result<Length> {
        let written = self.proof.generics.len() as u32;
        let mut output = Length {
            constant: length.constant,
            terms: Vec::new(),
        };
        for (index, coefficient) in &length.terms {
            self.charge(1)?;
            let part = match index.checked_sub(written) {
                Some(position) => self
                    .proof
                    .lengths
                    .get(position as usize)
                    .cloned()
                    .ok_or_else(|| {
                        self.miswritten(
                            SourceCheckError::Type,
                            SourceCheckCode::LengthNotShown,
                            "this length does not follow from the numbers of the type",
                            "write it with sums and constant multiples",
                        )
                    })?,
                None => Length {
                    constant: I256::ZERO,
                    terms: vec![(*index, I256::ONE)],
                },
            };
            let scaled = scale_length(&part, *coefficient)
                .ok_or_else(|| Flaw::unexplained(SourceCheckError::Overflow))?;
            output = add_lengths(&output, &scaled, I256::ONE)
                .ok_or_else(|| Flaw::unexplained(SourceCheckError::Overflow))?;
        }
        Ok(output)
    }

    pub(super) fn sized_array(
        &mut self,
        element: SourceType,
        number: SourceType,
    ) -> Result<SourceType> {
        self.intern_instance(CheckedSourceInstanceHead::Sized, vec![element, number])
    }

    /// Applying a number to `Sized [element, number]` gives the constant-extent array.
    pub(super) fn apply_sized(&mut self, arguments: &[SourceType]) -> Result<Option<SourceType>> {
        match arguments[1] {
            SourceType::Integer { lower, upper } if lower == upper => {
                if lower < I256::ZERO || lower > I256::from(u32::MAX) {
                    return Err(Flaw::unexplained(SourceCheckError::Type));
                }
                Ok(Some(self.array_type(arguments[0], lower.as_u32())?))
            }
            SourceType::Generic { .. } => Ok(None),
            _ => Err(Flaw::unexplained(SourceCheckError::Type)),
        }
    }

    /// Two array types of unknown extent are the same only when built the same way.
    pub(super) fn sized_mismatch(&self, left: SourceType, right: SourceType) -> bool {
        let (SourceType::Array { id: a }, SourceType::Array { id: b }) = (left, right) else {
            return false;
        };
        let (a, b) = (
            &self.module.instances[a as usize],
            &self.module.instances[b as usize],
        );
        let dynamic = |head| {
            matches!(
                head,
                CheckedSourceInstanceHead::Sized | CheckedSourceInstanceHead::Slice
            )
        };
        (dynamic(a.head) || dynamic(b.head)) && a.head != b.head
            || (a.head == CheckedSourceInstanceHead::Sized && a.arguments != b.arguments)
    }

    /// A value of `[element; capacity]` is `capacity` elements long.
    pub(super) fn bind_sized_extent(&mut self, owner: usize, ty: SourceType) {
        if self.proof.numbers.is_empty() {
            return;
        }
        let SourceType::Array { id } = ty else {
            return;
        };
        let instance = &self.module.instances[id as usize];
        if instance.head != CheckedSourceInstanceHead::Sized {
            return;
        }
        let Some(number) = self.is_number_generic(instance.arguments[1]) else {
            return;
        };
        self.proof.owners[owner].extent = number.value.and_then(|value| value.identity);
    }

    /// An integer literal, a constant, or a number parameter written where a type argument
    /// goes. A type is the same on every path, so a constant that may be one of several numbers
    /// gives none, and working it out is no choice of the path being checked.
    pub(super) fn number_argument(&mut self, expression: &'a Expression) -> Result<SourceType> {
        let path = self.replay.set_aside();
        let value = self.evaluate(expression, None);
        let choices = self.replay.resume(path);
        let value = value.and_then(|value| self.scalar(value).map(|_| value));
        let value = match value {
            Ok(value)
                if value.lower == value.upper && choices.iter().all(|(_, count)| *count == 1) =>
            {
                value
            }
            Err(error)
                if error == SourceCheckError::Budget || !constants::integer_form(expression) =>
            {
                return Err(error);
            }
            _ => {
                self.constant_expression(expression)?;
                let message = "this is not one number known while compiling";
                let fix = "use a number or a constant";
                let kind = SourceCheckError::Unsupported;
                return Err(self
                    .miswritten(kind, SourceCheckCode::NotAConstant, message, fix)
                    .at(expression.span_id));
            }
        };
        Ok(SourceType::Integer {
            lower: value.lower,
            upper: value.lower,
        })
    }

    /// Each number argument is a number within its parameter's range; each type argument is
    /// not a number.
    pub(super) fn check_number_arguments(
        &mut self,
        schema: usize,
        arguments: &[SourceType],
    ) -> Result<()> {
        let ranges = self.number_ranges(schema)?;
        self.check_numbers(&ranges, arguments)
    }

    /// Each argument for a number parameter one number within the parameter's range, or a number
    /// parameter of the caller's whose range lies within it.
    pub(super) fn check_numbers(
        &mut self,
        ranges: &[Option<(I256, I256)>],
        arguments: &[SourceType],
    ) -> Result<()> {
        if ranges.is_empty() {
            return Ok(());
        }
        self.charge(arguments.len())?;
        for (position, argument) in arguments.iter().enumerate() {
            let range = ranges.get(position).copied().flatten();
            match (range, *argument) {
                (Some((lower, upper)), SourceType::Integer { lower: a, upper: b }) => {
                    if a != b {
                        let detail = "a number parameter takes one known number".to_owned();
                        return Err(self.explain(
                            SourceCheckError::Type,
                            SourceCheckCode::NotAConstant,
                            detail,
                            explain::Support::Fix("give a number or a constant".to_owned()),
                        ));
                    }
                    if a < lower || a > upper {
                        return Err(self.explain_type(
                            SourceCheckCode::NumberOutOfRange,
                            format!("this parameter takes a number in {lower} to {upper}"),
                            explain::Support::Here(format!("this is {a}")),
                        ));
                    }
                }
                (Some((lower, upper)), generic @ SourceType::Generic { .. }) => {
                    let inside = self
                        .is_number_generic(generic)
                        .is_some_and(|number| number.lower >= lower && number.upper <= upper);
                    if !inside {
                        let detail = "this is not a number within the parameter's range".to_owned();
                        return Err(self.explain(
                            SourceCheckError::Type,
                            SourceCheckCode::NumberOutOfRange,
                            detail,
                            explain::Support::Fix(
                                "give a number in the range it declares".to_owned(),
                            ),
                        ));
                    }
                }
                (Some(_), _) => {
                    let detail = "this parameter takes a number, not a type".to_owned();
                    return Err(self.explain(
                        SourceCheckError::Type,
                        SourceCheckCode::WrongTypeArguments,
                        detail,
                        explain::Support::Fix("give a number".to_owned()),
                    ));
                }
                (None, SourceType::Integer { lower, upper })
                    if !ranges.is_empty() && lower == upper =>
                {
                    let detail = "this parameter takes a type, not a number".to_owned();
                    return Err(self.explain(
                        SourceCheckError::Type,
                        SourceCheckCode::WrongTypeArguments,
                        detail,
                        explain::Support::Fix("give a type".to_owned()),
                    ));
                }
                (None, _) => {}
            }
        }
        Ok(())
    }

    /// The range of each type parameter of the function being checked that is a number, by
    /// position; empty when none is.
    pub(super) fn published_number_ranges(&mut self) -> Result<Vec<Option<(I256, I256)>>> {
        let written = self.proof.generics.len();
        self.charge(written * self.proof.numbers.len())?;
        let ranges: Vec<Option<(I256, I256)>> = (0..written)
            .map(|index| {
                self.proof
                    .numbers
                    .iter()
                    .find(|number| number.index as usize == index)
                    .map(|number| (number.lower, number.upper))
            })
            .collect();
        if ranges.iter().all(Option::is_none) {
            return Ok(Vec::new());
        }
        Ok(ranges)
    }

    /// `capacity` in a claim: the parameter itself, as a term.
    pub(super) fn number_term(&mut self, name: &str) -> Result<Term> {
        let index = self
            .proof
            .generics
            .iter()
            .position(|other| *other == name)
            .ok_or_else(|| self.unknown(name))? as u32;
        if self
            .is_number_generic(SourceType::Generic { index })
            .is_none()
        {
            return Err(self.miswritten(
                SourceCheckError::UnknownName,
                SourceCheckCode::NotAConstant,
                format!("`{name}` is a type, not a number"),
                "use a number here",
            ));
        }
        Ok(Term::Number(index))
    }

    /// A call's constraints with the number terms replaced by the numbers the call supplies.
    pub(super) fn number_constraints(
        &mut self,
        constraints: &[Constraint],
        types: &[SourceType],
    ) -> Result<Vec<Constraint>> {
        // The copy is charged where `constraints` applies it.
        let mut output = Vec::with_capacity(constraints.len());
        for constraint in constraints {
            let mut constraint = constraint.clone();
            constraint.right = self.given_term(&constraint.right, types)?;
            // The left side of a claim over arithmetic (`count * #size(item)`) or over a number
            // parameter itself names the type arguments too.
            if let Some(term) = &constraint.left_term {
                constraint.left_term = Some(self.given_term(term, types)?);
            }
            output.push(constraint);
        }
        Ok(output)
    }

    /// `term` with each number parameter of the callee replaced by the number the call gives it.
    fn given_term(&mut self, term: &Term, types: &[SourceType]) -> Result<Term> {
        self.charge(1)?;
        match term {
            Term::Arithmetic(operator, left, right) => Ok(Term::Arithmetic(
                *operator,
                Box::new(self.given_term(left, types)?),
                Box::new(self.given_term(right, types)?),
            )),
            Term::Number(index) => match types.get(*index as usize) {
                Some(SourceType::Integer { lower, upper }) if lower == upper => {
                    Ok(Term::Constant(*lower))
                }
                // The caller's own abstract number: its scalar stands in, so the claim is
                // proved from what the caller knows.
                Some(generic @ SourceType::Generic { .. }) => self
                    .is_number_generic(*generic)
                    .and_then(|number| number.value)
                    .and_then(|value| value.identity)
                    .map(Term::Identity)
                    .ok_or_else(|| Flaw::unexplained(SourceCheckError::Unsupported)),
                _ => {
                    let detail =
                        "a claim over a number parameter needs the number the call supplies"
                            .to_owned();
                    Err(self.explain(
                        SourceCheckError::Unsupported,
                        SourceCheckCode::UnsupportedClaim,
                        detail,
                        explain::Support::Here("the number is not known here".to_owned()),
                    ))
                }
            },
            other => self.substitute_term(other, types),
        }
    }
}

/// `left + factor * right`, its terms in order and none zero.
pub(super) fn add_lengths(left: &Length, right: &Length, factor: I256) -> Option<Length> {
    let mut terms = left.terms.clone();
    for (index, coefficient) in &right.terms {
        let scaled = coefficient.checked_mul(factor)?;
        match terms.iter_mut().find(|(other, _)| other == index) {
            Some((_, existing)) => *existing = existing.checked_add(scaled)?,
            None => terms.push((*index, scaled)),
        }
    }
    terms.retain(|(_, coefficient)| *coefficient != I256::ZERO);
    terms.sort_by_key(|(index, _)| *index);
    Some(Length {
        constant: left
            .constant
            .checked_add(right.constant.checked_mul(factor)?)?,
        terms,
    })
}

/// `factor * length`.
pub(super) fn scale_length(length: &Length, factor: I256) -> Option<Length> {
    let zero = Length {
        constant: I256::ZERO,
        terms: Vec::new(),
    };
    add_lengths(&zero, length, factor)
}

/// Whether `expression` names one of the number parameters `numbers` (shape only).
fn names_a_number(expression: &Expression, numbers: &[(&str, u32)], depth: u32) -> bool {
    if depth > 64 {
        return false;
    }
    match &expression.value {
        Expr::Name(name) => numbers.iter().any(|(other, _)| other == name),
        Expr::Group(inner) => names_a_number(inner, numbers, depth + 1),
        Expr::Unary { operand, .. } => names_a_number(operand, numbers, depth + 1),
        Expr::Binary { left, right, .. } => {
            names_a_number(left, numbers, depth + 1) || names_a_number(right, numbers, depth + 1)
        }
        _ => false,
    }
}

/// Whether `method` declares type parameters of its own (a bare name, `has Trait`, or `Type`),
/// as opposed to using the ones its generic type declares.
pub(super) fn writes_type_parameters(method: &Binding) -> bool {
    method.parameters.as_ref().is_some_and(|parameters| {
        parameters
            .value
            .iter()
            .any(|parameter| match &parameter.value.annotation {
                None => parameter.value.name.value != "self",
                Some(annotation) => match &annotation.value {
                    Annotation::Bound { .. } => true,
                    Annotation::Expression(expression) => {
                        matches!(&expression.value, Expr::Name(name) if name == "Type")
                    }
                    _ => false,
                },
            })
    })
}

impl<'a> Checker<'a> {
    /// `left <= right` written as a claim: `left` names a parameter, `right` is a term.
    pub(super) fn relation_constraint(
        &mut self,
        relation: &'a Expression,
        names: &[&str],
        output: &mut Vec<Constraint>,
    ) -> Result<()> {
        let Expr::Binary {
            left,
            operator,
            right,
        } = &relation.value
        else {
            return Err(self.claim_wanted(SourceCheckError::Unsupported, relation.span_id));
        };
        self.comparison(operator)?;
        // `address % 4096 = 0`: the parameter is a multiple of the modulus.
        if operator.value == BinaryOperator::Equal
            && let Expr::Binary {
                left: inner,
                operator: modulo,
                right: modulus,
            } = &left.value
            && modulo.value == BinaryOperator::Remainder
            && let Expr::Name(name) = &inner.value
            && self.constant_expression(right)? == I256::ZERO
        {
            let (slot, left_term) = match names.iter().position(|other| *other == name) {
                Some(slot) => (slot, None),
                None => (0, Some(self.number_term(name)?)),
            };
            let modulus = self.constant_expression(modulus)?;
            output.push(Constraint {
                left: slot,
                left_field: None,
                left_term,
                modulus: Some(modulus),
                operator: operator.value,
                right: Term::Constant(I256::ZERO),
            });
            return Ok(());
        }
        // `count * #size(element) <= max`: arithmetic on the left.
        if let Some(term) = self.arithmetic_term(left, names)? {
            let right = self.contract_term(right, names)?;
            output.push(Constraint {
                left: 0,
                left_field: None,
                left_term: Some(term),
                modulus: None,
                operator: operator.value,
                right,
            });
            return Ok(());
        }
        // `buffer.length < cap`: a field of a parameter on the left.
        if let Expr::Member { base, name: field } = &left.value {
            let Term::Path {
                slot,
                field,
                deeper,
            } = self.path_term(base, field, names)?
            else {
                return Err(Flaw::unexplained(SourceCheckError::Malformed));
            };
            // A deeper path on the left (`self.storage.length < cap`) is a term, not a field.
            if !deeper.is_empty() {
                let term = Term::Path {
                    slot,
                    field,
                    deeper,
                };
                let right = self.contract_term(right, names)?;
                output.push(Constraint {
                    left: 0,
                    left_field: None,
                    left_term: Some(term),
                    modulus: None,
                    operator: operator.value,
                    right,
                });
                return Ok(());
            }
            let right = self.contract_term(right, names)?;
            output.push(Constraint {
                left: slot,
                left_field: Some(field),
                left_term: None,
                modulus: None,
                operator: operator.value,
                right,
            });
            return Ok(());
        }
        let Expr::Name(name) = &left.value else {
            return Err(self
                .miswritten(
                    SourceCheckError::Unsupported,
                    SourceCheckCode::UnsupportedClaim,
                    "a claim starts with the number it is about",
                    "write it as in `count > 0`",
                )
                .at(left.span_id));
        };
        let slot = names.iter().position(|other| *other == name);
        // Not a value the call is given: a number parameter.
        let left_term = match slot {
            Some(_) => None,
            None => Some(self.number_term(name)?),
        };
        let right = self.contract_term(right, names)?;
        output.push(Constraint {
            left: slot.unwrap_or(0),
            left_field: None,
            left_term,
            modulus: None,
            operator: operator.value,
            right,
        });
        Ok(())
    }

    /// `self.len` in a claim: the position of the field in the parameter's record, read from
    /// the type the parameter was just given.
    pub(super) fn path_term(
        &mut self,
        base: &'a Expression,
        field: &'a Name,
        names: &[&str],
    ) -> Result<Term> {
        self.name(field)?;
        // `self.storage.length`: the path to `storage`, then `length` in its type.
        if let Expr::Member {
            base: inner,
            name: inner_field,
        } = &base.value
        {
            let Term::Path {
                slot,
                field: first,
                mut deeper,
            } = self.path_term(inner, inner_field, names)?
            else {
                return Err(Flaw::unexplained(SourceCheckError::Malformed));
            };
            let ty = self.path_type(slot, first, &deeper)?;
            let more = self.resolve_member_path(ty, &field.value)?;
            deeper.extend(more);
            return Ok(Term::Path {
                slot,
                field: first,
                deeper,
            });
        }
        let Expr::Name(root) = &base.value else {
            return Err(self
                .miswritten(
                    SourceCheckError::Unsupported,
                    SourceCheckCode::UnsupportedClaim,
                    "a claim reads a field of something with a name",
                    "start with a parameter, as in `buffer.length`",
                )
                .at(base.span_id));
        };
        let Some(slot) = names.iter().position(|other| *other == root) else {
            return Err(self.unknown(root).at(base.span_id));
        };
        // The parameters being declared are the first `names.len()` of `proof.names`.
        let known = self
            .proof
            .names
            .get(slot)
            .filter(|(name, _)| *name == root.as_str());
        let Some((_, value)) = known else {
            // A claim written on a type's own field: `cell Cell and cell.count = 1`.
            if self.claim_schema.is_some() {
                return self.schema_path_term(slot, field);
            }
            return Err(Flaw::unexplained(SourceCheckError::Unsupported));
        };
        let SourceType::Aggregate { id } = value.ty else {
            return Err(self
                .miswritten(
                    SourceCheckError::Type,
                    SourceCheckCode::NotARecord,
                    format!(
                        "`{root}` is {}, so it has no field `{}`",
                        self.type_phrase(value.ty),
                        field.value
                    ),
                    format!("use `{root}` itself"),
                )
                .at(field.span_id));
        };
        let schema = self.module.instances[id as usize].schema();
        self.charge(self.module.layouts[schema].schema.fields.len())?;
        let layout = &self.module.layouts[schema].schema;
        let owner = layout.name.clone();
        // A private field is read by its own module, in a header as in a body; a claim of
        // another module names an accessor.
        let own_module = schema < self.module.schemas.len();
        let mut written = field.value.clone();
        let direct = layout
            .fields
            .iter()
            .position(|candidate| candidate.name == written);
        if direct.is_none() {
            self.charge(self.accessors.len())?;
            let unfolded = self
                .accessors
                .iter()
                .find(|(type_name, method, _)| *type_name == owner && *method == field.value)
                .map(|(_, _, returned)| returned.clone());
            written = unfolded.ok_or_else(|| self.no_field(schema, &field.value))?;
            // An accessor that reads deeper (`return self.storage.length`): the whole path.
            if let Some((head, rest)) = written.split_once('.') {
                let head = head.to_owned();
                let rest = rest.to_owned();
                let layout = &self.module.layouts[schema].schema;
                let first = layout
                    .fields
                    .iter()
                    .position(|candidate| candidate.name == head)
                    .ok_or_else(|| Flaw::unexplained(SourceCheckError::UnknownName))?;
                let ty = self.instance_fields(id)?[first];
                let mut deeper = Vec::new();
                let mut ty = ty;
                for segment in rest.split('.') {
                    let path = self.resolve_member_path(ty, segment)?;
                    for step in &path {
                        ty = self.step_type(ty, *step)?;
                    }
                    deeper.extend(path);
                }
                return Ok(Term::Path {
                    slot,
                    field: first as u32,
                    deeper,
                });
            }
        }
        let layout = &self.module.layouts[schema].schema;
        let position = layout
            .fields
            .iter()
            .position(|candidate| candidate.name == written)
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::UnknownName))?;
        if layout.kind == AggregateKind::Domain {
            return Err(self.private(schema, &written));
        }
        if direct.is_some() && layout.fields[position].private && !own_module {
            return Err(self.private(schema, &written));
        }
        Ok(Term::Path {
            slot,
            field: position as u32,
            deeper: Vec::new(),
        })
    }

    /// The scalar a `Term::Number` stands for inside the method that declared it.
    pub(super) fn number_term_value(&mut self, index: u32) -> Result<Value> {
        self.proof
            .numbers
            .iter()
            .find(|number| number.index == index)
            .and_then(|number| number.value)
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Unsupported))
    }

    /// The field at `position` of the record `value`, as its own child.
    pub(super) fn field_child(&mut self, value: Value, position: u32) -> Result<Value> {
        let value = self.owner_view(value)?;
        if !matches!(value.ty, SourceType::Aggregate { .. }) {
            return Err(Flaw::unexplained(SourceCheckError::Type));
        }
        self.materialize_children(value)?;
        let owner = value
            .owner
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
        self.proof.owners[owner]
            .children
            .get(position as usize)
            .copied()
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))
    }

    /// A linear domain value as the number it holds; any other value unchanged.
    pub(super) fn domain_number(&mut self, value: Value) -> Result<Value> {
        if self.domain_bounds_of(value.ty).is_none() {
            return Ok(value);
        }
        self.field_child(value, 0)
    }
}

impl<'a> Checker<'a> {
    /// The caller's number parameter whose scalar has this identity.
    pub(super) fn identity_value(&mut self, identity: u32) -> Result<Value> {
        let value = self
            .proof
            .numbers
            .iter()
            .filter_map(|number| number.value)
            .find(|value| value.identity == Some(identity))
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Unsupported))?;
        self.scalar_facts(value)
    }
}

/// Whether `name` is written in the length of an array type in some parameter or the result of
/// `binding`: `[element; name]`, `[element; 4 * name + 8]`. A parameter of a free function so
/// used is a compile-time number, as a number parameter of a type is.
pub(super) fn names_array_length(binding: &Binding, name: &str) -> bool {
    fn within(expression: &Expression, name: &str, depth: u32) -> bool {
        if depth > 16 {
            return false;
        }
        match &expression.value {
            Expr::Array(array) => {
                array.length.as_ref().is_some_and(|length| {
                    names_a_number(&length.value, &[(name, 0)], 0)
                }) || array.elements.iter().any(|e| within(e, name, depth + 1))
            }
            Expr::PrefixedType(prefix) => within(&prefix.target, name, depth + 1),
            Expr::Group(inner) => within(inner, name, depth + 1),
            Expr::Call { arguments, .. } => arguments.value.iter().any(|argument| {
                matches!(&argument.value, Argument::Positional(e) if within(e, name, depth + 1))
            }),
            Expr::Sequence(sequence) => sequence.elements.iter().any(|e| within(e, name, depth + 1)),
            _ => false,
        }
    }
    let annotated = |annotation: &Spanned<Annotation>| match &annotation.value {
        Annotation::Expression(e) => within(e, name, 0),
        Annotation::Refined { base: Some(e), .. } => within(e, name, 0),
        _ => false,
    };
    let code_result = diagnostics::code_binding(binding).and_then(|(_, _, result)| result);
    diagnostics::declared_parameters(binding).is_some_and(|parameters| {
        parameters
            .value
            .iter()
            .any(|p| p.value.annotation.as_ref().is_some_and(annotated))
    }) || binding.annotation.as_ref().is_some_and(annotated)
        || code_result.is_some_and(annotated)
}

impl<'a> Checker<'a> {
    /// `field.member` in a claim on a field of the type being declared. The field's type must
    /// be a record declared in this module (an accessor of an imported type is not exported
    /// yet); `member` is one of its fields, or an inline accessor that returns one. A private
    /// field is named only through its accessor.
    fn schema_path_term(&mut self, slot: usize, member: &'a Name) -> Result<Term> {
        let binding = *self
            .claim_fields
            .get(slot)
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Unsupported))?;
        let annotation = binding
            .annotation
            .as_ref()
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
        let base = match &annotation.value {
            Annotation::Expression(expression) => expression,
            Annotation::Refined {
                base: Some(expression),
                ..
            } => expression,
            _ => {
                return Err(self.record_wanted(member.span_id));
            }
        };
        let head = match &base.value {
            Expr::Name(name) => name,
            Expr::Call { callee, .. } => match &callee.value {
                Expr::Name(name) => name,
                _ => {
                    return Err(self.record_wanted(member.span_id));
                }
            },
            _ => {
                return Err(self.record_wanted(member.span_id));
            }
        };
        self.charge(self.module.schemas.len())?;
        // (name, private) of each field of the type, local or imported.
        let local = self.module.schemas.iter().position(|declaration| {
            declaration.name.value == *head && matches!(declaration.body.value, TypeBody::Has(_))
        });
        let fields: Vec<(String, bool)> = match local {
            Some(target) => self
                .fields_of(self.module.schemas[target])?
                .iter()
                .map(|field| (field.name.value.clone(), field.is_private()))
                .collect(),
            None => {
                // An imported type: its checked layout lists the fields.
                self.charge(self.module.type_names.len())?;
                let (_, index) = self
                    .module
                    .type_names
                    .iter()
                    .find(|(name, _)| name == head)
                    .ok_or_else(|| self.record_wanted(member.span_id))?;
                let layout = &self.module.layouts[*index].schema;
                if layout.kind != AggregateKind::Record {
                    return Err(self.record_wanted(member.span_id));
                }
                layout
                    .fields
                    .iter()
                    .map(|field| (field.name.clone(), field.private))
                    .collect()
            }
        };
        let direct = fields.iter().position(|(name, _)| *name == member.value);
        let written = match direct {
            Some(_) => member.value.clone(),
            None => self
                .accessors
                .iter()
                .find(|(owner, method, _)| owner == head && *method == member.value)
                .map(|(_, _, field)| field.clone())
                .ok_or_else(|| {
                    let names = fields.iter().map(|(name, _)| format!("`{name}`"));
                    let names = names.collect::<Vec<_>>().join(", ");
                    let detail = format!("`{head}` has no field `{}`", member.value);
                    let fix = format!("its fields are {names}");
                    self.explain(
                        SourceCheckError::Unsupported,
                        SourceCheckCode::UnknownField,
                        detail,
                        explain::Support::Fix(fix),
                    )
                })?,
        };
        let position = fields
            .iter()
            .position(|(name, _)| *name == written)
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::UnknownName))?;
        let own = local.is_some() && local == self.claim_schema;
        if direct.is_some() && fields[position].1 && !own {
            return Err(self.private_field(head, &written));
        }
        Ok(Term::Path {
            slot,
            field: position as u32,
            deeper: Vec::new(),
        })
    }
}

impl<'a> Checker<'a> {
    fn record_wanted(&self, at: SpanId) -> Flaw {
        let message = "a claim reads into a field only when its type is a record";
        let fix = "claim something of the field itself";
        self.miswritten(
            SourceCheckError::Unsupported,
            SourceCheckCode::UnsupportedClaim,
            message,
            fix,
        )
        .at(at)
    }

    /// The type at `slot`'s `first` field and then `deeper` fields.
    fn path_type(&mut self, slot: usize, first: u32, deeper: &[u32]) -> Result<SourceType> {
        let (_, value) = *self.proof.names.get(slot).ok_or_else(|| {
            let message = "this claim reads into a type that is not worked out yet";
            let fix = "claim something of the field itself";
            self.miswritten(
                SourceCheckError::Unsupported,
                SourceCheckCode::UnsupportedClaim,
                message,
                fix,
            )
        })?;
        let mut ty = self.step_type(value.ty, first)?;
        for next in deeper {
            ty = self.step_type(ty, *next)?;
        }
        Ok(ty)
    }

    /// The type of field `index` of the record type `ty`.
    fn step_type(&mut self, ty: SourceType, index: u32) -> Result<SourceType> {
        let SourceType::Aggregate { id } = ty else {
            return Err(Flaw::unexplained(SourceCheckError::Type));
        };
        self.instance_fields(id)?
            .get(index as usize)
            .copied()
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))
    }

    /// `member` of a value of type `ty`, as field positions: a field the claim may read (one that
    /// is not private to another type), or an accessor's path, unfolded (accessors may read
    /// further accessors).
    fn resolve_member_path(&mut self, ty: SourceType, member: &str) -> Result<Vec<u32>> {
        let mut pending = vec![member.to_owned()];
        let mut ty = ty;
        let mut path = Vec::new();
        let mut steps = 0;
        while let Some(member) = pending.pop() {
            steps += 1;
            if steps > 16 {
                return Err(self.miswritten(
                    SourceCheckError::Unsupported,
                    SourceCheckCode::CircularDefinition,
                    format!("`{member}` leads back to itself"),
                    "read a field instead",
                ));
            }
            let SourceType::Aggregate { id } = ty else {
                return Err(self.miswritten(
                    SourceCheckError::Type,
                    SourceCheckCode::UnknownField,
                    format!("{} has no field `{member}`", self.type_phrase(ty)),
                    format!("leave `.{member}` out"),
                ));
            };
            let schema = self.module.instances[id as usize].schema();
            let layout = &self.module.layouts[schema].schema;
            if layout.kind == AggregateKind::Domain {
                return Err(self.private(schema, &member));
            }
            if let Some(position) = layout.fields.iter().position(|field| field.name == member) {
                if layout.fields[position].private && schema >= self.module.schemas.len() {
                    return Err(self.private(schema, &member));
                }
                path.push(position as u32);
                ty = self.step_type(ty, position as u32)?;
                continue;
            }
            let owner = layout.name.clone();
            self.charge(self.accessors.len())?;
            let target = self
                .accessors
                .iter()
                .find(|(type_name, method, _)| *type_name == owner && *method == member)
                .map(|(_, _, field)| field.clone())
                .ok_or_else(|| self.no_field(schema, &member))?;
            // Through the accessor the private field is the type's own reading of it.
            let mut segments: Vec<&str> = target.split('.').collect();
            let first = segments.remove(0);
            let layout = &self.module.layouts[schema].schema;
            let position = layout
                .fields
                .iter()
                .position(|field| field.name == first)
                .ok_or_else(|| self.no_field(schema, first))?;
            path.push(position as u32);
            ty = self.step_type(ty, position as u32)?;
            for segment in segments.into_iter().rev() {
                pending.push(segment.to_owned());
            }
        }
        Ok(path)
    }
}
