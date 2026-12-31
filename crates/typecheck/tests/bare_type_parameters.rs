//! An unannotated parameter is a type parameter: `identity(element, value element) element`.
mod support;

use ast_build::{E, Function, Source, function, name, record, source, take};
use support::check;
use typecheck::SourceCheckError;

fn with_pair(function: Function) -> Source {
    source()
        .with(
            record("Pair")
                .over("element")
                .field("left", "element")
                .field("right", "element"),
        )
        .with(function)
}

fn pair_of_element() -> E {
    name("Pair").call([name("element")])
}

fn pair(left: &str, right: &str) -> E {
    name("Pair").call_named([("left", name(left)), ("right", name(right))])
}

#[test]
fn a_bare_name_declares_a_type_parameter() {
    check(&with_pair(
        function("make")
            .bare("element")
            .param("a", "element")
            .param("b", "element")
            .gives(pair_of_element())
            .value(pair("a", "b")),
    ))
    .unwrap();
}

#[test]
fn it_means_the_same_as_the_explicit_kind() {
    let swap = |start: Function| {
        with_pair(
            start
                .param("p", pair_of_element())
                .gives(pair_of_element())
                .body([
                    take("p", "Pair", ["left", "right"]),
                    pair("right", "left").into(),
                ]),
        )
    };
    check(&swap(function("swap").bare("element"))).unwrap();
    check(&swap(function("swap").param("element", "Type"))).unwrap();
}

#[test]
fn a_type_parameter_is_still_linear_so_it_cannot_be_dropped() {
    assert_eq!(
        check(&with_pair(
            function("drop")
                .bare("element")
                .param("p", pair_of_element())
                .body([take("p", "Pair", ["left", "right"]), name("left").into()]),
        )),
        Err(SourceCheckError::Unconsumed)
    );
}
