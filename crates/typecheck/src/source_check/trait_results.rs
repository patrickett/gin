//! The result a provided trait gives a method.
//!
//! `Add(result) has add(self, rhs Self) result` leaves the result to whoever provides it:
//! `SignedBigInt has Add(IntegerResult)` says the result of its `add` is `IntegerResult`. A
//! method that leaves its result off takes that type; one that writes a result must write
//! exactly it, or a range within the trait's range, so a caller reading the trait can rely on
//! what the method returns.
use super::*;

#[derive(Clone, Copy)]
pub enum TraitResult<'a> {
    Type(&'a Expression),
    Range(&'a Spanned<Annotation>),
}

impl<'a> Checker<'a> {
    /// The argument written for the trait parameter that `candidate`'s result is, where
    /// `candidate` is the trait's declaration of the method and `arguments` those the type
    /// applied the trait to.
    pub(super) fn trait_result_argument(
        &mut self,
        provided: &'a TypeDeclaration,
        candidate: &'a Binding,
        arguments: &'a [Spanned<Argument>],
    ) -> Result<Option<TraitResult<'a>>> {
        // Written as variants, the result is the trait's sum, which the provider's header must
        // repeat (`provider_result` in `sums.rs`), not a type to resolve.
        if !candidate.alternatives.is_empty() {
            return Ok(None);
        }
        let Some(annotation) = &candidate.annotation else {
            return Ok(None);
        };
        let written = match &annotation.value {
            Annotation::Expression(written)
            | Annotation::Refined {
                base: Some(written),
                ..
            } => written,
            Annotation::Domain { .. } => return Ok(Some(TraitResult::Range(annotation))),
            _ => return Ok(None),
        };
        // A result the trait writes outright (`Self`, `Bool`) is the same for every provider.
        let (Some(parameters), Expr::Name(result)) = (&provided.parameters, &written.value) else {
            return Ok(Some(TraitResult::Type(written)));
        };
        self.charge(parameters.value.len())?;
        let Some(position) = parameters
            .value
            .iter()
            .position(|parameter| parameter.value.name.value == *result)
        else {
            return Ok(Some(TraitResult::Type(written)));
        };
        Ok(
            match arguments.get(position).map(|argument| &argument.value) {
                Some(Argument::Positional(argument)) => Some(TraitResult::Type(argument)),
                _ => None,
            },
        )
    }

    /// The method's result once its trait has spoken: a written type must be the trait's, a
    /// written range no wider than the trait's, and an omitted result is the trait's.
    pub(super) fn trait_supplied_result(
        &mut self,
        written: Option<SourceType>,
    ) -> Result<Option<SourceType>> {
        let (required, verb) = match self.proof.trait_result {
            None => return Ok(written),
            Some(TraitResult::Type(expression)) => {
                let scope = self.generic_scope();
                (self.resolve_type(expression, &scope)?, "be")
            }
            Some(TraitResult::Range(annotation)) => {
                (self.annotation_type(annotation)?, "be within")
            }
        };
        let Some(written) = written else {
            return Ok(Some(required));
        };
        let kept = match (self.proof.trait_result, required, written) {
            (
                Some(TraitResult::Range(_)),
                SourceType::Integer { lower, upper },
                SourceType::Integer {
                    lower: least,
                    upper: most,
                },
            ) => lower <= least && most <= upper,
            _ => written == required,
        };
        if kept {
            return Ok(Some(written));
        }
        let named = match required {
            SourceType::Integer { lower, upper } => format!("{lower} to {upper}"),
            _ => self.type_label(required),
        };
        let detail = format!("the result must {verb} `{named}`, which the provided trait names");
        Err(self.explain(SourceCheckError::Type, detail))
    }
}
