//! Claims about numbers that are not shown to hold.
use super::*;

impl<'a> Checker<'a> {
    /// Explain why `claim`, which `binding` promises when there is one, is not shown to hold.
    pub(in crate::source_check) fn unproved_claim(
        &mut self,
        error: Flaw,
        claim: &'a Expression,
        (left, right): (Value, Value),
        binding: Option<&'a Binding>,
    ) -> Flaw {
        let Expr::Binary {
            left: subject,
            operator,
            right: limit,
        } = &claim.value
        else {
            return error;
        };
        if error != SourceCheckError::Unproved {
            return error;
        }
        let mut explanation = Explanation::new(
            SourceCheckCode::ClaimNotShown,
            format!("`{}` is not shown to always hold", self.quoted(claim)),
            Support::There(claim.span_id, "claimed here".to_owned()),
        );
        let mut told = None;
        let (lower, upper) = self.known_range(left);
        let limit_range = self.known_range(right);
        if lower != upper && limit_range.0 == limit_range.1 {
            told = Some((lower, upper));
            explanation.label = Some(format!(
                "`{}` is only known to be in {lower} to {upper}",
                self.quoted(subject)
            ));
            if let Some(source) = binding.and_then(|b| self.parameter_equal_to(left, b)) {
                explanation.help = Some(format!(
                    "add `where {source} {} {}` to the parameter `{source}`, or promise less",
                    operator.value.symbol(),
                    self.quoted(limit)
                ));
            }
        }
        explanation.numbers = Numbers::Known {
            names: names_in(claim),
            told,
        };
        self.explain_with(error.kind, explanation)
    }

    /// Explain why `value` is not shown to be within the limit a refinement (`and > 0`) sets.
    pub(in crate::source_check) fn unproved_limit(
        &mut self,
        error: Flaw,
        operator: &Spanned<BinaryOperator>,
        limit: &'a Expression,
        value: Value,
    ) -> Flaw {
        if error != SourceCheckError::Unproved {
            return error;
        }
        let written = format!("{} {}", operator.value.symbol(), self.quoted(limit));
        let mut explanation = Explanation::new(
            SourceCheckCode::ClaimNotShown,
            format!("this is not shown to be `{written}`"),
            Support::There(limit.span_id, "the limit is set here".to_owned()),
        );
        let mut told = None;
        let (lower, upper) = self.known_range(value);
        if lower != upper {
            told = Some((lower, upper));
            explanation.label = Some(format!("only known to be in {lower} to {upper}"));
        }
        explanation.numbers = Numbers::Known {
            names: names_in(limit),
            told,
        };
        self.explain_with(error.kind, explanation)
    }

    /// The interval already proved for `value`, without any work.
    fn known_range(&self, value: Value) -> (I256, I256) {
        let proved = value.identity.and_then(|id| self.proof.scalars.get(id));
        proved.map_or((value.lower, value.upper), |(lower, upper)| {
            (value.lower.max(lower), value.upper.min(upper))
        })
    }

