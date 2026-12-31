//! A copy of what a borrow refers to needs no `deref`: the type of what receives it decides.
//! `deref` claims memory hands over what it holds, which only an `#unchecked` function may.
#[path = "support/said.rs"]
mod said;
use said::words;
use typecheck::{
    CheckedSourceModule, Limits, SourceCheckError, SourceCheckFailure, check_module,
    check_module_diagnostic,
};

fn check(text: &str) -> Result<CheckedSourceModule, SourceCheckError> {
    let source = parser::parse_strict(text).expect("valid syntax");
    check_module("case.deref", &source, &[], Limits::default())
}

fn diagnose(text: &str) -> SourceCheckFailure {
    let source = parser::parse_strict(text).expect("valid syntax");
    check_module_diagnostic("case.deref", &source, &[], Limits::default()).expect_err(text)
}

const STATS: &str = "\
#unrestricted
Stats has
    count in 0 to 9
";

#[test]
fn a_copyable_record_is_copied_out_of_a_ref() {
    let source = format!("{STATS}\ncopy(value ref Stats) Stats: value\n");
    assert!(check(&source).is_ok(), "{:?}", check(&source).err());
}

/// A copy of a linear value would duplicate its obligation, so it cannot be moved out.
#[test]
fn a_linear_referent_is_not_moved_out() {
    let source = "\
Token has
    number in 0 to 9

take(value ref Token) Token: value
";
    assert_eq!(
        check(source).unwrap_err(),
        SourceCheckError::MoveOutOfBorrow
    );
}

#[test]
fn a_borrowed_number_is_read_as_the_number() {
    let source = "read(value ref in 0 to 9) in 0 to 9: value\n";
    assert!(check(source).is_ok(), "{:?}", check(source).err());
}

/// The copy is its own value: the original is untouched and both can be used.
#[test]
fn the_copy_and_the_original_are_both_usable() {
    let source = format!(
        "{STATS}\ntwice(value ref Stats) Stats:\n    first Stats: value\n    second: value\n    first\n"
    );
    assert!(check(&source).is_ok(), "{:?}", check(&source).err());
}

/// Borrowing a field of a record and reading it.
#[test]
fn a_binding_declared_ref_borrows_a_place() {
    let source = "\
#unrestricted
Count is in 0 to 9
#unrestricted
Tally has
    count Count

count_of(value ref Tally) Count:
    seen ref Count := value.count
    seen
";
    assert!(check(source).is_ok(), "{:?}", check(source).err());
}

#[test]
fn deref_outside_an_unchecked_function_is_refused() {
    for source in [
        format!("{STATS}\ncopy(value ref Stats) Stats: deref value\n"),
        "read(value ref in 0 to 9) in 0 to 9: deref value\n".to_owned(),
        "read() in 0 to 9: deref 5\n".to_owned(),
    ] {
        let failure = diagnose(&source);
        assert_eq!(failure.error, SourceCheckError::MissingAcceptance);
        let detail = words(&failure);
        assert!(
            detail.contains("a copy needs no `deref`")
                && detail.contains("function marked `#unchecked`"),
            "{detail}"
        );
    }
}

#[test]
fn deref_inside_an_unchecked_function_still_copies() {
    let source = format!("{STATS}\n#unchecked\ncopy(value ref Stats) Stats: deref value\n");
    assert!(check(&source).is_ok(), "{:?}", check(&source).err());
}
