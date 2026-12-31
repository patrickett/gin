//! Coarse first-failure contexts, attached only at semantic phase boundaries.
use super::*;
use diagnostic::{Evidence, RelatedSpan};

pub(super) type DiagnosticResult<T> = std::result::Result<T, SourceCheckFailure>;

/// The unchanged checker error, optionally located in the current source snapshot.
///
/// A span identifies an enclosing declaration, schema body, or import being checked,
/// not necessarily the precise culprit. This is first-error context, not production
/// diagnostic parity or multi-error checking. A budget failure is located where the budget
/// ran out, which need not be what spent it. Failures without an established valid source
/// context have no span.
///
/// No source text, AST, or dependency source is retained in this value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceCheckFailure {
    pub error: SourceCheckError,
    /// The mistake, told more exactly than `error`, which is what the checker recovers by.
    pub code: SourceCheckCode,
    pub span: Option<Span>,
    /// Index into the checked file list; present exactly when `span` is.
    pub file: Option<usize>,
    /// The exact expression being checked when the error arose, when it lies inside `span`.
    /// Unlike `span` this is not a declaration but the innermost expression last visited.
    pub culprit: Option<Span>,
    /// What the checker had proved about the names in scope at the failure.
    pub facts: Vec<SourceFact>,
    /// What the checker says of it, when it says more than the kind of error does.
    pub explanation: Option<diagnostic::Explanation>,
}

/// One proved fact about a name in scope, as the checker held it at a failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceFact {
    /// `lower <= name <= upper`, the interval the checker proved.
    Interval {
        name: String,
        lower: I256,
        upper: I256,
    },
    /// `name` is exactly this value.
    Known { name: String, value: I256 },
    /// `name` is a multiple of `modulus`.
    Multiple { name: String, modulus: I256 },
    /// `name = base + offset`: the same number as `base`, offset by a constant.
    Offset {
        name: String,
        base: String,
        offset: I256,
    },
    /// `left <operator> right`, a relation between two names (`<`, `<=`, `>`, `>=`, `=`).
    Relation {
        left: String,
        operator: &'static str,
        right: String,
    },
}

impl SourceFact {
    fn names(&self) -> (&str, Option<&str>) {
        match self {
            Self::Interval { name, .. }
            | Self::Known { name, .. }
            | Self::Multiple { name, .. } => (name, None),
            Self::Offset { name, base, .. } => (name, Some(base)),
            Self::Relation { left, right, .. } => (left, Some(right)),
        }
    }

    /// Those of `facts` about a name `read` or one of `names`, or about a name that another of
    /// them ties to one. All of them when what is read is not known.
    fn about<'f>(facts: &'f [Self], read: Option<Vec<&str>>, names: &[String]) -> Vec<&'f Self> {
        let Some(read) = read else {
            return facts.iter().collect();
        };
        let mut names: Vec<&str> = read
            .into_iter()
            .chain(names.iter().map(String::as_str))
            .collect();
        let mut at = 0;
        while let Some(name) = names.get(at).copied() {
            at += 1;
            for fact in facts {
                let tied = match fact.names() {
                    (one, Some(other)) if one == name => other,
                    (other, Some(one)) if one == name => other,
                    _ => continue,
                };
                if !names.contains(&tied) {
                    names.push(tied);
                }
            }
        }
        let told = |fact: &&Self| names.contains(&fact.names().0);
        facts.iter().filter(told).collect()
    }

    /// Whether it says more of a value than that it is in `lower` to `upper`. Of a value that is
    /// one number, there is no more to say.
    fn adds_to(&self, (lower, upper): (I256, I256)) -> bool {
        let same =
            matches!(self, Self::Interval { lower: a, upper: b, .. } if (*a, *b) == (lower, upper));
        lower != upper && !same
    }
}

/// The fact as the claim it makes: `0 <= n <= 9`, `k = 7`, `n < m`.
impl std::fmt::Display for SourceFact {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Interval { name, lower, upper } => write!(out, "{lower} <= {name} <= {upper}"),
            Self::Known { name, value } => write!(out, "{name} = {value}"),
            Self::Multiple { name, modulus } => write!(out, "{name} % {modulus} = 0"),
            Self::Offset { name, base, offset } if *offset == I256::ZERO => {
                write!(out, "{name} = {base}")
            }
            Self::Offset { name, base, offset } => write!(out, "{name} = {base} + {offset}"),
            Self::Relation {
                left,
                operator,
                right,
            } => write!(out, "{left} {operator} {right}"),
        }
    }
}

