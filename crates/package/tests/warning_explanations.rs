//! A warning follows the rule of an error: it offers a fix, or shows why it is true.
use diagnostic::Diagnostic;
use package::note_diagnostic;
use typecheck::{Limits, check_module_diagnostic};

fn warnings(text: &str) -> Vec<Diagnostic> {
    let file = parser::parse_strict(text).expect("parses");
    let module = check_module_diagnostic("warned", &file, &[], Limits::default()).expect("checks");
    module.checked().notes.iter().map(note_diagnostic).collect()
}

fn warning(text: &str) -> Diagnostic {
    let [warning] = warnings(text).try_into().expect("one warning");
    warning
}

/// Its message, the place that rules the code out with what is said of it, and what is known.
fn ruled_out(text: &str) -> (String, String, Option<String>) {
    let warning = warning(text);
    let [cause] = warning.related() else {
        panic!("one cause: {warning:?}")
    };
    let cause = format!("{}: {}", cause.span.extract(text), cause.label);
    (warning.message, cause, warning.known)
}

#[test]
fn what_is_not_needed_says_what_to_do_with_it() {
    let unused = warning("f(n in 0 to 9) in 0 to 9:\n    n + 1\n    n\n");
    assert_eq!(unused.message, "`n + 1` is not used");
    assert_eq!(
        unused.help.as_deref(),
        Some("give it a name and use it, or remove it")
    );
    let redundant = warning("five() in 0 to 9: return 5\n");
    assert_eq!(redundant.help.as_deref(), Some("remove `return`"));
}

#[test]
fn code_that_never_runs_shows_what_rules_it_out() {
    let branch = |cause: &str, known: &str| {
        let message = "this branch never runs".to_owned();
        (message, cause.to_owned(), Some(known.to_owned()))
    };
    assert_eq!(
        ruled_out("f(n in 0 to 9, m in 0 to 5) in 0 to 1: when n > 9 then 1 else 0\n"),
        branch("n > 9: this is never true", "0 <= n <= 9")
    );
    assert_eq!(
        ruled_out("f(n in 0 to 9) in 0 to 1: when n < 10 then 1 else 0\n"),
        branch("n < 10: this is always true", "0 <= n <= 9")
    );
    assert_eq!(
        ruled_out(
            "f(m in 5 to 9, n in 0 to 3):\n    for i in m to n do\n        r: 1\n    return\n"
        ),
        (
            "this loop never runs".to_owned(),
            "m to n: this range is empty".to_owned(),
            Some("5 <= m <= 9; 0 <= n <= 3".to_owned())
        )
    );
}

#[test]
fn numbers_only_one_path_knows_are_not_given_as_the_reason() {
    let text = "f(x in 0 to 9) in 0 to 19:\n    kept: when x < 5 then 0 else 1\n    when kept = 2 then 5 else 15\n";
    let (_, cause, known) = ruled_out(text);
    assert_eq!(cause, "kept = 2: this is never true");
    assert_eq!(known, None);
}
