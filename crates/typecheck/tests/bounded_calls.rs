//! A type parameter declared `element has Trait` can have the trait's methods called on it:
//! `element.release(value)` ends an owned `value`, and nothing else can.
mod support;

use ast_build::{
    Declaration, Function, S, Source, function, name, providing, record, ret_nothing, source, take,
};
use support::check;
use typecheck::SourceCheckError;

fn with_release(declaration: impl Into<Declaration>) -> Source {
    source()
        .with(record("Release").method(function("release").bare("self").required()))
        .with(declaration)
}

fn release() -> S {
    name("element").dot("release").call([name("value")]).into()
}

/// `name(element has Release, value element)`
fn bounded(name: &str) -> Function {
    function(name)
        .param("element", providing("Release"))
        .param("value", "element")
}

#[test]
fn a_bounded_parameter_can_be_released_through_its_trait() {
    check(&with_release(
        bounded("dispose").body([release(), ret_nothing()]),
    ))
    .unwrap();
}

#[test]
fn without_the_call_an_owned_generic_value_is_unconsumed() {
    assert_eq!(
        check(&with_release(bounded("dispose").body([ret_nothing()]))),
        Err(SourceCheckError::Unconsumed)
    );
}

#[test]
fn a_released_value_cannot_be_used_again() {
    assert_eq!(
        check(&with_release(bounded("twice").body([
            release(),
            release(),
            ret_nothing()
        ]))),
        Err(SourceCheckError::UseAfterMove)
    );
}

#[test]
fn an_unbounded_parameter_has_no_methods() {
    let unbounded = function("dispose")
        .bare("element")
        .param("value", "element");
    assert!(check(&with_release(unbounded.body([release(), ret_nothing()]))).is_err());
}

#[test]
fn a_type_declaration_bounds_its_parameter_for_its_methods() {
    check(&with_release(
        record("Wrapped")
            .over_type("element", providing("Release"))
            .field("value", "element")
            .method(function("release").bare("self").body([
                take("self", "Wrapped", ["value"]),
                release(),
                ret_nothing(),
            ])),
    ))
    .unwrap();
}
