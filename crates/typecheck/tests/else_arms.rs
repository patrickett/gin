//! `else value` as the last arm of a `when` over a union: it takes every case no arm before it
//! named, binds nothing, and so ends the value as an arm that unpacks nothing does.
use typecheck::{CheckedSourceFile, Limits, SourceCheckError, check_file};

fn check(text: &str) -> Result<CheckedSourceFile, SourceCheckError> {
    let file = parser::parse_strict(text).expect("strict fixture");
    check_file(&file, Limits::default())
}

const UNION: &str = "#unrestricted\nS is .A or .B(n in 0 to 9) or .C\n";

fn with(tail: &str) -> String {
    format!("{UNION}{tail}")
}

#[test]
fn else_takes_the_cases_left_over() {
    let source = with("f(s S) in 0 to 1: when s is\n    .A then 1\n    else 0\n");
    assert!(check(&source).is_ok(), "{:?}", check(&source).map(|_| ()));
    let payload = with("f(s S) in 0 to 9: when s is\n    .B(n) then n\n    else 0\n");
    assert!(check(&payload).is_ok(), "{:?}", check(&payload).map(|_| ()));
}

#[test]
fn the_else_arm_is_checked_against_the_result() {
    let source = with("f(s S) in 0 to 1: when s is\n    .A then 1\n    else 5\n");
    assert_eq!(check(&source).map(|_| ()), Err(SourceCheckError::Type));
}

#[test]
fn an_else_with_nothing_left_to_take_is_refused() {
    let source = with(
        "f(s S) in 0 to 1: when s is\n    .A then 1\n    .B(n) then 0\n    .C then 0\n    else 0\n",
    );
    assert_eq!(check(&source).map(|_| ()), Err(SourceCheckError::Duplicate));
}

#[test]
fn else_does_not_drop_a_linear_payload() {
    let source = "Token has\n    n in 0 to 9\n    end(self):\n        Token(n) := self\nL is .Held(Token) or .None\nf(l L) in 0 to 1: when l is\n    .None then 1\n    else 0\n";
    assert_eq!(check(source).map(|_| ()), Err(SourceCheckError::Unconsumed));
}

#[test]
fn the_else_arm_has_a_recorded_body() {
    let source = with("f(s S) in 0 to 9: when s is\n    .B(n) then n\n    else 7\n");
    let checked = check(&source).unwrap();
    assert!(checked.bodies[0].is_some());
}
