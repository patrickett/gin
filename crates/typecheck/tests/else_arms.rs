//! `else value` as the last arm of a `when` over a union: it takes every case no arm before it
//! named, binds nothing, and so ends the value as an arm that unpacks nothing does.
mod support;

use ast_build::{
    Arm, Source, function, on, otherwise, record, source, take, union, when_is, within,
};
use support::check;
use typecheck::SourceCheckError;

/// `f(s S)`, choosing among `arms`
fn choosing(upper: i32, arms: impl Into<Vec<Arm>>) -> Source {
    source()
        .with(
            union("S")
                .case("A", [])
                .case_within("B", [("n", 0, 9)])
                .case("C", [])
                .unrestricted(),
        )
        .with(
            function("f")
                .param("s", "S")
                .gives(within(0, upper))
                .value(when_is("s", arms)),
        )
}

#[test]
fn else_takes_the_cases_left_over() {
    check(&choosing(1, [on("A").then(1), otherwise().then(0)])).unwrap();
    check(&choosing(
        9,
        [on("B").with("n").then("n"), otherwise().then(0)],
    ))
    .unwrap();
}

#[test]
fn the_else_arm_is_checked_against_the_result() {
    assert_eq!(
        check(&choosing(1, [on("A").then(1), otherwise().then(5)])),
        Err(SourceCheckError::Type)
    );
}

#[test]
fn an_else_with_nothing_left_to_take_is_refused() {
    let arms = [
        on("A").then(1),
        on("B").with("n").then(0),
        on("C").then(0),
        otherwise().then(0),
    ];
    assert_eq!(check(&choosing(1, arms)), Err(SourceCheckError::Duplicate));
}

#[test]
fn else_does_not_drop_a_linear_payload() {
    let source = source()
        .with(
            record("Token").field("n", within(0, 9)).method(
                function("end")
                    .bare("self")
                    .body([take("self", "Token", ["n"])]),
            ),
        )
        .with(union("L").case("Held", ["Token"]).case("None", []))
        .with(
            function("f")
                .param("l", "L")
                .gives(within(0, 1))
                .value(when_is("l", [on("None").then(1), otherwise().then(0)])),
        );
    assert_eq!(check(&source), Err(SourceCheckError::Unconsumed));
}

#[test]
fn the_else_arm_has_a_recorded_body() {
    let arms = [on("B").with("n").then("n"), otherwise().then(7)];
    let checked = check(&choosing(9, arms)).unwrap();
    assert!(checked.bodies[0].is_some());
}
