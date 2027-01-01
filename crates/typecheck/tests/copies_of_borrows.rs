//! What a borrow refers to is copied by being given where a value is wanted: the type of what
//! receives it decides.
mod support;

use ast::Convention::Ref;
use ast_build::{
    Declaration, bind, bind_as, borrowed, fix_as, function, name, numbers, record, ret, source,
    within,
};
use support::check;
use typecheck::SourceCheckError;

fn with(
    declarations: impl IntoIterator<Item = Declaration>,
    function: impl Into<Declaration>,
) -> Result<(), SourceCheckError> {
    let all = declarations
        .into_iter()
        .fold(source(), |all, declaration| all.with(declaration));
    check(&all.with(function)).map(|_| ())
}

fn stats() -> Declaration {
    record("Stats").field("count", within(0, 9)).unrestricted()
}

#[test]
fn a_copyable_record_is_copied_out_of_a_ref() {
    let copy = function("copy").passed_as("value", Ref, "Stats");
    assert_eq!(
        with([stats()], copy.gives("Stats").body([ret("value")])),
        Ok(())
    );
}

/// A copy of a linear value would duplicate its obligation, so it cannot be moved out.
#[test]
fn a_linear_referent_is_not_moved_out() {
    let token = record("Token").field("number", within(0, 9));
    let take = function("take").passed_as("value", Ref, "Token");
    assert_eq!(
        with([token.into()], take.gives("Token").body([ret("value")])),
        Err(SourceCheckError::MoveOutOfBorrow)
    );
}

#[test]
fn a_borrowed_number_is_read_as_the_number() {
    let read = function("read").passed_as("value", Ref, within(0, 9));
    assert_eq!(
        with([], read.gives(within(0, 9)).body([ret("value")])),
        Ok(())
    );
}

/// The copy is its own value: the original is untouched and both can be used.
#[test]
fn the_copy_and_the_original_are_both_usable() {
    let twice = function("twice").passed_as("value", Ref, "Stats");
    let body = [
        bind_as("first", "Stats", "value"),
        bind("second", "value"),
        ret("first"),
    ];
    assert_eq!(with([stats()], twice.gives("Stats").body(body)), Ok(()));
}

/// Borrowing a field of a record and reading it.
#[test]
fn a_binding_declared_ref_borrows_a_place() {
    let count = numbers("Count", 0, 9).unrestricted();
    let tally = record("Tally").field("count", "Count").unrestricted();
    let count_of = function("count_of").passed_as("value", Ref, "Tally");
    let body = [
        fix_as("seen", borrowed("Count"), name("value").dot("count")),
        ret("seen"),
    ];
    assert_eq!(
        with([count, tally], count_of.gives("Count").body(body)),
        Ok(())
    );
}
