//! The result a provided trait gives a method.
//!
//! `Add(result) has add(self, rhs Self) result` leaves the result to whoever provides it:
//! `SignedBigInt has Add(IntegerResult)` says the result of its `add` is `IntegerResult`. A
//! method that leaves its result off takes that type; one that writes a result must write
//! exactly it, or a range within the trait's range, so a caller reading the trait can rely on
//! what the method returns. That holds for borrows too: a method borrows from its arguments only
//! what the trait's own method is published to.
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

    /// The method's result once its traits have spoken: a written type must be each trait's, a
    /// written range within each trait's, and an omitted result is one that satisfies them all.
    pub(super) fn trait_supplied_result(
        &mut self,
        written: Option<SourceType>,
    ) -> Result<Option<SourceType>> {
        let results = std::mem::take(&mut self.proof.trait_results);
        let mut required = Vec::with_capacity(results.len());
        for result in &results {
            required.push(match *result {
                TraitResult::Type(expression) => {
                    let scope = self.generic_scope();
                    (self.resolve_type(expression, &scope)?, false)
                }
                TraitResult::Range(annotation) => (self.annotation_type(annotation)?, true),
            });
        }
        self.proof.trait_results = results;
        let Some(result) = written.or_else(|| shared_result(&required)) else {
            return Ok(None);
        };
        for (required, ranged) in required {
            let kept = match (ranged, required, result) {
                (
                    true,
                    SourceType::Integer { lower, upper },
                    SourceType::Integer {
                        lower: least,
                        upper: most,
                    },
                ) => lower <= least && most <= upper,
                _ => result == required,
            };
            if !kept {
                let verb = if ranged { "be within" } else { "be" };
                let named = match required {
                    SourceType::Integer { lower, upper } => format!("{lower} to {upper}"),
                    _ => self.type_label(required),
                };
                let detail =
                    format!("the result must {verb} `{named}`, which the provided trait names");
                return Err(self.explain(
                    SourceCheckError::Type,
                    SourceCheckCode::TraitMethodMismatch,
                    detail,
                    explain::Support::Fix("change the result, or the trait's argument".to_owned()),
                ));
            }
        }
        Ok(Some(result))
    }

    /// The bodiless methods `method` of `receiver` provides, one for each trait that declares it.
    pub(super) fn promised_methods(
        &mut self,
        receiver: Option<usize>,
        method: &str,
    ) -> Result<Vec<usize>> {
        let Some(receiver) = receiver else {
            return Ok(Vec::new());
        };
        let provides = self.module.layouts[receiver].schema.provides.clone();
        self.charge(provides.len())?;
        let mut promised = Vec::new();
        for name in provides {
            promised.extend(self.searched_symbol(&format!("{name}.{method}"), true)?);
        }
        Ok(promised)
    }

    /// Holds the method to what its traits publish, which is all a caller through one knows:
    /// its result borrows nothing they do not say, and it is given an address only where
    /// they are.
    pub(super) fn follow_traits(&mut self, method: &str) -> Result<()> {
        for promised in self.promised_methods(self.proof.receiver_schema, method)? {
            let promised = self.function_interface(promised)?;
            self.charge_product(
                self.proof.result_sources.len() + 1,
                promised.result_sources.len() + 1,
            )?;
            let unsaid = self.proof.result_sources.iter().find(|source| {
                !promised.result_sources.iter().any(|said| {
                    said.argument == source.argument && (said.exclusive || !source.exclusive)
                })
            });
            if let Some(source) = unsaid {
                let detail = format!(
                    "the result borrows from `{}`, which `{}` does not say",
                    self.proof.names[source.argument].0, promised.signature.name
                );
                return Err(self.explain(SourceCheckError::BorrowEscape, SourceCheckCode::BorrowEscape, detail, explain::Support::Fix("return a value that borrows nothing, or name the type that borrows as the trait's result".to_owned())));
            }
            if self.proof.result_borrow.is_some()
                && self.proof.result_borrow != promised.result_borrow
            {
                let detail = format!(
                    "the result is a borrow, which `{}` does not say",
                    promised.signature.name
                );
                return Err(self.explain(
                    SourceCheckError::BorrowEscape,
                    SourceCheckCode::BorrowEscape,
                    detail,
                    explain::Support::Fix("return the value itself".to_owned()),
                ));
            }
            self.proof
                .addressed
                .retain(|at| promised.signature.addressed.contains(at));
        }
        Ok(())
    }
}

/// The result a method takes when it writes none: a type a trait names, else what the traits'
/// ranges have in common. Ranges with nothing in common leave the first, which the rest refuse.
fn shared_result(required: &[(SourceType, bool)]) -> Option<SourceType> {
    if let Some((named, _)) = required.iter().find(|(_, ranged)| !ranged) {
        return Some(*named);
    }
    let (first, _) = *required.first()?;
    Some(
        required
            .iter()
            .fold(first, |shared, (other, _)| match (shared, *other) {
                (
                    SourceType::Integer { lower, upper },
                    SourceType::Integer {
                        lower: least,
                        upper: most,
                    },
                ) if lower.max(least) <= upper.min(most) => SourceType::Integer {
                    lower: lower.max(least),
                    upper: upper.min(most),
                },
                _ => shared,
            }),
    )
}
