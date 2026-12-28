//! Range loops whose pass count is not one known small number: a variable bound, a count
//! beyond the unroll limit, or a branching body beyond its limit. The body is checked once
//! and must be sound for every count from zero up to the largest the types allow.
mod support;

use ast::Convention;
use ast_build::{
    E, Function, S, Source, assign, bind, bind_as, fix, for_range, function, int, name, pick,
    record, ret, ret_nothing, source, take, within,
};
use support::check;
use typecheck::SourceCheckError;

fn ok(source: &Source) {
    let checked = check(source);
    assert!(
        checked.is_ok(),
        "{}\n{:?}",
        source.written().text,
        checked.err()
    );
}

fn refused_as(source: &Source, error: SourceCheckError) {
    assert_eq!(check(source), Err(error));
}

/// `name(x in lower to upper): return`
fn accepting(name: &str, lower: i32, upper: i32) -> Function {
    function(name).param("x", within(lower, upper))
}

/// With `take(x in 0 to 9)` and `small(x in 0 to 3)`.
fn with_take(function: Function) -> Source {
    source()
        .with(accepting("take", 0, 9))
        .with(accepting("small", 0, 3))
        .with(function)
}

fn f(body: impl Into<Vec<S>>) -> Function {
    function("f").body(body)
}

fn call(function: &str, argument: &str) -> S {
    name(function).call([name(argument)]).into()
}

/// `for i in 0 to upper do` over one statement
fn to(upper: impl Into<E>, pass: S) -> S {
    for_range("i", 0, upper).run([pass])
}

fn m_to_n(body: impl Into<Vec<S>>) -> S {
    for_range("i", "m", "n").run(body)
}

#[test]
fn the_counter_lies_between_the_bounds_whatever_they_are_at_run_time() {
    // `m` is 2 to 4, `n` is 3 to 6: the counter can be anywhere in 2 to 6, and no further.
    let taking = |lower: i32, upper: i32| {
        source().with(accepting("take", lower, upper)).with(
            f([m_to_n([call("take", "i")]), ret_nothing()])
                .param("m", within(2, 4))
                .param("n", within(3, 6)),
        )
    };
    ok(&taking(2, 6));
    assert!(check(&taking(3, 6)).is_err(), "the counter can be 2");
    assert!(check(&taking(2, 5)).is_err(), "the counter can be 6");
}

#[test]
fn inside_the_body_the_bounds_are_known_to_be_ordered() {
    // The body only runs when `m <= i <= n`, so `m` is at most `n`, which is at most 3.
    let body = [
        m_to_n([call("small", "m"), call("small", "i")]),
        ret_nothing(),
    ];
    ok(&with_take(
        f(body).param("m", within(0, 9)).param("n", within(0, 3)),
    ));
}

/// `f(m in 0 to 9, n in 0 to largest)`: `take(i)` for `i in m to n`, then `function(argument)`
fn after_empty(largest: i32, function: &str, argument: &str) -> Source {
    let body = [
        m_to_n([call("take", "i")]),
        call(function, argument),
        ret_nothing(),
    ];
    with_take(
        f(body)
            .param("m", within(0, 9))
            .param("n", within(0, largest)),
    )
}

#[test]
fn that_ordering_does_not_survive_the_loop_which_may_not_have_run() {
    // With `m = 9` and `n = 0` the loop runs zero times, so `m` can still be 9 afterwards.
    let lower = after_empty(3, "small", "m");
    assert!(check(&lower).is_err(), "m may exceed 3 after an empty loop");
    let upper = after_empty(9, "small", "n");
    assert!(check(&upper).is_err(), "n may exceed 3");
}

/// `r: when x < bound then 1 else 2`
fn branch(bound: i32) -> S {
    bind("r", pick(name("x").less(bound), 1, 2))
}

/// `f(x in 0 to 9, n in 0 to 5)`: a branch on `x < 4` on every pass, then `function(x)`
fn after_fact(function: &str) -> Source {
    with_take(
        f([to("n", branch(4)), call(function, "x"), ret_nothing()])
            .param("x", within(0, 9))
            .param("n", within(0, 5)),
    )
}

#[test]
fn a_fact_the_body_assumes_does_not_outlast_it() {
    // Inside, the then-world knows `x < 4`; afterwards `x` can be anything again.
    assert!(
        check(&after_fact("small")).is_err(),
        "x is still 0 to 9 after the loop"
    );
}

#[test]
fn a_count_that_may_be_zero_cannot_be_relied_on_to_run() {
    // The body would move `r` if it ran, and might run once or more or never.
    let source = source()
        .with(record("Res").field("v", within(0, 9)))
        .with(
            function("make")
                .gives("Res")
                .body([ret(name("Res").call_named([("v", int(1))]))]),
        )
        .with(
            function("eat")
                .param("r", "Res")
                .body([take("r", "Res", ["v"]), ret_nothing()]),
        )
        .with(
            f([
                bind("r", name("make").call([])),
                to("n", call("eat", "r")),
                ret_nothing(),
            ])
            .param("n", within(0, 5)),
        );
    refused_as(&source, SourceCheckError::UseAfterMove);
}

