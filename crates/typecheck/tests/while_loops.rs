//! `while left <comparison> right do body`.
//!
//! The body is checked once, at a head state where everything it could change is forgotten down
//! to its declared domain. After the loop the head state holds again with the condition false.
//! Nothing is inferred: what a pass establishes is lost unless a declared domain says it.
mod support;

use ast::Convention;
use ast_build::{
    E, Function, S, Source, assign, bind_as, fix, for_each, for_range, function, int, name,
    numbers, record, ret, ret_nothing, source, take, tuple, when, while_true, within,
};
use support::check;
use typecheck::SourceCheckError;

fn ok(function: Function) {
    accepted(&source().with(function));
}

fn accepted(source: &Source) {
    let checked = check(source);
    assert!(
        checked.is_ok(),
        "{}\n{:?}",
        source.written().text,
        checked.err()
    );
}

fn refused(function: Function) {
    let source = source().with(function);
    assert!(check(&source).is_err(), "{}", source.written().text);
}

fn refused_as(source: &Source, error: SourceCheckError) {
    assert_eq!(check(source).unwrap_err(), error);
}

/// `f() in lower to upper`
fn f(lower: i32, upper: i32, body: impl Into<Vec<S>>) -> Function {
    function("f").gives(within(lower, upper)).body(body)
}

/// `name in 0 to 10: value`
fn local(name: &str, value: i32) -> S {
    bind_as(name, within(0, 10), value)
}

fn step(name_: &str) -> S {
    assign(name_, name(name_) + 1)
}

/// `while counter < limit do` with `counter :: counter + 1` last
fn count(counter: &str, limit: impl Into<E>, first: impl Into<Vec<S>>) -> S {
    let mut body = first.into();
    body.push(step(counter));
    while_true(name(counter).less(limit)).run(body)
}

#[test]
fn a_counting_loop_checks() {
    ok(f(0, 10, [local("i", 0), count("i", 10, []), ret("i")]));
}

/// After the loop the condition is false and the declared domain holds: `i` is exactly 10 only
/// if the checker knew it, which it does not (nothing is inferred), so the result must allow
/// everything the domain does.
#[test]
fn only_the_declared_domain_and_the_negated_condition_survive() {
    let body = || [local("i", 0), count("i", 10, []), ret("i")];
    // i >= 10 holds after the loop and i is at most 10, so this is exact.
    ok(f(10, 10, body()));
    // Nothing is claimed beyond that.
    refused(f(11, 11, body()));
}

/// The body is checked against the declared domain, not the entry value: the assignment `i + 1`
/// must fit `0 to 10` for every `i` the head allows with `i < 20`.
#[test]
fn a_pass_that_can_leave_the_domain_is_refused() {
    refused(f(0, 10, [local("i", 0), count("i", 20, []), ret("i")]));
}

/// Inside the body the condition holds: `i < 5` makes `i + 1` fit `0 to 5`.
#[test]
fn the_condition_holds_inside_the_body() {
    let below = |limit: i32| {
        f(
            0,
            5,
            [
                bind_as("i", within(0, 5), 0),
                count("i", limit, []),
                ret("i"),
            ],
        )
    };
    ok(below(5));
    refused(below(6));
}

/// A condition that cannot hold at the head cannot hold on entry either (the head spans the
/// entry state), so the loop never runs and the state is the entry state.
#[test]
fn a_loop_that_cannot_start_leaves_the_entry_state() {
    let never = while_true(name("i").greater(10)).run([step("i")]);
    ok(f(3, 3, [local("i", 3), never, ret("i")]));
}

/// A condition that can hold at the head might not hold on entry, but the loop is still
/// analysed, and afterwards only the head state and the failed condition are known.
#[test]
fn a_condition_possible_at_the_head_is_analysed() {
    let falling = while_true(name("i").greater(8)).run([assign("i", name("i") - 1)]);
    ok(f(0, 10, [local("i", 3), falling, ret("i")]));
}

#[test]
fn a_fall_through_conditional_may_sit_in_the_body() {
    ok(f(
        0,
        10,
        [
            local("i", 0),
            local("j", 0),
            count("i", 10, [when(name("i").less(5), [assign("j", "i")])]),
            ret("i"),
        ],
    ));
}

/// Each loop forgets only what its body can change; two loops in a row are two heads.
#[test]
fn loops_in_sequence_each_have_their_own_head() {
    ok(f(
        0,
        10,
        [
            local("i", 0),
            count("i", 10, []),
            local("j", 0),
            count("j", "i", []),
            ret("j"),
        ],
    ));
}

#[test]
fn a_loop_may_sit_in_another_loop() {
    ok(f(
        0,
        10,
        [
            local("i", 0),
            count("i", 10, [local("j", 0), count("j", "i", [])]),
            ret("i"),
        ],
    ));
}

