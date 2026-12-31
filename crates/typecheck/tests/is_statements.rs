//! `value is Pattern` as a statement takes the value apart on any line of a block; a pattern that
//! may not hold, or that leaves fields behind, is refused with what to write instead.
#[path = "support/said.rs"]
mod said;
use said::words;
use typecheck::{Limits, SourceCheckError, check_file_diagnostic};

const BASE: &str = "\
#unrestricted
Byte is in 0 to 255
#unrestricted
S is .Empty or .Full(Byte)
Token has
    n Byte
Done has
";

fn check(body: &str) -> Result<(), (SourceCheckError, String)> {
    let text = format!("{BASE}{body}");
    let file = parser::parse_strict(&text).unwrap_or_else(|error| panic!("{body}: {error:?}"));
    check_file_diagnostic(&file, Limits::default())
        .map(|_| ())
        .map_err(|failure| (failure.error, words(&failure)))
}

#[test]
fn the_last_line_takes_the_value_apart_too() {
    check("end(t Token):\n    t is Token(...)\n").unwrap();
    check("end(t Token):\n    t is Token(n)\n    return\n").unwrap();
    check("end(d Done):\n    d is Done\n").unwrap();
}

#[test]
fn a_case_that_may_not_hold_is_taken_apart_in_a_when_arm() {
    let (error, detail) = check("f(s S) Byte:\n    s is .Full(v)\n    v\n").unwrap_err();
    assert_eq!(error, SourceCheckError::Type);
    assert!(detail.contains("may not be `Full`"), "{detail}");
    assert!(detail.contains("`when … is` arm"), "{detail}");
    check("f(s S) Byte: when s is .Full(v) then v else 0\n").unwrap();
}

#[test]
fn a_case_with_fields_names_them_or_drops_them() {
    let (error, detail) = check("end(t Token):\n    t is Token\n").unwrap_err();
    assert_eq!(error, SourceCheckError::Unconsumed);
    assert!(detail.contains("`Token(n)`"), "{detail}");
    assert!(detail.contains("`Token(...)`"), "{detail}");
}

#[test]
fn the_parts_keep_the_mutability_of_the_binding_they_came_from() {
    check("f() Byte:\n    t: Token(n: 1)\n    t is Token(n)\n    n :: 3\n    n\n").unwrap();
    let (error, _) =
        check("f() Byte:\n    t := Token(n: 1)\n    t is Token(n)\n    n :: 3\n    n\n")
            .unwrap_err();
    assert_eq!(error, SourceCheckError::Immutable);
    let (error, _) = check("f(t Token) Byte:\n    t is Token(n)\n    n :: 3\n    n\n").unwrap_err();
    assert_eq!(error, SourceCheckError::Immutable);
    let (error, _) =
        check("f() Byte:\n    make() is Token(n)\n    n :: 3\n    n\nmake() Token: Token(n: 1)\n")
            .unwrap_err();
    assert_eq!(error, SourceCheckError::Immutable);
}

#[test]
fn a_bare_part_beside_a_labelled_one_names_its_field() {
    let pair = "Pair has\n    left Byte\n    right S\n";
    let check_pair = |body: &str| check(&format!("{pair}{body}"));
    let (error, detail) =
        check_pair("get(p Pair) Byte:\n    p is Pair(a, ...)\n    a\n").unwrap_err();
    assert_eq!(error, SourceCheckError::Type);
    assert!(
        detail.contains("`a` is no field of `Pair`, which has left, right"),
        "{detail}"
    );
    assert!(detail.contains("`a: field`"), "{detail}");
    let (_, detail) =
        check_pair("get(p Pair) Byte:\n    p is Pair(a: middle, ...)\n    a\n").unwrap_err();
    assert!(
        detail.contains("`middle` is no field of `Pair`"),
        "{detail}"
    );
    let (_, detail) = check_pair("get(p Pair) Byte:\n    p is Pair(a)\n    a\n").unwrap_err();
    assert!(detail.contains("`Pair` has left, right"), "{detail}");
    // The field written first, where the new name goes, says to swap them, here and in an arm.
    for body in [
        "get(p Pair) Byte:\n    p is Pair(left: a, ...)\n    a\n",
        "get(p Pair) Byte: when p is\n    Pair(left: a, ...) then a\n",
    ] {
        let (error, detail) = check_pair(body).unwrap_err();
        assert_eq!(error, SourceCheckError::Type);
        assert!(
            detail.contains("new name comes first") && detail.contains("`a: left`"),
            "{detail}"
        );
    }
    check_pair("get(p Pair) Byte:\n    p is Pair(a: left, ...)\n    a\n").unwrap();
    check_pair("get(p Pair) Byte:\n    p is Pair(left, ...)\n    left\n").unwrap();
    check_pair("get(p Pair) Byte:\n    p is Pair(a: left, ...)\n    a\n").unwrap();
}

#[test]
fn a_pattern_ending_in_a_rest_marker_takes_fields_by_name() {
    let pair = "#unrestricted\nFlag is in 0 to 1\nPair has\n    left Byte\n    right Flag\n\n";
    check(&format!(
        "{pair}get(p Pair) Flag:\n    p is Pair(right, ...)\n    right\n"
    ))
    .unwrap();
}
