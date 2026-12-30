//! Writing one element is a checked place write (`element_writes.rs`).
mod support;

use ast::Convention;
use ast_build::{
    Source, array_of, assign, bind, function, int, name, numbers, record, ret, source, within,
};
use support::check;
use typecheck::SourceCheckError;

/// A function that writes a `Digit` into an array of `element`.
fn writing_into(element: &str) -> Source {
    source()
        .with(numbers("Digit", 0, 9).unrestricted())
        .with(numbers("Small", 0, 3).unrestricted())
        .with(
            function("f")
                .passed_as("cells", Convention::Mut, array_of(element, 3))
                .param("n", "Digit")
                .gives(within(0, 9))
                .body([assign(name("cells").at(0), "n"), ret(0)]),
        )
}

#[test]
fn writing_an_element_is_a_checked_place_write() {
    check(&writing_into("Digit")).unwrap();
    // The elements are typed by the array's type: a `Digit` is not a `Small`.
    assert_eq!(check(&writing_into("Small")), Err(SourceCheckError::Type));
}

/// A field path is still a place, and still works.
#[test]
fn a_field_path_is_unchanged() {
    let value = || name("held").dot("value");
    check(
        &source()
            .with(record("Box").field("value", within(0, 9)).unrestricted())
            .with(function("f").gives(within(0, 9)).body([
                bind("held", name("Box").call_named([("value", int(1))])),
                assign(value(), 4),
                ret(value()),
            ])),
    )
    .unwrap();
}
