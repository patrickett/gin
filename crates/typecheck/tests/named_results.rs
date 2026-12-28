//! `f(..) first T, second U` returns a record with those fields: `return a, b` builds it and
//! the caller reads `r.first`.
use typecheck::{Limits, SourceCheckError, check_file};

fn check(text: &str) -> Result<(), SourceCheckError> {
    let source = parser::parse_strict(text).expect("strict source syntax");
    check_file(&source, Limits::default()).map(|_| ())
}

const PAIR: &str = "Pair has
    left in 0 to 9
    right in 0 to 9

    split(self) first in 0 to 9, second in 0 to 9:
        self is Pair(left, right)
        return left, right

";

#[test]
fn several_named_results_are_returned_and_read_by_name() {
    check(&format!(
        "{PAIR}take(pair Pair) in 0 to 9:\n    parts: pair.split()\n    return parts.second\n"
    ))
    .unwrap();
}

#[test]
fn returning_the_wrong_number_of_values_is_a_type_error() {
    assert_eq!(
        check(&PAIR.replace("return left, right", "return left")),
        Err(SourceCheckError::Type)
    );
}

#[test]
fn a_value_outside_the_declared_range_is_rejected() {
    assert!(check(&PAIR.replace("second in 0 to 9:", "second in 0 to 3:")).is_err());
}

#[test]
fn an_unknown_result_name_is_rejected() {
    assert!(
        check(&format!(
            "{PAIR}take(pair Pair) in 0 to 9:\n    parts: pair.split()\n    return parts.third\n"
        ))
        .is_err()
    );
}

#[test]
fn two_results_may_not_share_a_name() {
    assert_eq!(
        check(&PAIR.replace("second in 0 to 9:", "first in 0 to 9:")),
        Err(SourceCheckError::Duplicate)
    );
}

#[test]
fn a_promise_about_a_field_of_a_field_is_proved_and_used() {
    let program = |promise: &str| {
        format!(
            "#unrestricted\nSize is in 0 to 1000\nPiece has\n    length Size\nHalves has\n    front Piece\n    back Piece\n\
             split(piece Piece, at Size where at <= piece.length) halves Halves where {promise}:\n    piece is Piece(length)\n    Halves(front: Piece(length: at), back: Piece(length: length - at))\n\
             need(piece Piece where piece.length >= 8):\n    piece is Piece(length)\n    return\n\
             both(piece Piece where piece.length >= 16):\n    split(piece, 8) is Halves(front, back)\n    need(front)\n    need(back)\n    return\n"
        )
    };
    let check = |source: &str| {
        let file = parser::parse_strict(source).unwrap();
        typecheck::check_file(&file, typecheck::Limits::default()).map(|_| ())
    };
    let kept = "halves.front.length = at and halves.back.length = piece.length - at";
    assert_eq!(check(&program(kept)), Ok(()));
    let unproved = Err(typecheck::SourceCheckError::Unproved);
    assert_eq!(check(&program("halves.front.length = at")), unproved);
    assert_eq!(
        check(&program("halves.back.length = piece.length")),
        unproved
    );
}
