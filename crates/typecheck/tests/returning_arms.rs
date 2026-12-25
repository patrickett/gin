//! A case arm whose body is `return`: the path ends, and the arm has no value.
//!
//! The arm leaves the function with its value, typed against the function's declared result.
//! The other arms give the case's value, or go on to the statements after it.
mod support;

use ast_build::{
    Arm, E, Function, Source, function, numbers, on, record, ret, source, union, when_is, within,
};
use support::check;

fn ok(source: &Source) {
    let checked = check(source);
    assert!(
        checked.is_ok(),
        "{}\n{:?}",
        source.written().text,
        checked.err()
    );
}

fn refused(source: &Source) {
    assert!(check(source).is_err(), "{}", source.written().text);
}

fn program(function: Function) -> Source {
    source()
        .with(numbers("Code", 0, 9).unrestricted())
        .with(
            union("Outcome")
                .case("Done", [])
                .case("Failure", ["Code"])
                .unrestricted(),
        )
        .with(function)
}

fn run(lower: i32, upper: i32) -> Function {
    function("run")
        .param("o", "Outcome")
        .gives(within(lower, upper))
}

fn case(done: Arm, failure: Arm) -> E {
    when_is("o", [done, failure])
}

#[test]
fn a_returning_arm_beside_an_arm_with_a_value() {
    let value = case(on("Done").then(1), on("Failure").with("c").ret(5));
    ok(&program(run(0, 9).value(value)));
}

/// The returned value is checked against the function's declared result, not the case's.
#[test]
fn the_returned_value_is_checked_against_the_result() {
    let value = case(on("Done").then(1), on("Failure").with("c").ret(5));
    refused(&program(run(0, 4).value(value)));
}

/// The case is not the last statement: the returning arm leaves the function, and the others
/// go on to what follows.
#[test]
fn a_returning_arm_in_a_statement_leaves_the_function() {
    let within = |lower, upper| {
        program(run(lower, upper).body([
            case(on("Done").then(7), on("Failure").with("c").ret(5)).into(),
            ret(2),
        ]))
    };
    ok(&within(2, 5));
    // Both exits are in the result: 5 from the arm, 2 from after the case.
    refused(&within(2, 4));
    refused(&within(3, 5));
}

/// An arm that returns binds its fields like any other, and may use them.
#[test]
fn a_returning_arm_may_use_the_pattern_binders() {
    ok(&program(run(0, 9).body([
        case(on("Done").then(0), on("Failure").with("code").ret("code")).into(),
        ret(0),
    ])));
}

/// Every arm may return: the case then has no value, and nothing follows it.
#[test]
fn every_arm_may_return() {
    let value = case(on("Done").ret(1), on("Failure").with("c").ret(2));
    ok(&program(run(0, 9).value(value)));
}

/// A second case on the same value has its member already fixed by the first, so its other
/// arms are checked in a detached world no real path takes. A `return` there ends only that
/// check, and its value is still held to the result.
#[test]
fn a_returning_arm_in_a_detached_check_is_still_checked() {
    let twice = |value: i32| {
        program(run(0, 4).body([
            case(on("Done").then(1), on("Failure").with("c").then(2)).into(),
            case(on("Done").then(1), on("Failure").with("c").ret(value)).into(),
            ret(0),
        ]))
    };
    ok(&twice(4));
    refused(&twice(9));
}

/// A unit-valued method whose arms release: the draft's `Pushed then return`.
#[test]
fn a_bare_return_arm_in_a_unit_method() {
    let release = function("release").bare("self").body([when_is(
        "self",
        [
            on("Pushed").ret_nothing(),
            on("Failed").with("code").ret_nothing(),
        ],
    )
    .into()]);
    ok(&source()
        .with(numbers("Code", 0, 9).unrestricted())
        .with(
            union("PushResult")
                .case("Pushed", [])
                .case("Failed", ["Code"])
                .unrestricted(),
        )
        .with(record("PushResult").method(release)));
}
