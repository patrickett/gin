//! `()` is the unit value: an arm value or a tail expression of a function that returns nothing.
mod support;

use ast_build::{
    E, Function, S, Source, bind, function, name, on, ret, source, union, unit, when_is, within,
};
use support::check;
use typecheck::SourceCheckError;

fn with_cases(function: Function) -> Source {
    source()
        .with(union("T").case("A", []).case("B", []).unrestricted())
        .with(function)
}

fn returning(function: Function, value: E) -> Function {
    function.body([ret(value)])
}

/// `f(t T)`, returning unit for `A` and `other` for `B`
fn choosing(function: Function, other: E) -> Function {
    let arms = [on("A").then(unit()), on("B").then(other)];
    returning(function.param("t", "T"), when_is("t", arms))
}

fn digit(body: impl Into<Vec<S>>) -> Function {
    function("f").gives(within(0, 9)).body(body)
}

#[test]
fn unit_is_an_arm_value_and_a_tail() {
    check(&with_cases(choosing(function("f"), unit()))).unwrap();
    check(&with_cases(returning(function("g"), unit()))).unwrap();
    // Beside an empty call and the `()` result annotation, which keep their meaning.
    check(
        &with_cases(returning(function("g").gives(unit()), unit()))
            .with(returning(function("h"), name("g").call([]))),
    )
    .unwrap();
}

#[test]
fn unit_where_a_value_is_required_is_refused() {
    // A unit arm in a function that returns a number.
    let mixed = choosing(function("f").gives(within(0, 9)), ast_build::int(1));
    assert_eq!(check(&with_cases(mixed)), Err(SourceCheckError::Type));
    assert!(check(&with_cases(digit([ret(unit())]))).is_err());
    // A unit value bound and used as a number.
    let bound = digit([bind("u", unit()), ret(name("u") + 1)]);
    assert!(check(&with_cases(bound)).is_err());
}
