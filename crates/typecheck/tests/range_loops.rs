//! `for i in lo to hi do body`: the body is checked once, against the weakest state any
//! earlier iteration could have left, so it holds for every number of iterations.
mod support;

use ast::Convention;
use ast_build::{
    E, Function, Record, S, Source, assign, bind, bind_as, fix, for_each, for_range, function, int,
    name, on, pick, record, ret, ret_nothing, source, take, tuple, union, unit, when_is, within,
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
    assert_eq!(check(source).unwrap_err(), error);
}

/// `take(x in 0 to upper): return`
fn taking(upper: i32) -> Source {
    source().with(function("take").param("x", within(0, upper)))
}

fn f(body: impl Into<Vec<S>>) -> Function {
    function("f").body(body)
}

fn call(function: &str, argument: &str) -> S {
    name(function).call([name(argument)]).into()
}

/// `for i in lower to upper do` over `body`
fn each_i(lower: i32, upper: impl Into<E>, body: impl Into<Vec<S>>) -> S {
    for_range("i", lower, upper).run(body)
}

/// `f(): for i in lower to upper do take(i)`
fn take_each(lower: i32, upper: impl Into<E>) -> Function {
    f([each_i(lower, upper, [call("take", "i")]), ret_nothing()])
}

#[test]
fn the_counter_ranges_over_the_bounds() {
    ok(&taking(9).with(take_each(0, 9)));
    let too_wide = taking(8).with(take_each(0, 9));
    assert!(check(&too_wide).is_err(), "9 does not fit 0 to 8");
}

#[test]
fn a_bound_that_is_not_a_constant_limits_the_counter_by_its_range() {
    let to_n = || take_each(0, "n").param("n", within(0, 5));
    ok(&taking(5).with(to_n()));
    assert!(check(&taking(4).with(to_n())).is_err());
}

#[test]
fn the_counter_cannot_be_reassigned() {
    let source = source().with(f([each_i(0, 3, [assign("i", 1)]), ret_nothing()]));
    refused_as(&source, SourceCheckError::Immutable);
}

#[test]
fn a_range_that_is_certainly_empty_never_runs_its_body() {
    ok(&taking(9).with(take_each(5, 1)));
}

#[test]
fn loops_nest() {
    let inner = for_range("j", 0, 2).run([call("take", "i"), call("take", "j")]);
    ok(&taking(9).with(f([each_i(0, 2, [inner]), ret_nothing()])));
}

fn res() -> Source {
    source()
        .with(record("Res").field("v", within(0, 9)))
        .with(function("look").passed_as("r", Convention::Ref, "Res"))
        .with(function("poke").passed_as("r", Convention::Mut, "Res"))
        .with(
            function("eat")
                .param("r", "Res")
                .body([take("r", "Res", ["v"]), ret_nothing()]),
        )
        .with(
            function("make")
                .gives("Res")
                .body([ret(name("Res").call_named([("v", int(1))]))]),
        )
}

fn make() -> S {
    bind("r", name("make").call([]))
}

/// `f()` that makes `r`, runs `body` for `i in 0 to upper`, then `after`.
fn owning(upper: i32, body: &[&str], after: &[&str]) -> Source {
    let calls = |functions: &[&str]| -> Vec<S> { functions.iter().map(|f| call(f, "r")).collect() };
    let mut statements = vec![make(), each_i(0, upper, calls(body))];
    statements.extend(calls(after));
    statements.push(ret_nothing());
    res().with(f(statements))
}

#[test]
fn an_outer_owner_can_be_lent_on_every_pass_and_ended_after() {
    ok(&owning(3, &["look", "poke"], &["eat"]));
}

#[test]
fn an_outer_owner_cannot_be_ended_inside_the_loop() {
    refused_as(&owning(3, &["eat"], &[]), SourceCheckError::UseAfterMove);
}

#[test]
fn an_outer_owner_left_unended_is_still_an_error_after_the_loop() {
    refused_as(&owning(3, &["look"], &[]), SourceCheckError::Unconsumed);
}

/// `f()` that makes `r` on every pass and calls `last` with it.
fn making_each_pass(last: &str) -> Source {
    res().with(f([each_i(0, 3, [make(), call(last, "r")]), ret_nothing()]))
}

#[test]
fn what_one_pass_makes_it_must_end() {
    refused_as(&making_each_pass("look"), SourceCheckError::Unconsumed);
    ok(&making_each_pass("eat"));
}

/// A `return` inside a range loop's body ends the path with its value.
#[test]
fn a_returned_value_inside_the_body_ends_the_path() {
    let program =
        |upper: i32| source().with(f([each_i(0, 3, [ret(1)]), ret(0)]).gives(within(0, upper)));
    ok(&program(1));
    // It is typed against the function's result, not the loop's.
    assert!(check(&program(0)).is_err());
}

