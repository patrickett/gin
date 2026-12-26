//! How a checker failure or note becomes a diagnostic: the one definition every tool uses.

use diagnostic::code::SourceCheckCode;
use diagnostic::{Diagnostic, RelatedSpan};
use typecheck::{
    SourceCheckError, SourceCheckFailure, SourceCheckNote, SourceCheckNoteKind, SourceFact,
};

/// A proved fact as the claim it makes: `0 <= n <= 9`, `k = 7`, `n < m`.
pub fn fact_claim(fact: &SourceFact) -> String {
    match fact {
        SourceFact::Interval { name, lower, upper } => format!("{lower} <= {name} <= {upper}"),
        SourceFact::Known { name, value } => format!("{name} = {value}"),
        SourceFact::Multiple { name, modulus } => format!("{name} % {modulus} = 0"),
        SourceFact::Offset { name, base, offset } => format!("{name} = {base} + {offset}"),
        SourceFact::Relation {
            left,
            operator,
            right,
        } => format!("{left} {operator} {right}"),
    }
}

fn with_facts(mut diagnostic: Diagnostic, facts: &[SourceFact]) -> Diagnostic {
    if facts.is_empty() {
        return diagnostic;
    }
    let claims: Vec<String> = facts.iter().map(fact_claim).collect();
    for claim in &claims {
        diagnostic = diagnostic.with_arg("fact", claim.as_str());
    }
    diagnostic.with_help(format!("known here: {}", claims.join("; ")))
}

/// The message of a failure: the checker's text naming the culprit if it has one, else the
/// general description of the kind of error.
pub fn failure_message(failure: &SourceCheckFailure) -> String {
    let (_, general) = failure_details(failure.error);
    failure.detail.clone().unwrap_or_else(|| general.to_owned())
}

/// The diagnostic for a failure. Its primary span is the exact expression being checked when
/// the checker knows it, else the enclosing construct; the construct is a related span when the
/// two differ, and the proved facts are arguments and help.
pub fn failure_diagnostic(failure: &SourceCheckFailure) -> Diagnostic {
    let (code, _) = failure_details(failure.error);
    let mut diagnostic = Diagnostic::new(code, failure_message(failure));
    match (failure.culprit, failure.span) {
        (Some(culprit), enclosing) => {
            diagnostic = diagnostic
                .at_span(culprit)
                .with_help_on_span("the expression being checked");
            if let Some(enclosing) = enclosing.filter(|enclosing| *enclosing != culprit) {
                diagnostic.related_mut().push(RelatedSpan {
                    span: enclosing,
                    label: "enclosing source construct".to_owned(),
                });
            }
        }
        (None, Some(enclosing)) => {
            diagnostic = diagnostic
                .at_span(enclosing)
                .with_help_on_span("enclosing source construct");
        }
        (None, None) => {}
    }
    with_facts(diagnostic, &failure.facts)
}

/// The diagnostic for a note (a warning), with the facts the checker held at that point.
pub fn note_diagnostic(note: &SourceCheckNote) -> Diagnostic {
    let mut diagnostic = Diagnostic::new(note_code(note.kind), note.detail.as_str());
    if let Some(span) = note.span {
        diagnostic = diagnostic.at_span(span);
    }
    with_facts(diagnostic, &note.facts)
}

/// The code a note is reported under; its category (a warning) comes from the code.
pub fn note_code(kind: SourceCheckNoteKind) -> SourceCheckCode {
    match kind {
        SourceCheckNoteKind::RedundantTerminal => SourceCheckCode::RedundantTerminal,
        SourceCheckNoteKind::UnreachableCode => SourceCheckCode::UnreachableCode,
        SourceCheckNoteKind::Hole => SourceCheckCode::Hole,
        SourceCheckNoteKind::UnusedValue => SourceCheckCode::UnusedValue,
        SourceCheckNoteKind::RedundantReturn => SourceCheckCode::RedundantReturn,
    }
}

