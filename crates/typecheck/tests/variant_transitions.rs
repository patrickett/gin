//! `::` transitions in a variant's `where` (decision 9): proved where the variant is returned,
//! and learned by a caller where it matches that variant. The place is forgotten at the call.
mod support;

use ast::Convention;
use ast_build::{
    E, Function, Promise, S, Source, assign, bind, bind_as, case, for_range, function, leaves,
    name, on, providing, record, ret, source, when, when_is, within,
};
use support::check;
use typecheck::{CheckedSourceModule, Limits, SourceCheckError, check_module};

fn n() -> E {
    name("c").dot("n")
}

/// `bump(c mut Counter where c.n < 100) .Grown where (..) or .Kept where (..)`, with no body
fn header(function: Function, kept: impl Into<Vec<Promise>>) -> Function {
    counted(function, n().less(100))
        .gives_case(case("Grown"), [leaves(n(), n() + 1)])
        .gives_case(case("Kept"), kept)
        .required()
}

fn counted(function: Function, condition: E) -> Function {
    function.passed_as("c", Convention::Mut, name("Counter").given(condition))
}

fn unchanged() -> [Promise; 1] {
    [leaves(n(), n())]
}

/// Adds `by` and returns `.Grown` below 50, otherwise `.Kept` after `before_kept`.
fn bumping(by: i32, before_kept: impl Into<Vec<S>>) -> Vec<S> {
    let grown = [assign(n(), n() + by), ret(case("Grown"))];
    let mut body = vec![when(n().less(50), grown)];
    body.extend(before_kept.into());
    body.push(ret(case("Kept")));
    body
}

fn bump() -> Function {
    header(function("bump"), unchanged()).body(bumping(1, []))
}

fn with(bump: Function) -> Source {
    source()
        .with(record("Counter").field("n", within(0, 100)).unrestricted())
        .with(bump)
}

fn matching(result: E, grown: E, kept: E) -> E {
    when_is(result, [on("Grown").then(grown), on("Kept").then(kept)])
}

/// `use_it(c mut Counter where c.n = 3) in lower to upper`
fn caller(lower: i32, upper: i32, body: impl Into<Vec<S>>) -> Function {
    counted(function("use_it"), n().equals(3))
        .gives(within(lower, upper))
        .body(body)
}

fn call() -> E {
    name("bump").call([name("c")])
}

/// Returns `c.n` from both arms.
fn reading(lower: i32, upper: i32) -> Function {
    caller(lower, upper, [ret(matching(call(), n(), n()))])
}

fn unproved(bump: Function) {
    assert_eq!(check(&with(bump)), Err(SourceCheckError::Unproved));
}

#[test]
fn each_variant_proves_its_own_transition_and_the_caller_learns_it_in_the_arm() {
    check(&with(bump()).with(reading(3, 4))).unwrap();
    // Negative control: without the transitions the caller knows nothing of `c.n`.
    let bare = counted(function("bump"), n().less(100))
        .gives_case(case("Grown"), [])
        .gives_case(case("Kept"), [])
        .body(bumping(1, []));
    assert!(check(&with(bare).with(reading(3, 4))).is_err());
    // The arm learns its own variant's value, not the other's.
    assert!(check(&with(bump()).with(reading(4, 4))).is_err());
}

#[test]
fn a_transition_in_one_variant_only() {
    let program = |kept: E| {
        with(header(function("bump"), []).body(bumping(1, []))).with(caller(
            0,
            100,
            [ret(matching(call(), n() - 4, kept))],
        ))
    };
    check(&program(n())).unwrap();
    // In `Kept` nothing is learned: `c.n - 4` there is not proved.
    assert!(check(&program(n() - 4)).is_err());
}

#[test]
fn a_transition_false_where_its_variant_is_returned_is_unproved() {
    unproved(bump().body(bumping(2, [])));
    // The variants' transitions are not swapped: `Kept` with a changed place is refused too.
    unproved(bump().body(bumping(1, [assign(n(), 0)])));
}

#[test]
fn a_place_used_before_the_result_is_matched_stays_forgotten() {
    let early = [
        bind("r", call()),
        bind_as("seen", within(3, 4), n()),
        ret(matching(name("r"), name("seen"), name("seen"))),
    ];
    assert!(check(&with(bump()).with(caller(3, 4, early))).is_err());
    let late = [bind("r", call()), ret(matching(name("r"), n(), n()))];
    check(&with(bump()).with(caller(3, 4, late))).unwrap();
}

#[test]
fn a_transitioned_place_in_a_loop() {
    let climbing = |upper: i32| {
        let step = bind_as("step", within(0, 1), matching(call(), 1.into(), 0.into()));
        with(bump()).with(
            counted(function("climb"), n().equals(0))
                .gives(within(0, upper))
                .body([
                    for_range("i", 0, 9).holding(n().at_most("i")).run([step]),
                    ret(n()),
                ]),
        )
    };
    check(&climbing(10)).unwrap();
    // Negative control: the invariant bounds `c.n` by the passes, not tighter.
    assert!(check(&climbing(9)).is_err());
}

#[test]
fn transitions_reach_a_caller_in_another_module() {
    let library: CheckedSourceModule = check_module(
        "lib.counter",
        &with(bump()).written(),
        &[],
        Limits::default(),
    )
    .unwrap();
    let client = |range: &str| {
        let text = format!(
            "lib.counter use Counter, bump\n\nuse_it(c mut Counter where c.n = 3) in {range}: return when bump(c) is\n    .Grown then c.n\n    .Kept then c.n\n"
        );
        let file = parser::parse_strict(&text).unwrap();
        check_module("app.client", &file, &[&library], Limits::default())
    };
    client("3 to 4").unwrap();
    assert!(client("4 to 4").is_err());
}

#[test]
fn a_trait_provided_inline_result_carries_its_transitions() {
    let step = || function("step").bare("self");
    let program = |kept: Vec<Promise>, rank_lower: i32| {
        let stepping = |function: Function, lower: i32| {
            let stepped = name("s").dot("step").call([name("c")]);
            counted(function, n().equals(3))
                .gives(within(lower, 4))
                .body([ret(matching(stepped, n(), n()))])
        };
        let ranked = function("rank")
            .param("kind", providing("Stepper"))
            .param("s", "kind");
        source()
            .with(record("Counter").field("n", within(0, 100)).unrestricted())
            .with(record("Stepper").method(header(step(), unchanged())))
            .with(
                record("Plain")
                    .provides("Stepper")
                    .field("k", within(0, 9))
                    .method(header(step(), kept).body(bumping(1, [])))
                    .unrestricted(),
            )
            .with(stepping(ranked, rank_lower))
            .with(stepping(function("direct").param("s", "Plain"), 3))
    };
    check(&program(unchanged().into(), 3)).unwrap();
    // The provider must repeat the transition text.
    assert_eq!(check(&program(vec![], 3)), Err(SourceCheckError::Type));
    // Through the bound, the arm learns its own variant's value only.
    assert!(check(&program(unchanged().into(), 4)).is_err());
}
