//! `binder: field` in a pattern binds the local `binder` to the field named `field`; a bare
//! name beside labels means the field of that name. Every field is named exactly once.
mod support;

use ast_build::{E, Pattern, Source, function, name, on, record, source, take_as, within};
use support::check;
use typecheck::SourceCheckError;

/// A function that takes a pair apart by `pattern` and gives `value`.
fn taking(name: &str, upper: i32, pattern: Pattern, value: E) -> Source {
    source()
        .with(
            record("Pair")
                .field("left", within(0, 9))
                .field("right", within(0, 9)),
        )
        .with(
            function(name)
                .param("pair", "Pair")
                .gives(within(0, upper))
                .body([take_as("pair", pattern), value.into()]),
        )
}

fn pair() -> Pattern {
    on("Pair")
}

#[test]
fn labels_pick_fields_in_any_order() {
    let pattern = pair()
        .with_field("second", "right")
        .with_field("first", "left");
    check(&taking("flip", 99, pattern, name("first") * 10 + "second")).unwrap();
}

#[test]
fn a_bare_name_beside_a_label_is_the_field_of_that_name() {
    let pattern = pair().with("left").with_field("other", "right");
    check(&taking("mixed", 99, pattern, name("left") * 10 + "other")).unwrap();
}

#[test]
fn an_unknown_field_is_rejected() {
    let pattern = pair().with_field("a", "left").with_field("b", "middle");
    assert!(check(&taking("bad", 9, pattern, name("a"))).is_err());
}

#[test]
fn a_field_named_twice_is_rejected() {
    let pattern = pair().with_field("a", "left").with_field("b", "left");
    assert_eq!(
        check(&taking("twice", 9, pattern, name("a"))),
        Err(SourceCheckError::Duplicate)
    );
}

#[test]
fn every_field_must_be_named() {
    let pattern = pair().with_field("a", "left");
    assert!(check(&taking("short", 9, pattern, name("a"))).is_err());
}
