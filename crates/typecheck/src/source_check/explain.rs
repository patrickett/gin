//! What a failure tells its author: the claim that failed, what is known, and what to change.
use super::body::CheckedArithmetic;
use super::contracts::{Constraint, Term};
use super::*;

mod arms;
mod claims;
mod fields;
mod moves;
mod names;
mod syntax;
mod types;

const SUGGESTIONS_MAX: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Explanation {
    pub code: SourceCheckCode,
    pub message: String,
    pub label: Option<String>,
    pub related: Vec<(SpanId, String)>,
    pub help: Option<String>,
    pub numbers: Numbers,
    /// The type a value did not fit, when that is what failed.
    pub expected: Option<SourceType>,
    pub found: Option<String>,
    /// The field of a record that value was given to.
    pub field: Option<usize>,
}

/// What an error tells of the numbers known where it arose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Numbers {
    /// None: no number explains it.
    Unrelated,
    /// Those the code it is about reads, and those it `names` besides. The range its text has
    /// already `told` is left out.
    Known {
        names: Vec<String>,
        told: Option<(I256, I256)>,
    },
}

impl Numbers {
    const ALL: Self = Self::Known {
        names: Vec::new(),
        told: None,
    };

    fn told(range: (I256, I256)) -> Self {
        Self::Known {
            names: Vec::new(),
            told: Some(range),
        }
    }
}

/// Why a check stopped, with all that is said about it. It travels as the error of a `Result`,
/// so what recovers from a failure drops its words with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Flaw {
    pub kind: SourceCheckError,
    told: Option<Box<Told>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Told {
    at: Option<SpanId>,
    said: Said,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Said {
    Explained(Explanation),
    /// A name no declaration answers to. The names like it are only looked for when the failure
    /// is reported, since many lookups are recovered from.
    Unknown(String),
    /// What another function was already reported to fail for.
    Reported(SourceCheckFailure),
}

impl Flaw {
    /// A failure with nothing to say to an author: one they cannot cause, or that is recovered
    /// from. Anything else goes through `Checker::explain`, which asks for a fix or evidence.
    pub(super) fn unexplained(kind: SourceCheckError) -> Self {
        Self { kind, told: None }
    }

    fn told(kind: SourceCheckError, at: Option<SpanId>, said: Said) -> Self {
        let told = Some(Box::new(Told { at, said }));
        Self { kind, told }
    }

    /// The failure of a function that had to be checked first.
    pub(super) fn reported(failure: SourceCheckFailure) -> Self {
        Self::told(failure.error, None, Said::Reported(failure))
    }

    pub(super) fn into_reported(self) -> std::result::Result<SourceCheckFailure, Self> {
        match self.told.map(|told| *told) {
            Some(Told {
                said: Said::Reported(failure),
                ..
            }) => Ok(failure),
            told => Err(Self {
                kind: self.kind,
                told: told.map(Box::new),
            }),
        }
    }

    /// The same failure, about the expression at `at`.
    pub(super) fn at(mut self, at: SpanId) -> Self {
        if let Some(told) = &mut self.told {
            told.at = Some(at);
        }
        self
    }

    pub(super) fn place(&self) -> Option<SpanId> {
        self.told.as_ref().and_then(|told| told.at)
    }

    /// The explanation, when it says that a value did not fit a type.
    fn misfit(&mut self) -> Option<&mut Explanation> {
        match &mut self.told.as_mut()?.said {
            Said::Explained(explanation) if explanation.expected.is_some() => Some(explanation),
            _ => None,
        }
    }

    /// Say that the value that did not fit was given to the field at `index`.
    pub(super) fn of_field(mut self, index: usize) -> Self {
        if let Some(explanation) = self.misfit() {
            explanation.field = Some(index);
        }
        self
    }
}

impl PartialEq<SourceCheckError> for Flaw {
    fn eq(&self, kind: &SourceCheckError) -> bool {
        self.kind == *kind
    }
}

/// What an explanation offers besides its claim: a fix or evidence (`diagnostic::Support`). There
/// is no way to offer neither.
#[derive(Debug, Clone)]
pub(super) enum Support {
    /// What to change. It must compile when followed.
    Fix(String),
    /// What is true of the marked code.
    Here(String),
    /// Another place that makes the claim true.
    There(SpanId, String),
    /// A value that does not fit `expected`: who takes it points at where that is declared
    /// (`Flaw::misfit`). What was `found` ends the message then, and stands at the value itself
    /// when nobody does.
    Misfit { expected: SourceType, found: String },
}

impl Support {
    pub(super) fn test_index() -> Self {
        Self::Fix("test it first, as in `when index < length`".to_owned())
    }

    fn meet_it() -> Self {
        Self::Fix(MEET_IT.to_owned())
    }
}

const MEET_IT: &str = "test it first, or require it of a parameter with `where`";
const DECLARE: &str = "declare it, or import it from the module that has it";

impl Explanation {
    pub(super) fn new(code: SourceCheckCode, message: String, support: Support) -> Self {
        let mut explanation = Self {
            code,
            message,
            label: None,
            related: Vec::new(),
            help: None,
            numbers: Numbers::ALL,
            expected: None,
            found: None,
            field: None,
        };
        match support {
            Support::Fix(fix) => explanation.help = Some(fix),
            Support::Here(label) => explanation.label = Some(label),
            Support::There(at, label) => explanation.related.push((at, label)),
            Support::Misfit { expected, found } => {
                explanation.expected = Some(expected);
                explanation.found = Some(found);
            }
        }
        explanation
    }
}

impl<'a> Checker<'a> {
    pub(super) fn explain_with(&self, kind: SourceCheckError, explanation: Explanation) -> Flaw {
        Flaw::told(kind, self.visiting, Said::Explained(explanation))
    }

    /// What `flaw` says, written out.
    pub(super) fn said(&self, flaw: &Flaw) -> Option<Explanation> {
        match &flaw.told.as_ref()?.said {
            Said::Explained(explanation) => Some(explanation.clone()),
            Said::Reported(_) => None,
            Said::Unknown(name) => {
                let near = self.similar_names(name, true);
                let fix = near.unwrap_or_else(|| DECLARE.to_owned());
                let message = format!("there is no `{name}` in scope");
                Some(Explanation::new(
                    SourceCheckCode::UnknownName,
                    message,
                    Support::Fix(fix),
                ))
            }
        }
    }

    /// A type error that no number in scope explains.
    pub(super) fn explain_type(
        &mut self,
        code: SourceCheckCode,
        message: String,
        support: Support,
    ) -> Flaw {
        let explanation = Explanation {
            numbers: Numbers::Unrelated,
            ..Explanation::new(code, message, support)
        };
        self.explain_with(SourceCheckError::Type, explanation)
    }

    /// A mistake in how something is written, which no number in scope explains.
    pub(super) fn miswritten(
        &self,
        kind: SourceCheckError,
        code: SourceCheckCode,
        message: impl Into<String>,
        fix: impl Into<String>,
    ) -> Flaw {
        let explanation = Explanation {
            numbers: Numbers::Unrelated,
            ..Explanation::new(code, message.into(), Support::Fix(fix.into()))
        };
        self.explain_with(kind, explanation)
    }
}

fn names_in(expression: &Expression) -> Vec<String> {
    let names = liveness::names_in(expression);
    names.into_iter().map(str::to_owned).collect()
}

pub(super) fn counted(number: usize, noun: &str) -> String {
    let plural = if number == 1 { "" } else { "s" };
    format!("{number} {noun}{plural}")
}
