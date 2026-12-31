//! How a checker failure or note becomes a diagnostic: the one definition every tool uses.

use diagnostic::code::Code;
use diagnostic::{Diagnostic, Evidence, Explanation, Support};
use typecheck::{SourceCheckFailure, SourceCheckNote, SourceFact};

fn with_facts(diagnostic: Diagnostic, facts: &[SourceFact]) -> Diagnostic {
    facts.iter().fold(diagnostic, |diagnostic, fact| {
        diagnostic.with_arg("fact", fact.to_string())
    })
}

/// The message of a failure: the checker's text naming the culprit if it has one, else the
/// general description of the kind of error.
pub fn failure_message(failure: &SourceCheckFailure) -> String {
    let general = failure.code.entry().summary;
    let said = failure.explanation.as_ref().map(|said| &said.message);
    said.cloned().unwrap_or_else(|| general.to_owned())
}

/// The diagnostic for a failure. Its primary span is the exact expression being checked when
/// the checker knows it, else the enclosing construct. The proved facts are always arguments.
pub fn failure_diagnostic(failure: &SourceCheckFailure) -> Diagnostic {
    let general = failure.code.entry().summary;
    let explanation = failure.explanation.clone().unwrap_or_else(|| {
        let known = failure.error.is_about_numbers();
        let known = known.then(|| Evidence::known(&failure.facts)).flatten();
        Explanation::new(general.to_owned(), None, known.into_iter().collect())
    });
    let mut diagnostic = Diagnostic::explained(failure.code, explanation);
    if let Some(span) = failure.culprit.or(failure.span) {
        diagnostic = diagnostic.at_span(span);
    }
    with_facts(diagnostic, &failure.facts)
}

/// The diagnostic for a note (a warning), with the facts the checker held at that point.
pub fn note_diagnostic(note: &SourceCheckNote) -> Diagnostic {
    let known = Evidence::known(&note.facts);
    let support = known.map_or(Support::Missing, Support::Evidence);
    let mut diagnostic = Diagnostic::new(note.kind.code(), note.detail.as_str(), support);
    if let Some(span) = note.span {
        diagnostic = diagnostic.at_span(span);
    }
    with_facts(diagnostic, &note.facts)
}