impl SourceCheckFailure {
    /// A failure that belongs to no place in the source.
    pub(super) fn bare(error: SourceCheckError) -> Self {
        Self {
            error,
            code: error.code(),
            span: None,
            file: None,
            culprit: None,
            facts: Vec::new(),
            explanation: None,
        }
    }
}

/// A condition worth telling the author about that does not stop the check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceCheckNoteKind {
    /// A loop body or a branch of a conditional that can never run, given what is known.
    UnreachableCode,
    /// A statement's value is dropped: it is not the function's last line, and not `()`.
    UnusedValue,
    /// A function's last line is `return value`: the value alone is what the function returns.
    RedundantReturn,
}

impl SourceCheckNoteKind {
    /// The code a note is reported under; that it is a warning comes from the code.
    pub fn code(self) -> SourceCheckCode {
        match self {
            Self::UnreachableCode => SourceCheckCode::UnreachableCode,
            Self::UnusedValue => SourceCheckCode::UnusedValue,
            Self::RedundantReturn => SourceCheckCode::RedundantReturn,
        }
    }
}

/// A non-fatal finding, located the same coarse way a failure is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceCheckNote {
    pub kind: SourceCheckNoteKind,
    pub span: Option<Span>,
    /// Index into the checked file list; present exactly when `span` is.
    pub file: Option<usize>,
    pub explanation: diagnostic::Explanation,
}

/// Check a standalone source snapshot with optional first-failure context.
///
/// Acceptance, first-error ordering, and work limits are identical to [`check_file`].
/// Locations are coarse semantic contexts; see [`SourceCheckFailure`].
pub fn check_file_diagnostic(
    source: &SourceFile,
    limits: crate::Limits,
) -> DiagnosticResult<CheckedSourceFile> {
    Ok(modules::check("", std::slice::from_ref(source), &[], &[], limits)?.checked)
}

/// Carries the original enclosing item without a second source traversal.
pub(super) struct FunctionDeclaration<'a> {
    pub binding: &'a Binding,
    pub span: SpanId,
    /// The schema whose `has` block declares this method; `None` for free functions.
    pub receiver: Option<usize>,
    /// The operator written by `#infix` on this method.
    pub infix: Option<InfixOperator>,
    /// Copied into the type from a trait it provides.
    pub provided: bool,
    /// What each provided trait that declares this method asks of its result.
    pub trait_results: Vec<TraitResult<'a>>,
    /// The trait whose bodiless method this is: the signature a call through a bound reads.
    pub abstract_trait: Option<&'a TypeDeclaration>,
    /// This declares the code of a binding that is machine code, not the binding itself.
    pub code_part: bool,
}

pub(super) use super::CODE_SUFFIX;

/// What `write: code as (file Word) Word` writes: the code, then the parameters and result of
/// the function type it is given.
pub(super) type CodeBinding<'a> = (
    &'a Expression,
    &'a Spanned<Vec<Spanned<ast::Parameter>>>,
    Option<&'a Spanned<Annotation>>,
);

/// A binding whose value is code given a function type: a function that is machine code.
pub(super) fn code_binding(binding: &Binding) -> Option<CodeBinding<'_>> {
    if binding.parameters.is_some() || binding.annotation.is_some() {
        return None;
    }
    let value = binding.value.as_ref()?;
    if value.operator.value != BindingOperator::Colon {
        return None;
    }
    let Expr::Cast { value, target, .. } = &value.expression.value else {
        return None;
    };
    let Expr::FunctionType { parameters, result } = &target.value else {
        return None;
    };
    Some((value, parameters, result.as_deref()))
}

/// The parameters a function declares: in its header, or in the function type its code is given.
pub(super) fn declared_parameters(
    binding: &Binding,
) -> Option<&Spanned<Vec<Spanned<ast::Parameter>>>> {
    binding
        .parameters
        .as_ref()
        .or_else(|| code_binding(binding).map(|(_, parameters, _)| parameters))
}

