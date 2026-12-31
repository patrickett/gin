#![allow(dead_code)]
use diagnostic::code::SourceCheckCode;
use diagnostic::{Diagnostic, Explanation};
use typecheck::SourceCheckFailure;

/// What a failure says, as it is reported. Blank when it says no more than its kind.
pub fn said(failure: &SourceCheckFailure) -> Diagnostic {
    let blank = || Explanation::new(String::new(), None, Vec::new());
    let explanation = failure.explanation.clone().unwrap_or_else(blank);
    Diagnostic::explained(SourceCheckCode::TypeMismatch, explanation)
}

/// Its message, what it says of the marked code, and its fix, in one line.
pub fn words(failure: &SourceCheckFailure) -> String {
    let said = said(failure);
    let message = Some(said.message).filter(|message| !message.is_empty());
    let parts = [message, said.help_on_span, said.help].into_iter();
    parts.flatten().collect::<Vec<_>>().join(": ")
}
