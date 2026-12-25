//! Ranges as type arguments, and taking one apart: `range is lower to upper`.
//!
//! The compiler knows no `.min` or `.max` of its own for a user type: `domain of T` and
//! `a to b` are range values, a type argument takes one (`Range(domain of Byte)`), and the
//! library writes `min` and `max` itself. The one primitive it offers for that is taking the
//! range apart: `domain of Byte is lower to upper` binds the integers the range starts and ends
//! at, known at check time.
//!
//! Inside a generic body `r` is not known, so each end is some value of `r` (it is in the
//! range). A function whose whole body takes one end of a range parameter is marked, so a call
//! that knows the range (`Range(domain of Byte).max()`) answers with the exact number.

use super::*;

/// The end of a range parameter a function answers with, and the type parameter it reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct BoundQuery {
    pub upper: bool,
    pub generic: usize,
}

/// The whole bytes (1, 2, 4, 8, 16, 32) a range needs: signed when it reaches below zero.
pub(super) fn bytes_for(lower: I256, upper: I256) -> u32 {
    let bits = if lower < I256::ZERO {
        let below = 256 - (-lower - I256::ONE).leading_zeros();
        let above = 256 - upper.max(I256::ZERO).leading_zeros();
        below.max(above) + 1
    } else {
        256 - upper.leading_zeros()
    };
    let mut bytes = 1;
    while bytes * 8 < bits {
        bytes *= 2;
    }
    bytes
}

impl<'a> Checker<'a> {
    /// `domain of T`: the range `T` declares, as a type.
    pub(super) fn domain_type(&mut self, ty: SourceType) -> Result<SourceType> {
        self.charge(2)?;
        match ty {
            SourceType::Integer { .. } => Ok(ty),
            other => {
                let Some((lower, upper)) = self.domain_bounds_of(other) else {
                    let detail = format!(
                        "`domain of` reads the range a number type declares, but this is {}",
                        self.type_phrase(other)
                    );
                    return Err(self.explain(SourceCheckError::Type, detail));
                };
                Ok(SourceType::Integer { lower, upper })
            }
        }
    }

    /// `a to b` where a type argument goes: the integers from `a` through `b`.
    pub(super) fn range_type(
        &mut self,
        expression: &'a Expression,
        start: &'a Expression,
        to_keyword: SpanId,
        end: &'a Expression,
    ) -> Result<SourceType> {
        self.child(expression.span_id, start.span_id)?;
        self.child(expression.span_id, to_keyword)?;
        self.child(expression.span_id, end.span_id)?;
        self.token(to_keyword, "to")?;
        self.charge(4)?;
        let (SourceType::Integer { lower, .. }, SourceType::Integer { lower: upper, .. }) =
            (self.number_argument(start)?, self.number_argument(end)?)
        else {
            return Err(SourceCheckError::Malformed);
        };
        if lower > upper {
            let detail = format!("the range {lower} to {upper} is empty");
            return Err(self.explain(SourceCheckError::Type, detail));
        }
        Ok(SourceType::Integer { lower, upper })
    }

    /// `range is lower to upper`: the two ends of a range, each bound to its name. The range is
    /// a type (`domain of Byte`, `1 to 9`, a type parameter), so both ends are known while
    /// compiling; of a type parameter each is some value of it.
    pub(super) fn range_ends(
        &mut self,
        pattern: &'a DestructureStatement,
        parent: SpanId,
    ) -> Result<()> {
        let (lower, upper) = pattern.ends().ok_or(SourceCheckError::Malformed)?;
        if let Expr::Name(name) = &pattern.subject().value
            && self.local_position(name)?.is_some()
        {
            let detail = format!(
                "`{name} is lower to upper` takes apart a range, which is a type; a value is taken apart by its case or its fields, `{name} is (a, b)`"
            );
            return Err(self.explain(SourceCheckError::Unsupported, detail));
        }
        self.child(parent, pattern.value.span_id)?;
        self.child(parent, pattern.keyword)?;
        self.child(parent, pattern.pattern.span_id)?;
        self.token(pattern.keyword, "is")?;
        self.charge(4)?;
        let scope = self.generic_scope();
        let ty = self.resolve_type(pattern.subject(), &scope)?;
        // A declared domain stands for the range it holds.
        let ty = match self.domain_bounds_of(ty) {
            Some((lower, upper)) => SourceType::Integer { lower, upper },
            None => ty,
        };
        let ends = match ty {
            SourceType::Integer { lower, upper } => {
                [Value::integer(lower, lower), Value::integer(upper, upper)]
            }
            // A range not known yet: each end is some value inside it.
            generic @ SourceType::Generic { .. } => {
                let mut ends = [self.fresh_value(generic)?, self.fresh_value(generic)?];
                for end in &mut ends {
                    // The compiler makes it, as the machine makes a bodiless function's result, and
                    // an end of a range is a number: free to copy and to leave unused.
                    if let Some(owner) = end.owner {
                        self.proof.owners[owner].owed.drained = true;
                        self.proof.owners[owner].unrestricted = true;
                        self.proof.owners[owner].owed.live = false;
                    }
                }
                ends
            }
            other => {
                let detail = format!(
                    "`lower to upper` takes a range apart, but this is {}",
                    self.type_phrase(other)
                );
                return Err(self.explain(SourceCheckError::Type, detail));
            }
        };
        for (name, end) in [lower, upper].into_iter().zip(ends) {
            let name = self.name(name)?;
            if name != "_" {
                self.insert(name, end)?;
            }
        }
        Ok(())
    }