/// `s in 0 to 5: 0`, changed by `pass` for `i in 0 to upper`, then `last`
fn accumulating(upper: impl Into<E>, pass: S, last: S) -> Function {
    f([bind_as("s", within(0, 5), 0), to(upper, pass), last])
}

fn add_one() -> S {
    assign("s", name("s") + 1)
}

/// `s :: when s < 5 then s + 1 else 5`
fn saturate() -> S {
    assign("s", pick(name("s").less(5), name("s") + 1, 5))
}

#[test]
fn an_accumulator_must_hold_on_the_largest_count() {
    // `n` can be 5, so six passes could add to 6 and leave `0 to 5`.
    let to_n = |f: Function| source().with(f.param("n", within(0, 5)));
    let unsafe_add = to_n(accumulating("n", add_one(), ret_nothing()));
    assert!(check(&unsafe_add).is_err());
    ok(&to_n(
        accumulating("n", saturate(), ret("s")).gives(within(0, 5)),
    ));
}

/// Stores 0 on each of up to 1000 passes, and promises `0 to upper`.
fn storing_zero(upper: i32) -> Source {
    source().with(
        accumulating("n", assign("s", 0), ret("s"))
            .param("n", within(0, 999))
            .gives(within(0, upper)),
    )
}

#[test]
fn nothing_is_known_of_a_changed_value_after_an_uncounted_loop() {
    // Even though every pass stores 0, a count this large is checked once and the checker
    // only keeps the declared range.
    assert!(check(&storing_zero(0)).is_err());
    ok(&storing_zero(5));
}

/// Saturates on each of 1000 passes, and promises `lower to 5`.
fn past_the_limit(lower: i32) -> Source {
    source().with(accumulating(999, saturate(), ret("s")).gives(within(lower, 5)))
}

#[test]
fn a_count_past_the_unroll_limit_is_sound_for_every_count() {
    ok(&past_the_limit(0));
    assert!(
        check(&past_the_limit(5)).is_err(),
        "the total is not tracked past the limit"
    );
    let overflow = source().with(accumulating(999, add_one(), ret_nothing()));
    assert!(check(&overflow).is_err());
}

#[test]
fn a_branching_body_past_its_limit_is_checked_once_with_both_branches() {
    let branching =
        |pass: S| source().with(f([to(50, pass), ret_nothing()]).param("x", within(0, 9)));
    // Both arms are checked even though only one runs per pass.
    let missing = pick(name("x").less(5), name("missing").call([]), 2);
    refused_as(
        &branching(bind("r", missing)),
        SourceCheckError::UnknownName,
    );
    ok(&branching(branch(5)));
}

#[test]
fn a_record_changed_by_the_body_is_unknown_after_an_uncounted_loop() {
    let program = |lower: i32, upper: i32| {
        source()
            .with(record("P").field("x", within(0, 9)).unrestricted())
            .with(
                function("poke")
                    .passed_as("p", Convention::Mut, "P")
                    .body([assign(name("p").dot("x"), 3), ret_nothing()]),
            )
            .with(
                f([
                    bind("q", name("P").call_named([("x", int(1))])),
                    to("n", call("poke", "q")),
                    ret(name("q").dot("x")),
                ])
                .param("n", within(0, 5))
                .gives(within(lower, upper)),
            )
    };
    assert!(
        check(&program(1, 1)).is_err(),
        "q.x is 1 when n is zero and 3 otherwise"
    );
    ok(&program(0, 9));
}

#[test]
fn an_immutable_value_keeps_what_was_known_across_an_uncounted_loop() {
    ok(&with_take(
        f([fix("k", 7), to("n", call("take", "i")), ret("k")])
            .param("n", within(0, 5))
            .gives(within(7, 7)),
    ));
}

#[test]
fn a_statically_empty_range_still_has_its_body_checked() {
    // `m` is at least 5 and `n` at most 3, so the loop can never run. Its body is dead code,
    // which is checked all the same (see `unreachable_code.rs`).
    let source = source().with(
        f([m_to_n([name("missing").call([]).into()]), ret_nothing()])
            .param("m", within(5, 9))
            .param("n", within(0, 3)),
    );
    refused_as(&source, SourceCheckError::UnknownName);
}

#[test]
fn each_refusal_above_is_caused_by_the_one_thing_it_tests() {
    // After a possibly-empty loop `m` is only known to be 0 to 9: `take` accepts that,
    // `small` does not.
    ok(&after_empty(3, "take", "m"));
    refused_as(&after_empty(3, "small", "m"), SourceCheckError::Type);

    // The assumed `x < 4` is gone: `take` fits any x, `small` does not.
    ok(&after_fact("take"));
    refused_as(&after_fact("small"), SourceCheckError::Type);

    // The stored value is only as narrow as the declared range after the loop.
    ok(&storing_zero(5));
    refused_as(&storing_zero(0), SourceCheckError::Type);

    // Past the unroll limit the total is not tracked, only the declared range.
    ok(&past_the_limit(0));
    refused_as(&past_the_limit(5), SourceCheckError::Type);
}