    /// The parameter of `binding` that holds the very number `value` is.
    fn parameter_equal_to(&self, value: Value, binding: &'a Binding) -> Option<&'a str> {
        let identity = value.identity?;
        let parameters = diagnostics::declared_parameters(binding)?;
        parameters.value.iter().find_map(|parameter| {
            let name = parameter.value.name.value.as_str();
            let at = self.proof.names.position(name)?;
            let held = self.proof.names[at].1.identity?;
            let same = held == identity || value.affine == Some((held, I256::ZERO));
            same.then_some(name)
        })
    }

    /// Explain which requirement of `function` a call does not meet, and what it was given.
    pub(in crate::source_check) fn unmet_requirement(
        &mut self,
        error: Flaw,
        function: usize,
        constraint: &Constraint,
        arguments: &[(&'a Expression, SourceType)],
    ) -> Flaw {
        if error != SourceCheckError::Unproved {
            return error;
        }
        let Some((name, parameters)) = self.written_parameters(function, arguments.len()) else {
            let name = self.module.functions[function].as_ref();
            let name = name.map_or("the function", |known| known.signature.name.as_str());
            let message = format!("this call is not shown to meet what `{name}` requires");
            return self.explain_with(
                error.kind,
                Explanation::new(SourceCheckCode::ClaimNotShown, message, Support::meet_it()),
            );
        };
        let names: Vec<&str> = parameters
            .iter()
            .map(|parameter| parameter.value.name.value.as_str())
            .collect();
        let mut used = Vec::new();
        let Some(claim) = claim_text(constraint, &names, &mut used) else {
            let message = format!("this call is not shown to meet what `{name}` requires");
            return self.explain_with(
                error.kind,
                Explanation::new(SourceCheckCode::ClaimNotShown, message, Support::meet_it()),
            );
        };
        used.sort_unstable();
        used.dedup();
        let given: Vec<String> = used
            .iter()
            .map(|slot| {
                format!(
                    "`{}` is `{}`",
                    names[*slot],
                    self.quoted(arguments[*slot].0)
                )
            })
            .collect();
        let mut explanation = Explanation::new(
            SourceCheckCode::ClaimNotShown,
            format!("`{name}` requires `{claim}`, which is not shown to hold here"),
            Support::meet_it(),
        );
        explanation.label = (!given.is_empty()).then(|| given.join(", "));
        let declared = used
            .iter()
            .filter_map(|slot| parameters[*slot].value.annotation.as_ref())
            .find(|annotation| {
                matches!(&annotation.value, Annotation::Refined { .. })
                    || matches!(&annotation.value, Annotation::Domain { domain, .. }
                        if !domain.refinements.is_empty())
            });
        if let Some(annotation) = declared {
            explanation
                .related
                .push((annotation.span_id, "required here".to_owned()));
        }
        self.explain_with(error.kind, explanation)
    }

    /// The name and value parameters of a function of this module, when all `count` are values.
    pub(super) fn written_parameters(
        &self,
        function: usize,
        count: usize,
    ) -> Option<(&'a str, &'a [Spanned<ast::Parameter>])> {
        let binding = self.function_binding(function)?;
        let parameters = diagnostics::declared_parameters(binding)?;
        (parameters.value.len() == count)
            .then_some((binding.name.value.as_str(), parameters.value.as_slice()))
    }

    /// Where a function of this module is written.
    pub(super) fn function_binding(&self, function: usize) -> Option<&'a Binding> {
        let mut names = self.module.function_names.iter();
        let (name, _) = names.find(|(_, index)| *index == function)?;
        let files = self.files;
        let mut items = files.iter().flat_map(|file| &file.items);
        items.find_map(|item| match &item.value {
            Item::Binding(binding) if binding.name.value == *name => Some(&**binding),
            _ => None,
        })
    }

    pub(in crate::source_check) fn impossible(
        &mut self,
        error: Flaw,
        annotation: &'a Spanned<Annotation>,
        subject: &str,
        value: Value,
    ) -> Flaw {
        if error != SourceCheckError::Type {
            return error;
        }
        let mut explanation = Explanation::new(
            SourceCheckCode::ImpossibleClaim,
            format!("no value of `{subject}` can meet everything required of it here"),
            Support::Here(format!("it is at most {}", self.type_phrase(value.ty))),
        );
        explanation.numbers = Numbers::Unrelated;
        self.explain_with(error.kind, explanation)
            .at(annotation.span_id)
    }

    pub(in crate::source_check) fn not_within(
        &mut self,
        error: Flaw,
        value: Value,
        lower: Value,
        upper: Value,
    ) -> Flaw {
        if error != SourceCheckError::Unproved {
            return error;
        }
        let range = SourceType::Integer {
            lower: lower.lower,
            upper: upper.upper,
        };
        let known = self.type_phrase(SourceType::Integer {
            lower: value.lower,
            upper: value.upper,
        });
        let single = value.lower == value.upper;
        let only = if single { "" } else { "only known to be " };
        let wanted = self.type_phrase(range);
        let mut explanation = Explanation::new(
            SourceCheckCode::NumberOutOfRange,
            format!("{wanted} is required here"),
            Support::Here(format!("this is {only}{known}")),
        );
        explanation.numbers = Numbers::told((value.lower, value.upper));
        if !single {
            explanation.help = Some(MEET_IT.to_owned());
        }
        self.explain_with(error.kind, explanation)
    }

    pub(in crate::source_check) fn outside_domain(
        &mut self,
        error: Flaw,
        value: Value,
        domain: SourceType,
        (lower, upper): (I256, I256),
    ) -> Flaw {
        let found = self.type_phrase(SourceType::Integer {
            lower: value.lower,
            upper: value.upper,
        });
        let holds = self.type_phrase(SourceType::Integer { lower, upper });
        let mut explanation = Explanation::new(
            SourceCheckCode::NumberOutOfRange,
            format!("{} holds {holds}", self.type_phrase(domain)),
            Support::Misfit {
                expected: domain,
                found,
            },
        );
        explanation.numbers = Numbers::told((value.lower, value.upper));
        explanation.related.extend(self.domain_declaration(domain));
        self.explain_with(error.kind, explanation)
    }

    /// Where `domain` is declared, when a file of this module does.
    pub(in crate::source_check) fn domain_declaration(
        &self,
        domain: SourceType,
    ) -> Option<(SpanId, String)> {
        let SourceType::Aggregate { id } = domain else {
            return None;
        };
        let schema = self.module.instances[id as usize].schema();
        let declaration = self.module.schemas.get(schema)?;
        let label = format!("{} is declared here", self.type_phrase(domain));
        Some((declaration.name.span_id, label))
    }

    /// The `values` of a record of `schema` are not shown to meet a claim its fields make.
    pub(in crate::source_check) fn unmet_claim(
        &mut self,
        error: Flaw,
        schema: usize,
        constraint: &Constraint,
        values: &[Value],
    ) -> Flaw {
        if error != SourceCheckError::Unproved {
            return error;
        }
        let layout = &self.module.layouts[schema].schema;
        let names: Vec<&str> = layout.fields.iter().map(|f| f.name.as_str()).collect();
        let mut used = Vec::new();
        let claim = claim_text(constraint, &names, &mut used);
        used.sort_unstable();
        used.dedup();
        let mut explanation = Explanation::new(
            SourceCheckCode::ClaimNotShown,
            match claim {
                Some(claim) => format!(
                    "`{}` requires `{claim}` of its fields, which is not shown to hold here",
                    layout.name
                ),
                None => format!(
                    "these values are not shown to meet what `{}` requires of its fields",
                    layout.name
                ),
            },
            Support::meet_it(),
        );
        let given: Vec<String> = used
            .iter()
            .map(|slot| format!("`{}` is {}", names[*slot], self.value_phrase(values[*slot])))
            .collect();
        explanation.label = (!given.is_empty()).then(|| given.join(", "));
        if let Some(declaration) = self.module.schemas.get(schema) {
            let at = declaration.name.span_id;
            explanation.related.push((at, "required here".to_owned()));
        }
        self.explain_with(error.kind, explanation)
    }
}

/// `constraint` as its author could have written it, and the parameters it speaks of. None when
/// it speaks of something without a name here.
fn claim_text(constraint: &Constraint, names: &[&str], used: &mut Vec<usize>) -> Option<String> {
    if constraint.left_field.is_some() {
        return None;
    }
    let left = match &constraint.left_term {
        Some(term) => term_text(term, names, used)?,
        None => term_text(&Term::Slot(constraint.left), names, used)?,
    };
    if let Some(modulus) = constraint.modulus {
        return Some(format!("{left} % {modulus} = 0"));
    }
    let right = term_text(&constraint.right, names, used)?;
    Some(format!("{left} {} {right}", constraint.operator.symbol()))
}

fn term_text(term: &Term, names: &[&str], used: &mut Vec<usize>) -> Option<String> {
    match term {
        Term::Slot(slot) => {
            let name = names.get(*slot)?;
            used.push(*slot);
            Some((*name).to_owned())
        }
        Term::Constant(value) => Some(value.to_string()),
        Term::Arithmetic(operator, left, right) => {
            let symbol = match operator {
                CheckedArithmetic::Add => "+",
                CheckedArithmetic::Subtract => "-",
                CheckedArithmetic::Multiply => "*",
                _ => return None,
            };
            let mut side = |term: &Term| {
                let text = term_text(term, names, used)?;
                Some(match term {
                    Term::Arithmetic(..) => format!("({text})"),
                    _ => text,
                })
            };
            Some(format!("{} {symbol} {}", side(left)?, side(right)?))
        }
        _ => None,
    }
}