    /// `#size(T)` or `#alignment(T)`.
    pub(super) fn bound_query(
        &mut self,
        expression: &'a Expression,
        callee: &'a Expression,
        arguments: &'a Spanned<Vec<Spanned<Argument>>>,
    ) -> Result<Value> {
        let Expr::Query { hash, name: query } = &callee.value else {
            return Err(SourceCheckError::Malformed);
        };
        self.child(expression.span_id, callee.span_id)?;
        self.child(expression.span_id, arguments.span_id)?;
        self.child(callee.span_id, *hash)?;
        self.child(callee.span_id, query.span_id)?;
        self.token(*hash, "#")?;
        self.name(query)?;
        self.charge(4)?;
        if !matches!(query.value.as_str(), "size" | "alignment") {
            return Err(SourceCheckError::Unsupported);
        }
        let [argument] = arguments.value.as_slice() else {
            return Err(SourceCheckError::Type);
        };
        self.child(arguments.span_id, argument.span_id)?;
        let Argument::Positional(written) = &argument.value else {
            return Err(SourceCheckError::Type);
        };
        self.child(argument.span_id, written.span_id)?;
        let scope = self.generic_scope();
        // What a query reads is a type: a value (`#size(x)`) is not one.
        let ty = self
            .resolve_type(written, &scope)
            .map_err(|error| match error {
                SourceCheckError::UnknownName => SourceCheckError::Unsupported,
                other => other,
            })?;
        self.layout_query(ty, query.value == "alignment")
    }

    /// The end of a range parameter a function body answers with, when it does nothing else.
    pub(super) fn bound_query_of(&self, binding: &Binding) -> Option<BoundQuery> {
        let expression = &binding.value.as_ref()?.expression;
        // `r is _lower to upper` then `upper`: one end of a range parameter, and nothing else.
        if let Expr::Block(block) = &expression.value
            && let [taken, answered] = block.statements.as_slice()
            && let Statement::Destructure(pattern) = &taken.value
            && let Some((lower, upper)) = pattern.ends()
        {
            let (Statement::Expression(answer)
            | Statement::Return(ReturnStatement {
                value: Some(answer),
            })) = &answered.value
            else {
                return None;
            };
            let Expr::Name(answer) = &answer.value else {
                return None;
            };
            let upper = match answer {
                name if *name == upper.value => true,
                name if *name == lower.value => false,
                _ => return None,
            };
            let Expr::Name(parameter) = &pattern.value.value else {
                return None;
            };
            let generic = self
                .proof
                .generics
                .iter()
                .position(|name| *name == parameter.as_str())?;
            return Some(BoundQuery { upper, generic });
        }
        None
    }

    /// What a call of a bound-query function answers when the range is known.
    pub(super) fn known_bound(
        &self,
        query: Option<BoundQuery>,
        types: &[SourceType],
    ) -> Option<Value> {
        let query = query?;
        let SourceType::Integer { lower, upper } = *types.get(query.generic)? else {
            return None;
        };
        let bound = if query.upper { upper } else { lower };
        Some(Value::integer(bound, bound))
    }
}

/// `domain of Byte is lower to upper` or `1 to 9 is lower to upper`: the ends of what is written
/// as a range. A type parameter, `r is lower to upper`, is a range too, known only once resolved.
pub(super) fn range_shaped(statement: &DestructureStatement) -> bool {
    statement.ends().is_some()
        && match &statement.subject().value {
            Expr::Unary { operator, .. } => operator.value == UnaryOperator::DomainOf,
            Expr::Range { .. } => true,
            _ => false,
        }
}