/// Every parameterised `has` member is a method of the type, whether or not it takes
/// `self`; members without parameters are fields.
pub(super) fn is_method(binding: &Binding) -> bool {
    binding.parameters.is_some()
}

/// `self` names the receiver only as the first parameter.
pub(super) fn self_is_misplaced(binding: &Binding) -> bool {
    binding.parameters.as_ref().is_some_and(|parameters| {
        parameters
            .value
            .iter()
            .skip(1)
            .any(|parameter| parameter.value.name.value == "self")
    })
}

impl Checker<'_> {
    /// A flaw about the expression being visited, or about another once told `at` which.
    pub(super) fn explain(
        &self,
        kind: SourceCheckError,
        code: SourceCheckCode,
        detail: String,
        support: explain::Support,
    ) -> Flaw {
        self.explain_with(kind, explain::Explanation::new(code, detail, support))
    }

    /// Record a non-fatal finding at `context`.
    pub(super) fn note(
        &mut self,
        kind: SourceCheckNoteKind,
        context: SpanId,
        explanation: diagnostic::Explanation,
    ) {
        let span = self.span_of(context);
        let located = self.is_located(context);
        self.note_located(
            kind,
            located.then(|| (span, context.file() as usize)),
            explanation,
        );
    }

    /// Record a non-fatal finding at `span` of the file at `file`, or unlocated.
    pub(super) fn note_located(
        &mut self,
        kind: SourceCheckNoteKind,
        at: Option<(Span, usize)>,
        explanation: diagnostic::Explanation,
    ) {
        let located = at.is_some();
        let span = at.map_or(Span::new(0, 0), |(span, _)| span);
        // A body is checked once per world, and a finding about it is told once.
        if located
            && self
                .module
                .notes
                .iter()
                .any(|known| known.kind == kind && known.span == Some(span))
        {
            return;
        }
        self.module.notes.push(SourceCheckNote {
            kind,
            span: located.then_some(span),
            file: at.map(|(_, file)| file),
            explanation,
        });
    }

    pub(super) fn item_count(&self) -> usize {
        self.files.iter().map(|file| file.items.len()).sum()
    }
}

impl<'a> Checker<'a> {
    /// Called only while propagating a failed phase operation, never while visiting
    /// tokens or updating proof state. Caught inner errors cannot leave stale context.
    pub(super) fn failure(&self, flaw: Flaw, context: SpanId) -> SourceCheckFailure {
        let flaw = match flaw.into_reported() {
            Ok(failure) => return failure,
            Err(flaw) => flaw,
        };
        let error = flaw.kind;
        let mut failure = SourceCheckFailure::bare(error);
        let mut said = self.said(&flaw);
        if self.is_located(context) {
            let span = self.span_of(context);
            failure.span = Some(span);
            failure.file = Some(context.file() as usize);
            // The last expression visited, if it is inside the construct reported.
            let place = flaw.place().or(self.visiting);
            failure.culprit = place.map(|id| self.span_of(id)).filter(|inner| {
                !inner.is_empty() && span.start() <= inner.start() && inner.end() <= span.end()
            });
            if error == SourceCheckError::Budget {
                said = Some(self.budget_spent());
            } else {
                failure.facts = self.fact_snapshot();
            }
        }
        failure.explanation = said.map(|said| {
            failure.code = said.code;
            let marked = failure.culprit.and(flaw.place().or(self.visiting));
            let read = marked.and_then(|at| self.liveness.read_at(at));
            let facts = match &said.numbers {
                explain::Numbers::Known { names, told } if error.is_about_numbers() => {
                    let facts = SourceFact::about(&failure.facts, read, names).into_iter();
                    let new = |fact: &&SourceFact| told.is_none_or(|range| fact.adds_to(range));
                    facts.filter(new).collect()
                }
                _ => Vec::new(),
            };
            self.written_out(said, &facts, context)
        });
        failure
    }

    /// `said` as it is reported about something in the file of `context`: the places in other
    /// files are left out, since a report shows one file.
    fn written_out(
        &self,
        said: explain::Explanation,
        facts: &[&SourceFact],
        context: SpanId,
    ) -> diagnostic::Explanation {
        let places = said.related.into_iter();
        let mut there = places
            .filter(|(at, _)| at.file() == context.file() && self.is_located(*at))
            .map(|(at, label)| {
                let span = self.span_of(at);
                Evidence::There(RelatedSpan { span, label })
            })
            .peekable();
        let (mut message, mut label) = (said.message, said.label);
        if let Some(found) = said.found {
            if there.peek().is_some() {
                message = format!("{message}, but this is {found}");
            } else {
                label = Some(format!("this is {found}"));
            }
        }
        let here = label.map(Evidence::Here);
        let evidence = here.into_iter().chain(there).chain(Evidence::known(facts));
        diagnostic::Explanation::new(message, said.help, evidence.collect())
    }