fn token() -> ast_build::Record {
    record("Token").field("number", within(0, 9))
}

/// A `return` inside a loop over a sequence is still an exit that loop cannot hold: it consumes
/// its elements one by one and a return would leave some unconsumed.
#[test]
fn a_return_inside_a_loop_over_a_sequence_is_not_supported() {
    let found = when(name("value").dot("number").equals(5), [ret(5)]);
    let search = f(0, 9, [for_each("value", "values").run([found]), ret(0)])
        .param("values", tuple([name("Token"), name("Token")]));
    refused_as(
        &source().with(token().unrestricted()).with(search),
        SourceCheckError::Unsupported,
    );
}

/// Sixteen loops in a row check: each is one head, never a product of worlds. (Cost per loop
/// does grow, because every head leaves facts and identities behind; about thirty in one
/// function reach the default budget. Collecting what no name refers to is future work.)
#[test]
fn many_loops_in_a_row_check() {
    let mut body = vec![local("i", 0)];
    body.extend((0..16).map(|_| count("i", 10, [])));
    body.push(ret("i"));
    ok(f(0, 10, body));
}

/// Soundness of the modified set: `j` is assigned only inside a conditional in the body, and must
/// still be forgotten at the head. If it kept its entry value 0, `j + 1` would look safe.
#[test]
fn a_local_assigned_in_a_nested_conditional_is_forgotten() {
    refused(f(
        0,
        10,
        [
            local("i", 0),
            local("j", 0),
            count("i", 10, [when(name("i").less(5), [step("j")])]),
            ret("j"),
        ],
    ));
}

/// Precision of the modified set: `limit` is never assigned, so the fact the outer loop gave it
/// (`limit < 10`) survives the inner loop, and the later `limit + 1` still fits.
#[test]
fn a_local_the_loop_cannot_change_keeps_its_facts() {
    ok(f(
        0,
        10,
        [
            local("i", 0),
            local("limit", 0),
            count("limit", 10, [count("i", 10, [])]),
            ret("limit"),
        ],
    ));
}

// A `return` inside a loop ends the path with the returned value.
// The returned value is typed against the function's result, owners are accounted for at the
// return, and the loop's other paths go on as before.

/// `when i = n return i`
fn found() -> S {
    when(name("i").equals("n"), [ret("i")])
}

/// `f(n in 0 to largest) in 0 to upper` counting `i` below `limit`, returning 0 after the loop
fn searching(largest: i32, upper: i32, limit: i32, first: impl Into<Vec<S>>) -> Function {
    f(0, upper, [local("i", 0), count("i", limit, first), ret(0)]).param("n", within(0, largest))
}

#[test]
fn a_guard_that_returns_may_sit_in_a_while_body() {
    ok(searching(9, 9, 10, [found()]));
}

/// The returned value is checked against the function's result, not the loop's unit.
#[test]
fn a_returned_value_outside_the_result_is_refused() {
    refused(searching(9, 4, 10, [found()]));
}

/// Where the guard holds, `i` equals `n`, so the value returned is within `n`'s domain.
#[test]
fn the_guard_holds_inside_the_returning_block_of_a_loop() {
    ok(searching(4, 4, 10, [found()]));
}

/// Only the returning path ends: the others reach the back edge, where the body must still
/// keep the head's domains.
#[test]
fn the_paths_that_do_not_return_still_obey_the_loop() {
    refused(searching(9, 9, 20, [found()]));
}

#[test]
fn a_return_may_follow_other_statements_in_the_loop() {
    ok(searching(
        9,
        9,
        10,
        [
            bind_as("j", within(0, 10), "i"),
            when(name("j").equals("n"), [ret("j")]),
        ],
    ));
}

#[test]
fn a_plain_return_ends_a_loop_body() {
    let first = while_true(name("i").less(10)).run([ret("i")]);
    ok(f(0, 9, [local("i", 0), first, ret(0)]).param("n", within(0, 9)));
}

#[test]
fn a_return_in_a_possible_while_loop_does_not_hide_the_skipped_path() {
    let program = |flag: (i32, i32), invariant: Option<E>, after: i32| {
        let entered = while_true(name("flag").equals(1))
            .holding(invariant)
            .run([ret(0)]);
        f(0, 0, [entered, ret(after)]).param("flag", within(flag.0, flag.1))
    };
    refused_as(
        &source().with(program((0, 1), None, 1)),
        SourceCheckError::Type,
    );
    ok(program((0, 1), None, 0));
    ok(program((1, 1), None, 1));
    refused(program((0, 0), None, 1));
    let invariant = || Some(name("flag").at_least(0));
    refused(program((0, 1), invariant(), 1));
    ok(program((0, 1), invariant(), 0));
}

