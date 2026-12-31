//! A method of a generic type that takes `self` is generic over the type's parameters, which a
//! call reads from the receiver's type.
mod support;

use ast_build::{E, Function, Record, S, Source, bind, function, name, record, source, take};
use support::check;
use typecheck::SourceCheckError;

fn pair_of_element() -> E {
    name("Pair").call([name("element")])
}

fn pair(method: Function) -> Record {
    record("Pair")
        .over("element")
        .field("left", "element")
        .field("right", "element")
        .method(method)
}

fn apart() -> S {
    take("self", "Pair", ["left", "right"])
}

fn with_swap() -> Source {
    let swapped = name("Pair").call_named([("left", name("right")), ("right", name("left"))]);
    source().with(pair(
        function("swap")
            .bare("self")
            .gives(pair_of_element())
            .body([apart(), swapped.into()]),
    ))
}

/// `name(element, p Pair(element))`
fn of_pair(name: &str) -> Function {
    function(name).bare("element").param("p", pair_of_element())
}

fn swap() -> E {
    name("p").dot("swap").call([])
}

#[test]
fn a_method_of_a_generic_type_checks_and_can_be_called() {
    let flip = of_pair("flip").gives(pair_of_element()).value(swap());
    check(&with_swap().with(flip)).unwrap();
}

#[test]
fn the_receiver_is_moved_by_a_method_that_takes_self() {
    let twice = of_pair("twice")
        .gives(pair_of_element())
        .body([bind("first", swap()), swap().into()]);
    assert_eq!(
        check(&with_swap().with(twice)),
        Err(SourceCheckError::UseAfterMove)
    );
}

#[test]
fn a_method_result_keeps_the_receivers_type_arguments() {
    // The swapped pair is a Pair of the same element, not of something else.
    let wrong = of_pair("wrong").gives("Other").value(swap());
    assert!(check(&with_swap().with(record("Other")).with(wrong)).is_err());
}

#[test]
fn a_body_error_inside_a_generic_method_is_found_where_it_is_written() {
    // Both fields are used, so nothing may be dropped: leaving one is an error.
    let first = function("first")
        .bare("self")
        .gives("element")
        .body([apart(), name("left").into()]);
    assert_eq!(
        check(&source().with(pair(first))),
        Err(SourceCheckError::Unconsumed)
    );
}