    /// `what` never runs because of `cause`, about which `label` says why, with what is known of
    /// the names in it.
    pub(super) fn never_runs(
        &self,
        what: &str,
        cause: &'a Expression,
        label: &str,
    ) -> diagnostic::Explanation {
        let said = explain::Explanation::new(
            SourceCheckCode::UnreachableCode,
            format!("{what} never runs"),
            explain::Support::There(cause.span_id, label.to_owned()),
        );
        let facts = self.fact_snapshot();
        let about = SourceFact::about(&facts, Some(liveness::names_in(cause)), &[]);
        self.written_out(said, &about, cause.span_id)
    }

    /// The budget ran out here, which every declaration of the file spent from.
    fn budget_spent(&self) -> explain::Explanation {
        let budget = if self.flow_exhausted {
            "ownership-flow"
        } else {
            "work"
        };
        let message = format!(
            "the checker's {budget} budget for this file ran out while checking this; the budget is shared by the whole file, so what came before spent part of it"
        );
        let fix = "split this into smaller functions".to_owned();
        explain::Explanation::new(
            SourceCheckCode::CheckerBudgetSpent,
            message,
            explain::Support::Fix(fix),
        )
    }

    /// The failure of a stage that says no more than `flaw` does about where it is.
    pub(super) fn unplaced(&self, flaw: Flaw) -> SourceCheckFailure {
        match flaw.place() {
            Some(at) => self.failure(flaw, at),
            None => {
                let kind = flaw.kind;
                let reported = flaw.into_reported();
                reported.unwrap_or_else(|_| SourceCheckFailure::bare(kind))
            }
        }
    }

    /// What the checker has proved about the named integers in scope right now: the interval of
    /// each, a known value, a multiple, an offset from another name, and relations between
    /// names. Names are those a person wrote; temporaries are left out.
    pub(super) fn fact_snapshot(&self) -> Vec<SourceFact> {
        let name_of = |identity: u32| {
            self.proof
                .names
                .iter()
                .find(|(_, value)| value.identity == Some(identity))
                .map(|(name, _)| (*name).to_owned())
        };
        let mut facts = Vec::new();
        for (name, value) in &self.proof.names {
            let SourceType::Integer { .. } = value.ty else {
                continue;
            };
            let (mut lower, mut upper) = (value.lower, value.upper);
            if let Some(identity) = value.identity {
                if let Some((l, u)) = self.proof.scalars.get(identity) {
                    lower = lower.max(l);
                    upper = upper.min(u);
                }
                for (id, modulus) in &self.proof.multiples {
                    if *id == identity {
                        facts.push(SourceFact::Multiple {
                            name: (*name).to_owned(),
                            modulus: *modulus,
                        });
                    }
                }
            }
            if lower == upper {
                facts.push(SourceFact::Known {
                    name: (*name).to_owned(),
                    value: lower,
                });
            } else {
                facts.push(SourceFact::Interval {
                    name: (*name).to_owned(),
                    lower,
                    upper,
                });
            }
            if let Some((base, offset)) = value.affine
                && let Some(base) = name_of(base).filter(|b| b != name)
            {
                facts.push(SourceFact::Offset {
                    name: (*name).to_owned(),
                    base,
                    offset,
                });
            }
        }
        for (left, operator, right) in self.proof.facts.iter() {
            use BinaryOperator as B;
            if !matches!(
                operator,
                B::Less | B::LessOrEqual | B::Greater | B::GreaterOrEqual | B::Equal
            ) {
                continue;
            }
            let symbol = operator.symbol();
            if let (Some(left), Some(right)) = (name_of(*left), name_of(*right)) {
                facts.push(SourceFact::Relation {
                    left,
                    operator: symbol,
                    right,
                });
            }
        }
        facts
    }
}

#[cfg(test)]
mod tests;
