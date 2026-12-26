//! `place +: value` stores `place + value` back, by the same rules as `place + value`.
mod support;

use ast::{
    BinaryOperator::{Add, Multiply, Subtract},
    Convention,
};
use ast_build::{
    Function, S, Source, bind, bind_as, domain_of, for_range, function, int, name, numbers, record,
    ret, ret_nothing, source, update, within,
};
use support::check;
use typecheck::SourceCheckError;

fn f(body: impl Into<Vec<S>>) -> Function {
    function("f").body(body)
}

fn ok(source: &Source) {
    check(source).unwrap();
}

fn refused(source: &Source, error: SourceCheckError) {
    assert_eq!(check(source), Err(error));
}

#[test]
fn an_integer_local_is_updated_exactly() {
    let returning = |value: i32| {
        source().with(
            f([
                bind_as("n", within(0, 20), 1),
                update("n", Add, 4),
                update("n", Multiply, 2),
                update("n", Subtract, 3),
                ret("n"),
            ])
            .gives(within(value, value)),
        )
    };
    ok(&returning(7));
    refused(&returning(6), SourceCheckError::Type);
}

#[test]
fn the_result_must_fit_the_places_declared_range() {
    let adding = |value: i32| {
        source().with(
            f([
                bind_as("n", within(0, 5), 3),
                update("n", Add, value),
                ret("n"),
            ])
            .gives(within(0, 5)),
        )
    };
    assert!(check(&adding(3)).is_err(), "3 + 3 leaves 0 to 5");
    ok(&adding(2));
}

#[test]
fn a_place_must_be_assignable_like_any_reassignment() {
    let unassignable = f([update("x", Add, 1), ret("x")])
        .param("x", within(0, 5))
        .gives(within(0, 9));
    refused(&source().with(unassignable), SourceCheckError::Immutable);
    let missing = f([update("missing", Add, 1), ret_nothing()]);
    refused(&source().with(missing), SourceCheckError::UnknownName);
    let lent =
        f([update("x", Add, 0), ret_nothing()]).passed_as("x", Convention::Mut, within(0, 5));
    ok(&source().with(lent));
}

#[test]
fn a_field_path_can_be_updated() {
    let x = || name("q").dot("x");
    let adding = |value: i32| {
        source()
            .with(record("P").field("x", within(0, 9)).unrestricted())
            .with(
                f([
                    bind("q", name("P").call_named([("x", int(2))])),
                    update(x(), Add, value),
                    ret(x()),
                ])
                .gives(within(5, 5)),
            )
    };
    ok(&adding(3));
    assert!(check(&adding(8)).is_err(), "2 + 8 leaves 0 to 9");
}

#[test]
fn an_accumulator_in_a_loop_is_exact() {
    ok(&source().with(
        f([
            bind_as("s", within(0, 9), 0),
            for_range("i", 1, 3).run([update("s", Add, "i")]),
            ret("s"),
        ])
        .gives(within(6, 6)),
    ));
}

#[test]
fn a_nominal_place_uses_its_infix_method() {
    let add = function("add")
        .infix("+")
        .bare("self")
        .param("rhs", "Self")
        .body([
            bind_as("a", domain_of("Self"), "self"),
            bind_as("b", domain_of("Self"), "rhs"),
            ret(name("a") + "b"),
        ]);
    let updating = |operator| {
        source()
            .with(record("Numeric").method(add.clone()))
            .with(numbers("Level", 0, 9).wrap().unrestricted())
            .with(record("Level").provides("Numeric"))
            .with(f([
                bind_as("a", "Level", 7),
                update("a", operator, 5),
                ret_nothing(),
            ]))
    };
    ok(&updating(Add));
    // Without an infix method for the operator there is nothing to call.
    refused(&updating(Multiply), SourceCheckError::Type);
}

#[test]
fn a_linear_place_is_never_overwritten() {
    let source = source()
        .with(record("Box").field("n", within(0, 9)))
        .with(f([update("b", Add, 1), ret_nothing()]).passed_as("b", Convention::Mut, "Box"));
    refused(&source, SourceCheckError::OverwriteLinear);
}

#[test]
fn comparisons_have_no_compound_form() {
    assert!(parser::parse_strict("f(x mut in 0 to 5):\n  x <: 1\n  return\n").is_err());
}