pub fn failure_details(error: SourceCheckError) -> (SourceCheckCode, &'static str) {
    match error {
        SourceCheckError::Budget => (
            SourceCheckCode::Budget,
            "source checker work budget exceeded",
        ),
        SourceCheckError::Malformed => (SourceCheckCode::Malformed, "malformed source construct"),
        SourceCheckError::Unsupported => (
            SourceCheckCode::Unsupported,
            "construct is not supported by the source checker",
        ),
        SourceCheckError::Duplicate => (
            SourceCheckCode::Duplicate,
            "source checker reported a duplicate",
        ),
        SourceCheckError::UnknownName => (SourceCheckCode::UnknownName, "unknown name"),
        SourceCheckError::MissingBody => (SourceCheckCode::MissingBody, "missing body"),
        SourceCheckError::Type => (SourceCheckCode::Type, "source type check failed"),
        SourceCheckError::Unproved => (
            SourceCheckCode::Unproved,
            "source proof obligation not proved",
        ),
        SourceCheckError::Overflow => (
            SourceCheckCode::Overflow,
            "source checker reported overflow",
        ),
        SourceCheckError::UseAfterMove => (SourceCheckCode::UseAfterMove, "use after move"),
        SourceCheckError::Unconsumed => (SourceCheckCode::Unconsumed, "unconsumed value"),
        SourceCheckError::Privacy => (SourceCheckCode::Privacy, "source privacy check failed"),
        SourceCheckError::WrapTarget => (
            SourceCheckCode::WrapTarget,
            "`#wrap` applies only to a named integer domain",
        ),
        SourceCheckError::UnrestrictedTarget => (
            SourceCheckCode::UnrestrictedTarget,
            "`#unrestricted` applies only to a non-generic integer domain or record",
        ),
        SourceCheckError::UnrestrictedField => (
            SourceCheckCode::UnrestrictedField,
            "an `#unrestricted` record may only contain unrestricted fields",
        ),
        SourceCheckError::MethodReceiver => (
            SourceCheckCode::MethodReceiver,
            "a method must take `self` as its first parameter",
        ),
        SourceCheckError::MissingTerminal => (
            SourceCheckCode::MissingTerminal,
            "a linear domain needs a method that takes `self` and ends it",
        ),
        SourceCheckError::InfixOperator => (
            SourceCheckCode::InfixOperator,
            "`#infix` needs a supported operator ('+', '-' or '*') on a method taking `self` and one operand",
        ),
        SourceCheckError::MoveOutOfBorrow => (
            SourceCheckCode::MoveOutOfBorrow,
            "a `ref` or `mut` borrow cannot be moved, ended, or returned; only its owner can",
        ),
        SourceCheckError::EndEscape => (
            SourceCheckCode::EndEscape,
            "an `end` value must be ended in this function and cannot escape through a result",
        ),
        SourceCheckError::Immutable => (
            SourceCheckCode::Immutable,
            "only a `mut` parameter or a `:` local can be reassigned with `::`",
        ),
        SourceCheckError::OverwriteLinear => (
            SourceCheckCode::OverwriteLinear,
            "assigning here would drop a linear value; it has to be ended or moved first",
        ),
        SourceCheckError::BorrowEscape => (
            SourceCheckCode::BorrowEscape,
            "a borrow cannot outlive the value it borrows: it would be returned or stored beyond its source's scope",
        ),
        SourceCheckError::MissingAcceptance => (
            SourceCheckCode::MissingAcceptance,
            "this operation stops being checked; do it in a function marked `#unchecked`",
        ),
        SourceCheckError::WorldLimit => (
            SourceCheckCode::WorldLimit,
            "a function makes too many outcome combinations of its calls; split it or make the unused call's result explicit",
        ),
        SourceCheckError::BorrowConflict => (
            SourceCheckCode::BorrowConflict,
            "a value is borrowed and used in a way that conflicts within one call",
        ),
        SourceCheckError::UnrestrictedArgument => (
            SourceCheckCode::UnrestrictedArgument,
            "a linear type cannot be passed to an `#unrestricted` type, which may only hold unrestricted things",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_source_failures_have_independent_diagnostic_codes() {
        let errors = [
            SourceCheckError::Budget,
            SourceCheckError::Malformed,
            SourceCheckError::Unsupported,
            SourceCheckError::Duplicate,
            SourceCheckError::UnknownName,
            SourceCheckError::MissingBody,
            SourceCheckError::Type,
            SourceCheckError::Unproved,
            SourceCheckError::Overflow,
            SourceCheckError::UseAfterMove,
            SourceCheckError::Unconsumed,
            SourceCheckError::Privacy,
            SourceCheckError::WrapTarget,
            SourceCheckError::UnrestrictedTarget,
            SourceCheckError::UnrestrictedField,
            SourceCheckError::MethodReceiver,
            SourceCheckError::MissingTerminal,
            SourceCheckError::UnrestrictedArgument,
            SourceCheckError::InfixOperator,
            SourceCheckError::MoveOutOfBorrow,
            SourceCheckError::EndEscape,
            SourceCheckError::BorrowConflict,
            SourceCheckError::Immutable,
            SourceCheckError::OverwriteLinear,
            SourceCheckError::BorrowEscape,
            SourceCheckError::MissingAcceptance,
            SourceCheckError::WorldLimit,
        ];
        let mut codes: std::collections::HashSet<_> = errors
            .into_iter()
            .map(|error| {
                let (code, message) = failure_details(error);
                assert!(!message.is_empty());
                let code = code.to_string();
                assert!(code.starts_with("source-check-"));
                code
            })
            .collect();
        // Notes are non-fatal, so their codes come from the notes, not from errors.
        for kind in [
            SourceCheckNoteKind::RedundantTerminal,
            SourceCheckNoteKind::UnreachableCode,
            SourceCheckNoteKind::Hole,
            SourceCheckNoteKind::UnusedValue,
            SourceCheckNoteKind::RedundantReturn,
        ] {
            let code = note_code(kind);
            assert_ne!(
                diagnostic::code::Code::category(&code),
                diagnostic::Category::Flaw
            );
            assert!(
                codes.insert(code.to_string()),
                "a note shares an error's code"
            );
        }
        assert_eq!(codes.len(), SourceCheckCode::all().count());
    }
}
