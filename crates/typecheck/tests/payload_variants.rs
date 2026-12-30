//! `Name(Type)` in a union's `or` list declares a variant holding one value of that type.
mod support;

use ast_build::{E, Union, case, function, name, numbers, on, ret, source, union, when_is, within};
use support::check;
use typecheck::SourceCheckError;

fn outcome(payload: &str) -> Union {
    union("Outcome")
        .case("Opened", [payload])
        .case("Failed", [])
}

fn step() -> Union {
    union("Step")
        .over("element")
        .case("Yield", ["element"])
        .case("Done", [])
}

fn step_of_element() -> E {
    name("Step").call([name("element")])
}

#[test]
fn a_variant_with_a_payload_is_built_and_matched() {
    check(
        &source()
            .with(numbers("Count", 0, 9).unrestricted())
            .with(outcome("Count"))
            .with(
                function("open")
                    .param("count", "Count")
                    .gives("Outcome")
                    .value(case("Opened").call([name("count")])),
            )
            .with(
                function("size")
                    .param("outcome", "Outcome")
                    .gives(within(0, 9))
                    .body([ret(when_is(
                        "outcome",
                        [on("Opened").with("count").then(1), on("Failed").then(0)],
                    ))]),
            ),
    )
    .unwrap();
}

#[test]
fn a_generic_union_ranges_over_its_parameters() {
    check(
        &source().with(step()).with(
            function("make")
                .bare("element")
                .param("value", "element")
                .gives(step_of_element())
                .value(case("Yield").call([name("value")])),
        ),
    )
    .unwrap();
}

#[test]
fn a_linear_payload_left_in_the_other_arm_is_unconsumed() {
    // `fallback` is owned, and the `Yield` arm never uses it.
    assert_eq!(
        check(
            &source().with(step()).with(
                function("take")
                    .bare("element")
                    .param("step", step_of_element())
                    .param("fallback", "element")
                    .gives("element")
                    .body([ret(when_is(
                        "step",
                        [
                            on("Yield").with("value").then("value"),
                            on("Done").then("fallback"),
                        ],
                    ))]),
            )
        ),
        Err(SourceCheckError::Unconsumed)
    );
}

#[test]
fn a_payload_must_name_a_type() {
    assert!(check(&source().with(outcome("Missing"))).is_err());
}
