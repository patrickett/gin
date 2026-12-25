//! `when comparison then return v` at the start of a body.
//!
//! Each guard splits the checker's replay into a path that returns and a path that goes on, so
//! `n` guards cost `n + 1` worlds. Facts follow the split: the comparison holds in the block and
//! its negation holds for the rest of the body.
mod support;

use ast_build::{
    E, Function, S, Source, assign, bind, bind_as, function, int, name, ret, source, when,
    when_else, within,
};
use support::check;
use typecheck::{CheckedSourceBodyKind, SourceCheckError};

/// `f(n in 0 to largest) in 0 to upper`
fn f(largest: i32, upper: i32, body: impl Into<Vec<S>>) -> Function {
    function("f")
        .param("n", within(0, largest))
        .gives(within(0, upper))
        .body(body)
}

fn program(upper: i32, body: impl Into<Vec<S>>) -> Source {
    source().with(f(9, upper, body))
}

fn n() -> E {
    name("n")
}

fn guard(condition: E, value: impl Into<E>) -> S {
    when(condition, [ret(value)])
}

fn ok(upper: i32, body: impl Into<Vec<S>>) {
    check(&program(upper, body)).unwrap();
}

fn refused(upper: i32, body: impl Into<Vec<S>>) {
    assert!(check(&program(upper, body)).is_err());
}

fn unsupported(body: impl Into<Vec<S>>) {
    assert!(matches!(
        check(&program(9, body)),
        Err(SourceCheckError::Unsupported)
    ));
}

#[test]
fn a_guard_that_returns_checks() {
    ok(9, [guard(n().less(2), 0), ret("n")]);
}

/// The rest of the body knows the guard failed: `n >= 2`, so `n - 2` stays inside `0 to 7`.
#[test]
fn the_negated_guard_holds_after_it() {
    ok(7, [guard(n().less(2), 0), ret(n() - 2)]);
}

/// Negative control for the test above: without the guard `n - 2` can be negative.
#[test]
fn without_the_guard_the_same_subtraction_is_refused() {
    refused(7, [ret(n() - 2)]);
}

/// The comparison holds inside the block: `n > 5` makes `n - 5` at least 1 and at most 4.
#[test]
fn the_guard_holds_inside_its_block() {
    ok(4, [guard(n().greater(5), n() - 5), ret(0)]);
}

#[test]
fn a_returned_value_outside_the_result_domain_is_refused() {
    refused(9, [guard(n().greater(5), n() + 10), ret("n")]);
}

#[test]
fn the_block_may_bind_before_it_returns() {
    let block = [bind("base", n() + 1), ret("base")];
    ok(9, [when(n().less(2), block), ret("n")]);
}

#[test]
fn a_bad_statement_before_the_return_is_refused() {
    let block = [bind_as("base", within(0, 9), n() + 100), ret(0)];
    refused(9, [when(n().less(2), block), ret("n")]);
}

#[test]
fn several_guards_each_narrow_what_follows() {
    ok(
        3,
        [
            guard(n().less(3), 0),
            guard(n().less(6), 1),
            guard(n().less(9), 2),
            ret(n() - 6),
        ],
    );
}

/// Worlds grow by one per guard, not doubling: forty guards check under the default limits.
#[test]
fn many_guards_stay_linear() {
    let mut body: Vec<S> = (0..40)
        .map(|bound| guard(n().equals(bound), bound))
        .collect();
    body.push(ret("n"));
    check(&source().with(f(99, 99, body))).unwrap();
}

#[test]
fn a_guard_with_nothing_after_it_is_not_yet_supported() {
    unsupported([guard(n().less(2), 0)]);
}

#[test]
fn a_guard_with_an_else_is_not_yet_supported() {
    unsupported([when_else(n().less(2), [ret(0)], [ret(1)]), ret("n")]);
}

/// A block that falls through is a join (fall_through_joins.rs), not a guard.
#[test]
fn a_block_that_falls_through_is_a_join_not_a_guard() {
    ok(
        9,
        [
            bind("m", "n"),
            when(n().less(2), [assign("m", 5)]),
            ret("m"),
        ],
    );
}

