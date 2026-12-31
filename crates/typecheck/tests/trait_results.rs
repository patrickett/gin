//! A provided trait gives its methods' results: `Add(IntegerResult)` makes `IntegerResult` the
//! result of `add`. A method that leaves its result off takes it; one that writes a type writes
//! exactly it, and one that writes a range stays within the trait's.
#[path = "support/said.rs"]
mod said;
use said::said;
use typecheck::{Limits, SourceCheckError, check_file, check_file_diagnostic};

fn check(text: &str) -> Result<(), SourceCheckError> {
    let source = parser::parse_strict(text).expect("strict source syntax");
    check_file(&source, Limits::default()).map(|_| ())
}

const LIBRARY: &str = "\
Bool is .True or .False

Add(result) has
    #infix('+')
    add(self, rhs Self) result

Eq has
    equals(self, rhs Self) Bool

Failure is Overflow
Sum is .Number(Number) or .Flaw(Failure)

#unrestricted
Number is in 0 to 100

";

fn with(tail: &str) -> String {
    format!("{LIBRARY}{tail}\n")
}

#[test]
fn an_omitted_result_is_the_traits() {
    check(&with(
        "Number has Add(Sum)\n    add(self in domain of Self, rhs in domain of Self):\n        total: self + rhs\n        return when total is in domain of Number then .Number(total as Self) else .Flaw(Failure.Overflow)\n",
    ))
    .unwrap();
}

#[test]
fn a_result_the_trait_writes_outright_is_supplied_too() {
    check(&with(
        "Number has Eq\n    equals(self in domain of Self, rhs in domain of Self): return when self = rhs then .True else .False\n",
    ))
    .unwrap();
}

#[test]
fn the_written_result_must_be_the_traits() {
    // Written exactly, it is accepted.
    check(&with(
        "Number has Add(Sum)\n    add(self in domain of Self, rhs in domain of Self) Sum:\n        total: self + rhs\n        return when total is in domain of Number then .Number(total as Self) else .Flaw(Failure.Overflow)\n",
    ))
    .unwrap();
    // Written as something else, it is not what a caller of the trait sees.
    assert_eq!(
        check(&with(
            "Number has Add(Sum)\n    add(self in domain of Self, rhs in domain of Self) Number:\n        return (self + rhs) as Self\n"
        )),
        Err(SourceCheckError::Type)
    );
}

#[test]
fn the_body_is_checked_against_the_supplied_result() {
    // `Bool` is the result, a number is not.
    assert_eq!(
        check(&with(
            "Number has Eq\n    equals(self in domain of Self, rhs in domain of Self): return self\n"
        )),
        Err(SourceCheckError::Type)
    );
}

const GAUGE: &str = "\
Gauge has
    reading(self) in 0 to 5

#unrestricted
A is in 0 to 9
A has Gauge
";

fn gauge(method: &str) -> Result<(), SourceCheckError> {
    check(&format!("{GAUGE}    {method}\n"))
}

#[test]
fn a_range_wider_than_the_traits_is_refused() {
    let text = format!("{GAUGE}    reading(self) in 0 to 100: 100\n");
    let source = parser::parse_strict(&text).expect("strict source syntax");
    let failure = check_file_diagnostic(&source, Limits::default()).unwrap_err();
    assert_eq!(failure.error, SourceCheckError::Type);
    assert_eq!(
        said(&failure).message,
        "the result must be within `0 to 5`, which the provided trait names"
    );
}

#[test]
fn a_range_within_the_traits_is_accepted() {
    gauge("reading(self) in 0 to 5: 5").unwrap();
    gauge("reading(self) in 1 to 3: 2").unwrap();
}

#[test]
fn an_omitted_result_takes_the_traits_range() {
    gauge("reading(self): 5").unwrap();
    assert_eq!(gauge("reading(self): 6"), Err(SourceCheckError::Type));
}

#[test]
fn a_named_type_is_not_a_range() {
    assert_eq!(
        gauge("reading(self) A: 1 as A"),
        Err(SourceCheckError::Type)
    );
}

#[test]
fn claims_on_the_traits_range_do_not_loosen_it() {
    let refined = |result: &str| {
        check(&format!(
            "Gauge has\n    reading(self) in 0 to 5 and < 3\n\n#unrestricted\nA is in 0 to 9\nA has Gauge\n    reading(self) {result}: 1\n"
        ))
    };
    refined("in 0 to 5").unwrap();
    assert_eq!(refined("in 0 to 100"), Err(SourceCheckError::Type));
}

#[test]
fn a_refined_types_base_is_the_traits_result() {
    let refined = |result: &str| {
        check(&format!(
            "#unrestricted\nS is in 0 to 5\n#unrestricted\nW is in 0 to 100\n\nGauge has\n    reading(self) S and < 3\n\n#unrestricted\nA is in 0 to 9\nA has Gauge\n    reading(self) {result}: 1 as {result}\n"
        ))
    };
    refined("S").unwrap();
    assert_eq!(refined("W"), Err(SourceCheckError::Type));
}

fn composed(low: &str, method: &str) -> Result<(), SourceCheckError> {
    check(&format!(
        "Low has\n    reading(self) {low}\n\nGauge has\n    reading(self) in 0 to 5\n\nBoth has Low and Gauge\n\n#unrestricted\nA is in 0 to 9\nA has Both\n    {method}\n"
    ))
}

#[test]
fn a_method_two_traits_declare_satisfies_both() {
    composed("in 0 to 100", "reading(self) in 0 to 5: 5").unwrap();
    for method in [
        "reading(self) in 0 to 100: 100",
        "reading(self) in 0 to 6: 6",
    ] {
        assert_eq!(composed("in 0 to 100", method), Err(SourceCheckError::Type));
    }
}

#[test]
fn an_omitted_result_takes_what_both_traits_allow() {
    composed("in 3 to 100", "reading(self): 4").unwrap();
    for value in [2, 6] {
        let method = format!("reading(self): {value}");
        assert_eq!(
            composed("in 3 to 100", &method),
            Err(SourceCheckError::Type)
        );
    }
}

#[test]
fn traits_with_no_result_in_common_cannot_both_be_provided() {
    for method in ["reading(self): 4", "reading(self) in 0 to 5: 4"] {
        assert_eq!(composed("in 6 to 9", method), Err(SourceCheckError::Type));
    }
}