#[test]
fn a_return_in_an_uncounted_range_does_not_hide_the_empty_path() {
    let program = |lower: i32, upper: i32, invariant: Option<E>, after: i32| {
        let entered = for_range("i", 1, "n").holding(invariant).run([ret(0)]);
        source().with(
            f([entered, ret(after)])
                .param("n", within(lower, upper))
                .gives(within(0, 0)),
        )
    };
    refused_as(&program(0, 100, None, 1), SourceCheckError::Type);
    ok(&program(0, 100, None, 0));
    ok(&program(1, 100, None, 1));
    refused_as(&program(0, 0, None, 1), SourceCheckError::Type);
    let invariant = || Some(name("i").at_least(1));
    refused_as(&program(0, 100, invariant(), 1), SourceCheckError::Type);
    ok(&program(0, 100, invariant(), 0));
    // The bounded, guarded strategy must keep the same skipped-path behavior.
    refused_as(&program(0, 3, None, 1), SourceCheckError::Type);
    ok(&program(0, 3, None, 0));
}

/// `n :: when n < 100 then n + 1 else 100`
fn saturate() -> S {
    assign("n", pick(name("n").less(100), name("n") + 1, 100))
}

/// `f() in lower to upper` that changes `local` from 0 on passes 0 to `last` and returns it.
fn total(result: (i32, i32), local: (&str, i32), last: i32, pass: impl Into<Vec<S>>) -> Source {
    let (local, largest) = local;
    source().with(
        f([
            bind_as(local, within(0, largest), 0),
            each_i(0, last, pass),
            ret(local),
        ])
        .gives(within(result.0, result.1)),
    )
}

#[test]
fn a_counter_can_be_updated_each_pass_within_its_declared_range() {
    ok(&total((0, 100), ("n", 100), 9, [saturate()]));
}

#[test]
fn what_was_known_before_a_loop_that_changes_it_is_forgotten() {
    let source = total((0, 0), ("n", 100), 9, [saturate()]);
    assert!(check(&source).is_err(), "n may no longer be 0");
}

#[test]
fn an_update_that_leaves_the_range_on_some_pass_is_refused() {
    let adding = |start: i32, last: i32| {
        source().with(f([
            bind_as("n", within(0, 100), start),
            each_i(0, last, [assign("n", name("n") + 1)]),
            ret_nothing(),
        ]))
    };
    // Exactly counted: from 95 the tenth pass would reach 105.
    assert!(check(&adding(95, 9)).is_err());
    // Too many passes to count, so any pass could start from 100.
    assert!(check(&adding(0, 1000)).is_err());
}

#[test]
fn what_cannot_change_in_the_loop_keeps_what_was_known() {
    let kept = f([fix("k", 5), each_i(0, 3, [call("take", "i")]), ret("k")]);
    ok(&taking(9).with(kept.gives(within(5, 5))));
}

fn p() -> Record {
    record("P").field("x", within(0, 9))
}

#[test]
fn a_record_lent_mut_in_the_loop_is_forgotten_after_it() {
    let program = |lower: i32, upper: i32| {
        source()
            .with(p().unrestricted())
            .with(
                function("poke")
                    .passed_as("p", Convention::Mut, "P")
                    .body([assign(name("p").dot("x"), 3), ret_nothing()]),
            )
            .with(
                f([
                    bind("q", name("P").call_named([("x", int(1))])),
                    each_i(0, 2, [call("poke", "q")]),
                    ret(name("q").dot("x")),
                ])
                .gives(within(lower, upper)),
            )
    };
    ok(&program(0, 9));
    assert!(check(&program(1, 1)).is_err(), "q.x may have changed");
}

#[test]
fn a_shared_borrow_is_not_changed_by_the_loop() {
    ok(&source()
        .with(p().unrestricted())
        .with(function("look").passed_as("p", Convention::Ref, "P"))
        .with(
            f([each_i(0, 2, [call("look", "q")]), ret(name("q").dot("x"))])
                .passed_as("q", Convention::Ref, "P")
                .gives(within(0, 9)),
        ));
}

#[test]
fn a_loop_over_a_fixed_sequence_still_consumes_it() {
    let arms = [
        on("Empty").then(unit()),
        on("Token")
            .with("token")
            .then(name("finish").call([name("token")])),
    ];
    ok(&source()
        .with(record("Token").field("number", within(0, 16)))
        .with(union("Element").case("Empty", []).case("Token", ["Token"]))
        .with(
            function("finish")
                .param("token", "Token")
                .body([take("token", "Token", ["number"]), ret_nothing()]),
        )
        .with(
            function("consume")
                .param("value", "Element")
                .body([ret(when_is("value", arms))]),
        )
        .with(
            function("drain")
                .param("values", tuple([name("Element"), name("Element")]))
                .body([
                    for_each("value", "values").run([call("consume", "value")]),
                    ret_nothing(),
                ]),
        ));
}

