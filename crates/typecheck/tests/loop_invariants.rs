//! `while cond where P do` and `for i in a to b where P do`: the invariant is optional and never
//! inferred. It must hold on entry, is assumed at the head of every pass, must be re-established
//! by the end of the pass, and at exit it (with the negated condition, or the counter just past
//! the end) is how the checker learns the loop's total effect on a record.
mod support;

use ast::Convention;
use ast_build::{
    E, Function, Record, S, Source, assign, bind_as, for_range, function, given, name, record, ret,
    ret_nothing, source, while_true, within,
};
use support::check;
use typecheck::SourceCheckError;

fn buf() -> Record {
    let n = || name("self").dot("n");
    record("Buf")
        .field("n", within(0, 100))
        .method(
            function("len")
                .passed("self", Convention::Ref)
                .gives(within(0, 100))
                .body([ret(n())]),
        )
        .method(
            function("add")
                .passed_as("self", Convention::Mut, given(n().less(100)))
                .leaves(n(), n() + 1)
                .body([assign(n(), n() + 1), ret_nothing()]),
        )
}

fn len() -> E {
    name("b").dot("len")
}

fn push() -> S {
    name("b").dot("add").into()
}

fn step(by: i32) -> S {
    assign("i", name("i") + by)
}

/// `fill(b mut Buf where b.len = 0, k in lower to upper)`
fn fill(lower: i32, upper: i32) -> Function {
    function("fill")
        .passed_as("b", Convention::Mut, name("Buf").given(len().equals(0)))
        .param("k", within(lower, upper))
}

fn program(fill: Function) -> Source {
    source().with(buf()).with(fill)
}

fn while_running(invariant: impl Into<Option<E>>, pass: impl Into<Vec<S>>) -> Source {
    program(fill(0, 40).leaves(len(), "k").body([
        bind_as("i", within(0, 50), 0),
        while_true(name("i").less("k")).holding(invariant).run(pass),
        ret_nothing(),
    ]))
}

fn with_while(invariant: impl Into<Option<E>>) -> Source {
    while_running(invariant, [push(), step(1)])
}

fn for_running(upper: E, invariant: impl Into<Option<E>>, pass: impl Into<Vec<S>>) -> Source {
    program(fill(1, 50).leaves(len(), "k").body([
        for_range("i", 0, upper).holding(invariant).run(pass),
        ret_nothing(),
    ]))
}

fn with_for(invariant: impl Into<Option<E>>) -> Source {
    for_running(name("k") - 1, invariant, [push()])
}

fn counted() -> E {
    len().equals("i")
}

fn counted_within_k() -> E {
    counted().and(name("i").at_most("k"))
}

fn assert_unproved(source: &Source) {
    assert_eq!(check(source), Err(SourceCheckError::Unproved));
}

#[test]
fn a_while_invariant_gives_the_loops_total_effect() {
    check(&with_while(counted_within_k())).unwrap();
}

#[test]
fn a_range_for_invariant_gives_the_loops_total_effect() {
    check(&with_for(counted())).unwrap();
}

#[test]
fn an_invariant_false_at_entry_is_refused() {
    let ahead = || len().equals(name("i") + 1);
    assert_unproved(&with_while(ahead().and(name("i").at_most("k"))));
    assert_unproved(&with_for(ahead()));
}

#[test]
fn a_body_that_does_not_reestablish_it_is_refused() {
    assert_unproved(&while_running(counted_within_k(), [push(), step(2)]));
    assert_unproved(&for_running(name("k") - 1, counted(), [push(), push()]));
}

#[test]
fn an_invariant_too_weak_for_the_claim_after_the_loop_is_refused_at_the_use() {
    assert_unproved(&with_while(counted()));
    assert_unproved(&with_for(name("i").at_least(0)));
}

#[test]
fn a_push_that_needs_a_moving_bound_is_unproved_without_an_invariant() {
    assert_unproved(&with_while(None));
    assert_unproved(&with_for(None));
}

#[test]
fn the_wrong_direction_and_a_counter_not_matching_the_bound_are_refused() {
    let falling = || len() + "i";
    assert_unproved(&with_while(
        falling().equals("k").and(name("i").at_most("k")),
    ));
    assert_unproved(&with_for(falling().equals(0)));
    // The range is inclusive: `0 to k` makes `k + 1` passes, so the claim `b.len :: k` is false.
    assert_unproved(&for_running(name("k"), counted(), [push()]));
}

#[test]
fn a_record_changed_by_a_bare_method_call_is_forgotten_at_the_loop_head() {
    // `b.add` written without parentheses lends `b` `mut`: what the entry claim said of `b.len`
    // is not true of later passes, so reading it as 0 inside the loop is refused.
    let read = || bind_as("z", within(0, 0), len());
    let inside = fill(0, 40).body([
        bind_as("i", within(0, 50), 0),
        while_true(name("i").less(3)).run([read(), push(), step(1)]),
        ret_nothing(),
    ]);
    assert_eq!(check(&program(inside)), Err(SourceCheckError::Type));
    // Control: before the loop the claim holds.
    check(&program(fill(0, 40).body([read(), ret_nothing()]))).unwrap();
}

#[test]
fn an_invariant_that_allows_overshoot_does_not_prove_the_exact_total() {
    // Two pushes per pass: `b.len = i` holds, but the loop can end one past `k`.
    assert_unproved(&while_running(counted(), [push(), push(), step(2)]));
}