#[test]
fn a_range_loop_may_return() {
    let search = |upper: i32| {
        let found = when(name("k").equals("n"), [ret("k")]);
        f(0, upper, [for_range("k", 0, 9).run([found]), ret(0)]).param("n", within(0, 9))
    };
    ok(search(9));
    refused(search(3));
}

#[test]
fn a_return_inside_nested_loops_ends_the_whole_path() {
    let inner = count("j", 10, [when(name("j").equals("n"), [ret("j")])]);
    ok(searching(9, 9, 10, [local("j", 0), inner]));
}

/// Each returning test in a loop body is one more path, not a doubling.
#[test]
fn several_returns_in_one_body_check() {
    let at = |value: i32| when(name("i").equals(value), [ret(value)]);
    ok(searching(9, 9, 10, [at(1), at(2), at(3), found()]));
}

fn make_token(name_: &str) -> S {
    fix(name_, name("Token").call_named([("number", int(1))]))
}

/// A token made before a counting loop that may return at `i = n`, and taken after it.
fn holding_token(returning: impl Into<Vec<S>>) -> Source {
    let search = f(
        0,
        9,
        [
            make_token("t"),
            local("i", 0),
            count("i", 10, [when(name("i").equals("n"), returning)]),
            take("t", "Token", ["number"]),
            ret("number"),
        ],
    );
    source().with(token()).with(search.param("n", within(0, 9)))
}

/// A return accounts for every live owner at that point, on its own path. Returning from the
/// loop with `t` still unconsumed is refused...
#[test]
fn a_return_in_a_loop_must_end_the_owners_live_there() {
    refused_as(&holding_token([ret(1)]), SourceCheckError::Unconsumed);
}

/// ...while ending `t` on the returning path alone is fine: the paths that go on keep it, and the
/// code after the loop consumes it.
#[test]
fn ending_the_owner_on_the_returning_path_alone_is_accepted() {
    accepted(&holding_token([
        take("t", "Token", ["number"]),
        ret("number"),
    ]));
}

#[test]
fn a_skipped_returning_while_keeps_its_linear_cleanup_obligation() {
    let end = || vec![take("token", "Token", ["number"]), ret("number")];
    let program = |lower: i32, after: Vec<S>| {
        let mut body = vec![
            make_token("token"),
            while_true(name("flag").equals(1)).run(end()),
        ];
        body.extend(after);
        source()
            .with(token())
            .with(f(0, 9, body).param("flag", within(lower, 1)))
    };
    refused_as(&program(0, vec![ret(0)]), SourceCheckError::Unconsumed);
    accepted(&program(0, end()));
    accepted(&program(1, vec![ret(0)]));
}

#[test]
fn a_skipped_returning_while_must_establish_the_mut_postcondition() {
    let reset = || vec![assign("x", 0), ret_nothing()];
    let program = |after: Vec<S>| {
        let mut body = vec![while_true(name("flag").greater(0)).run(reset())];
        body.extend(after);
        source().with(
            function("f")
                .param("flag", within(0, 1))
                .passed_as("x", Convention::Mut, within(0, 9))
                .leaves("x", 0)
                .body(body),
        )
    };
    refused_as(&program(vec![ret_nothing()]), SourceCheckError::Unproved);
    accepted(&program(reset()));
}

#[test]
fn returning_while_worlds_keep_their_condition_facts_for_callers() {
    let calling = |caller: &str, value: i32| {
        function(caller)
            .gives(within(value, value))
            .body([ret(name("f").call([int(value.into())]))])
    };
    let entered = while_true(name("flag").greater(0)).run([ret(1)]);
    accepted(
        &source()
            .with(f(0, 1, [entered, ret("flag")]).param("flag", within(0, 1)))
            .with(calling("skipped", 0))
            .with(calling("entered", 1)),
    );
    let two = |condition: E, after: E| {
        f(0, 0, [while_true(condition).run([ret(0)]), ret(after)])
            .param("a", within(0, 1))
            .param("b", within(0, 1))
    };
    let (a, b) = (|| name("a").greater(0), || name("b").greater(0));
    ok(two(a().or(b()), name("a") + "b"));
    refused(two(a().and(b()), int(1)));
}

/// An `#unrestricted` domain compares as the number it holds, on either side of the condition,
/// as it does in a `when`.
#[test]
fn an_unrestricted_domain_compares_as_its_number_in_the_condition() {
    let small = |f: Function| {
        accepted(
            &source()
                .with(numbers("Small", 0, 9).unrestricted())
                .with(f.param("n", "Small")),
        );
    };
    small(f(
        0,
        9,
        [
            bind_as("i", within(0, 9), 0),
            count("i", "n", []),
            name("i").into(),
        ],
    ));
    small(f(
        0,
        0,
        [
            bind_as("v", "Small", "n"),
            while_true(name("v").greater(0)).run([assign("v", name("v") - 1)]),
            name("v").into(),
        ],
    ));
}