#[test]
fn a_counted_loop_is_recorded_once_unrolled() {
    let checked = check(&taking(9).with(take_each(0, 3))).unwrap();
    let index = checked
        .functions
        .iter()
        .position(|f| f.name == "f")
        .unwrap();
    assert!(checked.bodies[index].is_some());
}

// A loop whose count is known and small is run pass by pass, so what one pass establishes
// is exactly what the next one sees.

/// The sum of `0 to last`, promised to be `value`.
fn sum(value: i32, largest: i32, last: i32) -> Source {
    let add = assign("s", name("s") + "i");
    total((value, value), ("s", largest), last, [add])
}

#[test]
fn a_counted_loop_proves_an_exact_total() {
    ok(&sum(45, 100, 9));
    assert!(check(&sum(44, 100, 9)).is_err());
}

#[test]
fn a_counter_update_with_a_decided_guard_is_exact() {
    // Eight passes: the guard is decided on every one, so no world is added.
    ok(&total((8, 8), ("n", 100), 7, [saturate()]));
    // Ten passes exceed the limit for a branching body, so only the declared range is known.
    assert!(check(&total((10, 10), ("n", 100), 9, [saturate()])).is_err());
}

#[test]
fn nested_counted_loops_multiply_exactly() {
    let inner = for_range("j", 0, 2).run([assign("s", name("s") + 1)]);
    ok(&total((9, 9), ("s", 100), 2, [inner]));
}

#[test]
fn the_counter_is_the_exact_number_of_each_pass() {
    // Every pass has a different known value, so each is in range or the loop fails.
    ok(&taking(9).with(take_each(3, 5)));
    let too_far = taking(4).with(take_each(3, 5));
    assert!(check(&too_far).is_err(), "the last pass is 5");
}

#[test]
fn a_single_pass_may_consume_an_outer_owner_but_a_second_may_not() {
    ok(&owning(0, &["eat"], &[]));
    refused_as(&owning(1, &["eat"], &[]), SourceCheckError::UseAfterMove);
}

#[test]
fn a_large_or_unknown_count_is_checked_once_instead() {
    // 100 passes is beyond the unroll limit, so the sum cannot be proved exactly.
    assert!(check(&sum(4950, 5000, 99)).is_err());
    // The same total does hold when counted.
    ok(&sum(45, 5000, 9));
    let unknown = f([
        bind_as("s", within(0, 9), 0),
        each_i(0, "n", [assign("s", 1)]),
        ret("s"),
    ]);
    ok(&source().with(unknown.param("n", within(0, 9)).gives(within(0, 9))));
}

#[test]
fn a_skipped_returning_range_keeps_its_linear_cleanup_obligation() {
    let end = || vec![take("token", "Token", ["number"]), ret("number")];
    let program = |lower: i32, after: Vec<S>| {
        let mut body = vec![
            fix("token", name("Token").call_named([("number", int(1))])),
            each_i(1, "n", end()),
        ];
        body.extend(after);
        source()
            .with(record("Token").field("number", within(0, 9)))
            .with(f(body).param("n", within(lower, 100)).gives(within(0, 9)))
    };
    refused_as(&program(0, vec![ret(0)]), SourceCheckError::Unconsumed);
    ok(&program(0, end()));
    ok(&program(1, vec![ret(0)]));
}

#[test]
fn a_skipped_returning_range_must_establish_the_mut_postcondition() {
    let reset = || vec![assign("x", 0), ret_nothing()];
    let program = |after: Vec<S>| {
        let mut body = vec![each_i(1, "n", reset())];
        body.extend(after);
        source().with(
            f(body)
                .param("n", within(0, 100))
                .passed_as("x", Convention::Mut, within(0, 9))
                .leaves("x", 0),
        )
    };
    refused_as(&program(vec![ret_nothing()]), SourceCheckError::Unproved);
    ok(&program(reset()));
}

#[test]
fn returning_range_worlds_keep_their_bound_facts_for_callers() {
    let calling = |caller: &str, value: i32, argument: i128| {
        function(caller)
            .gives(within(value, value))
            .body([ret(name("f").call([int(argument)]))])
    };
    ok(&source()
        .with(
            f([each_i(1, "n", [ret(1)]), ret("n")])
                .param("n", within(0, 100))
                .gives(within(0, 1)),
        )
        .with(calling("skipped", 0, 0))
        .with(calling("entered", 1, 100)));
}

#[test]
fn a_branching_body_unrolls_fewer_passes_so_worlds_stay_bounded() {
    // An undecided condition per pass: 8 passes are counted, 20 fall back to one check.
    for last in [7, 19] {
        let branch = bind("r", pick(name("x").less(5), 1, 2));
        ok(&source().with(f([each_i(0, last, [branch]), ret_nothing()]).param("x", within(0, 9))));
    }
}

#[test]
fn a_body_local_can_be_rebound_on_every_counted_pass() {
    ok(&making_each_pass("eat"));
}
