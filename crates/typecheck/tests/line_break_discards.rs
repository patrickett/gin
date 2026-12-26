//! A line break ends a statement, so a value split across two lines leaves the second line as a
//! statement of its own. Which of those the checker reports decides whether the split is silent.
//! See `parser/tests/line_breaks.rs` and `docs/dev/line-breaks.md`.
use typecheck::{Limits, SourceCheckError, SourceCheckNoteKind, check_file};

fn check(text: &str) -> Result<(), SourceCheckError> {
    unused(text).map(|_| ())
}

/// The source text of each statement reported as an unused value.
fn unused(text: &str) -> Result<Vec<String>, SourceCheckError> {
    let source = parser::parse_strict(text).expect("strict source syntax");
    let checked = check_file(&source, Limits::default())?;
    Ok(checked
        .notes
        .iter()
        .filter(|note| note.kind == SourceCheckNoteKind::UnusedValue)
        .map(|note| text[note.span.unwrap().to_range()].to_owned())
        .collect())
}

const N: &str = "in 0 to 100";

/// D2: `y: x` then `- 3` on the next line. The checker warns that `-3` is dropped, so `y`
/// does not lose the `- 3` silently.
#[test]
fn a_negated_literal_on_its_own_line_is_an_unused_value() {
    assert_eq!(
        unused(&format!("f(x {N}) {N}:\n    y: x\n    - 3\n    return y\n")).unwrap(),
        ["- 3"]
    );
}

/// D2: `g()` then `(g())`, the Go/JS/Lua case. A bare call is written for what it does; the
/// grouped one reads as if it belonged to the line above, so it is reported.
#[test]
fn a_grouped_call_on_its_own_line_is_an_unused_value() {
    assert_eq!(
        unused(&format!(
            "g() {N}: return 1\nf(x {N}) {N}:\n    g()\n    (g())\n    return x\n"
        ))
        .unwrap(),
        ["(g())"]
    );
}

#[test]
fn the_last_line_of_a_function_is_its_result_not_an_unused_value() {
    assert_eq!(
        unused(&format!("f(x {N}) {N}:\n    y: x\n    y\n")).unwrap(),
        Vec::<String>::new()
    );
}

#[test]
fn a_call_written_as_a_statement_is_not_an_unused_value() {
    assert_eq!(
        unused(&format!(
            "g() {N}: return 1\nf(x {N}) {N}:\n    g()\n    return x\n"
        ))
        .unwrap(),
        Vec::<String>::new()
    );
}

#[test]
fn a_call_with_no_result_is_not_an_unused_value() {
    assert_eq!(
        unused(&format!(
            "h():\n    return\nf(x {N}) {N}:\n    h()\n    return x\n"
        ))
        .unwrap(),
        Vec::<String>::new()
    );
}

#[test]
fn a_dropped_value_inside_a_loop_or_branch_is_reported_once() {
    assert_eq!(
        unused(&format!(
            "f(x {N}) {N}:\n    for i in 0 to 3 do\n        - 3\n    when x > 5\n        x + 1\n    return x\n"
        ))
        .unwrap(),
        ["- 3", "x + 1"]
    );
}

#[test]
fn a_list_on_its_own_line_is_an_unused_value() {
    assert_eq!(
        unused(&format!(
            "f(x {N}) {N}:\n    y: x\n    [1, 2]\n    return y\n"
        ))
        .unwrap(),
        ["[1, 2]"]
    );
}

#[test]
fn a_function_split_from_its_arguments_is_a_type_flaw() {
    assert!(
        check(&format!(
            "g(a {N}) {N}: return a\nf(x {N}) {N}:\n    y: g\n    (1)\n    return x\n"
        ))
        .is_err()
    );
}
