//! `ref` / `mut` written inside `[ ]` or `.[ ]`, where the parser cannot tell a type from a
//! value: before a type it is a borrow type, itself a value; before a value it is refused, since
//! the type a value is given to decides the loan.
#[path = "support/said.rs"]
mod said;
use said::words;
use typecheck::{Limits, SourceCheckError, SourceCheckFailure, check_file_diagnostic};

fn run(text: &str) -> Result<(), SourceCheckFailure> {
    let file = parser::parse_strict(text).expect("strict fixture");
    check_file_diagnostic(&file, Limits::default()).map(|_| ())
}

fn refused(text: &str, error: SourceCheckError) -> String {
    let failure = run(text).expect_err(text);
    assert_eq!(failure.error, error, "{text}");
    words(&failure)
}

const BASE: &str = "\
#unrestricted
Count is in 0 to 9
three(element Type) in 0 to 9: 3
take(xs [Count; 1]): return
";

#[test]
fn a_borrow_written_before_a_value_in_brackets_is_refused_as_one_written_anywhere() {
    for (body, word) in [
        ("f(y Count):\n  xs: [mut y]\n  return\n", "mut"),
        ("f(y Count):\n  take([ref y])\n  return\n", "ref"),
        (
            "f(xs ref [Count; 4], i in 0 to 3) Count: xs.[mut i]\n",
            "mut",
        ),
        ("f(y Count):\n  xs: [ref 3]\n  return\n", "ref"),
    ] {
        let text = format!("{BASE}{body}");
        let message = refused(&text, SourceCheckError::Type);
        assert!(
            message.contains("a value is not written as a borrow")
                && message.contains(&format!("write `{word}` in that parameter")),
            "{text}: {message}"
        );
    }
}

// Before a type, named or a type parameter, it is a borrow type, a value as any type is; an
// array of loans is not held yet.
#[test]
fn a_borrow_written_before_a_type_in_brackets_is_an_array_of_loans() {
    assert_eq!(
        run(&format!("{BASE}f() in 0 to 9: three([Count; 1])\n")),
        Ok(())
    );
    for body in [
        "f() in 0 to 9: three([mut Count; 1])\n",
        "f(t Type) in 0 to 9: three([ref t; 1])\n",
        "f(y Count):\n  xs [mut Count; 1]: [y]\n  return\n",
    ] {
        let text = format!("{BASE}{body}");
        let message = refused(&text, SourceCheckError::Unsupported);
        assert!(
            message.contains("an array of loans is not supported yet"),
            "{text}: {message}"
        );
    }
}