fn recorded(source: &Source, function: &str) -> Vec<CheckedSourceBodyKind> {
    let file = check(source).expect("checks");
    let index = file
        .functions
        .iter()
        .position(|f| f.name == function)
        .expect("declared");
    let body = file.bodies[index].as_ref().expect("the body is recorded");
    body.expressions.iter().map(|e| e.kind.clone()).collect()
}

fn selects(kinds: &[CheckedSourceBodyKind]) -> usize {
    kinds
        .iter()
        .filter(|kind| matches!(kind, CheckedSourceBodyKind::Select { .. }))
        .count()
}

/// The guard becomes a `Select`: the returned value when the comparison holds, the rest of the
/// body's value when it does not.
#[test]
fn a_guard_is_recorded_as_a_select() {
    let kinds = recorded(&program(9, [guard(n().less(2), 0), ret("n")]), "f");
    assert!(selects(&kinds) > 0, "{kinds:?}");
}

/// The recorder has no guard facts of its own: `n - 2` is typed from `n in 0 to 9`, below the
/// result's `0 to 7`. Recording must still succeed, because the checker proved it.
#[test]
fn a_value_proved_by_the_guard_is_still_recorded() {
    let _ = recorded(&program(7, [guard(n().less(2), 0), ret(n() - 2)]), "f");
}

/// A call with known arguments folds the whole guard away.
#[test]
fn a_known_call_folds_through_the_guard() {
    let calling = |caller: &str, argument: i128| {
        function(caller)
            .gives(within(0, 9))
            .body([ret(name("f").call([int(argument)]))])
    };
    let source = program(9, [guard(n().less(2), 7), ret("n")])
        .with(calling("g", 1))
        .with(calling("h", 5));
    for (caller, expected) in [("g", 7), ("h", 5)] {
        let kinds = recorded(&source, caller);
        assert!(
            !kinds
                .iter()
                .any(|kind| matches!(kind, CheckedSourceBodyKind::Call { .. })),
            "{caller}: {kinds:?}"
        );
        assert!(
            kinds.iter().any(|kind| matches!(
                kind,
                CheckedSourceBodyKind::Integer(value) if *value == expected.into()
            )),
            "{caller}: {kinds:?}"
        );
    }
}

fn outside() -> E {
    n().less(2).or(n().greater(7))
}

fn inside() -> E {
    n().greater(2).and(n().less(6))
}

/// `a or b`: when it fails both comparisons failed, so `n` lies in `2 to 7`.
#[test]
fn a_failed_or_negates_every_comparison() {
    ok(5, [guard(outside(), 0), ret(n() - 2)]);
}

/// Negative control: only one comparison failing leaves `n - 2` open to numbers above 5.
#[test]
fn one_comparison_alone_is_not_enough_after_an_or() {
    refused(5, [guard(n().less(2), 0), ret(n() - 2)]);
}

/// `a and b`: inside the block both held, so `n` lies in `3 to 5`.
#[test]
fn an_and_assumes_every_comparison_inside_its_block() {
    ok(2, [guard(inside(), n() - 3), ret(0)]);
}

/// Soundness: after a failed `and` either comparison may have failed, so no fact is gained.
#[test]
fn a_failed_and_gains_no_fact() {
    refused(6, [guard(inside(), 0), ret(n() - 3)]);
}

#[test]
fn mixing_and_with_or_is_not_yet_supported() {
    let mixed = n().less(2).or(n().greater(7).and(n().less(9)));
    unsupported([guard(mixed, 0), ret("n")]);
}

/// Twenty comparisons in one `or` check under the default limits.
#[test]
fn a_long_or_stays_linear() {
    let any = (1..20).fold(n().equals(0), |any, k| any.or(n().equals(k * 2)));
    check(&source().with(f(99, 99, [guard(any, 0), ret("n")]))).unwrap();
}

#[test]
fn and_and_or_conditions_are_recorded() {
    for condition in [outside(), inside()] {
        let kinds = recorded(&program(9, [guard(condition, 0), ret("n")]), "f");
        // Each test is a 1-or-0 choice (two), counted into one comparison that picks the arm (one):
        // the arms belong to that single choice, so a call in one runs only when it is taken.
        assert_eq!(selects(&kinds), 3, "{kinds:?}");
    }
}
