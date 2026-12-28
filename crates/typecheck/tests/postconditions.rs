//! `where place :: value`: what a call does to the places it is lent `mut`, proved where the
//! function returns and used by callers instead of forgetting the place.
mod support;

use ast::Convention;
use ast_build::{
    E, Function, S, Source, Ty, assign, bind, bind_as, for_range, function, int, name, pick,
    record, ret, ret_nothing, source, within,
};
use support::check;
use typecheck::{Limits, SourceCheckError, check_module_files};

fn digit() -> Ty {
    within(0, 9)
}

/// `name(x mut in 0 to 9)`
fn changing(name: &str) -> Function {
    function(name).passed_as("x", Convention::Mut, digit())
}

/// One that writes `value` into `x` and returns.
fn writing(name: &str, value: impl Into<E>) -> Function {
    changing(name).body([assign("x", value), ret_nothing()])
}

fn reset() -> Function {
    writing("reset", 0).leaves("x", 0)
}

/// `f() in lower to upper`
fn f(lower: i32, upper: i32, body: impl Into<Vec<S>>) -> Function {
    function("f").gives(within(lower, upper)).body(body)
}

fn call<const N: usize>(function: &str, arguments: [&str; N]) -> S {
    name(function).call(arguments.map(name)).into()
}

fn ok(source: &Source) {
    check(source).unwrap();
}

fn refused(source: &Source, error: SourceCheckError) {
    assert_eq!(check(source), Err(error));
}

fn unproved(function: Function) {
    refused(&source().with(function), SourceCheckError::Unproved);
}

#[test]
fn a_caller_knows_what_a_call_left_in_the_place_it_lent() {
    let calling = |reset| {
        source().with(reset).with(
            f(
                0,
                0,
                [bind_as("n", digit(), "a"), call("reset", ["n"]), ret("n")],
            )
            .param("a", digit()),
        )
    };
    ok(&calling(reset()));
    // The control: without the clause the call is forgotten and the same program is refused.
    refused(&calling(writing("reset", 0)), SourceCheckError::Type);
}

#[test]
fn a_body_that_does_not_establish_its_clause_is_refused() {
    unproved(writing("reset", 1).leaves("x", 0));
    unproved(changing("reset").leaves("x", 0));
}

/// `when x < 9 then x + by else x`
fn saturating(by: i32) -> E {
    pick(name("x").less(9), name("x") + by, "x")
}

fn inc() -> Function {
    writing("inc", saturating(1)).leaves("x", saturating(1))
}

#[test]
fn a_clause_may_say_how_the_new_value_follows_from_the_old() {
    let known = |start: i32, end: i32| {
        source().with(inc()).with(f(
            end,
            end,
            [bind_as("n", digit(), start), call("inc", ["n"]), ret("n")],
        ))
    };
    ok(&known(4, 5));
    refused(&known(4, 4), SourceCheckError::Type);
    // At the top of the range it saturates, which the caller also knows.
    ok(&known(9, 9));
}

#[test]
fn an_unknown_start_is_known_by_its_difference() {
    // Whatever `a` is, a call that adds one leaves `n` one above it (when it was below 9).
    let body = [
        bind_as("n", digit(), "a"),
        call("inc", ["n"]),
        ret(name("n") - "a"),
    ];
    ok(&source()
        .with(inc())
        .with(f(1, 1, body).param("a", within(0, 8))));
}

#[test]
fn what_is_not_provably_that_value_is_refused() {
    // A product is a relational definition too: the same product written again is the same number,
    // so keeping this promise is proved. A different product is refused.
    let times = |factor: i32| writing("same", name("x") * factor).leaves("x", name("x") * 1);
    ok(&source().with(times(1)));
    unproved(times(0));
    unproved(writing("inc", saturating(1)).leaves("x", saturating(2)));
    // Adding a number that is not a constant is now tracked by its definition
    // The promise is kept. A different one is still refused.
    let below_six = |by: E| pick(name("x").less(6), name("x") + by, "x");
    let add = |by: E| {
        writing("add", below_six(by))
            .param("by", within(0, 3))
            .leaves("x", below_six(name("by")))
    };
    ok(&source().with(add(name("by"))));
    unproved(add(int(1)));
}

#[test]
fn a_place_the_body_never_writes_is_unchanged_after_the_call() {
    let set = function("set")
        .passed_as("x", Convention::Mut, digit())
        .passed_as("y", Convention::Mut, digit())
        .body([assign("y", 0), ret_nothing()]);
    let returning = |kept: &str, value: i32| {
        source().with(set.clone()).with(f(
            value,
            value,
            [
                bind_as("a", digit(), 4),
                bind_as("b", digit(), 5),
                call("set", ["a", "b"]),
                ret(kept),
            ],
        ))
    };
    ok(&returning("a", 4));
    // The place it does write, with no clause, is forgotten.
    refused(&returning("b", 0), SourceCheckError::Type);
}

#[test]
fn record_fields_have_their_own_clauses_and_frame() {
    let p = |field: &str| name("p").dot(field);
    let returning = |field: &str, value: i32| {
        source()
            .with(
                record("P")
                    .field("x", digit())
                    .field("y", digit())
                    .unrestricted(),
            )
            .with(
                function("step")
                    .passed_as("p", Convention::Mut, "P")
                    .leaves(p("x"), p("y"))
                    .body([assign(p("x"), p("y")), ret_nothing()]),
            )
            .with(f(
                value,
                value,
                [
                    bind("q", name("P").call_named([("x", int(1)), ("y", int(5))])),
                    call("step", ["q"]),
                    ret(name("q").dot(field)),
                ],
            ))
    };
    ok(&returning("x", 5));
    // The field the function does not mention is unchanged.
    ok(&returning("y", 5));
    refused(&returning("x", 1), SourceCheckError::Type);
}

#[test]
fn a_clause_names_a_mut_parameter_and_nothing_else() {
    refused(
        &source().with(function("f").param("x", digit()).leaves("x", 0)),
        SourceCheckError::Immutable,
    );
    refused(
        &source().with(changing("f").leaves("y", 0)),
        SourceCheckError::UnknownName,
    );
    refused(
        &source().with(writing("f", 0).leaves("x", 0).leaves("x", 1)),
        SourceCheckError::Malformed,
    );
}

#[test]
fn a_clause_may_read_the_other_parameters() {
    let copy = function("copy")
        .passed_as("dest", Convention::Mut, digit())
        .param("src", digit())
        .leaves("dest", "src")
        .body([assign("dest", "src"), ret_nothing()]);
    let body = [
        bind_as("n", digit(), 3),
        call("copy", ["n", "a"]),
        ret(name("n") - "a"),
    ];
    ok(&source().with(copy).with(f(0, 0, body).param("a", digit())));
}

#[test]
fn a_contract_is_taken_through_a_loop_and_a_second_call() {
    let body = [
        bind_as("n", digit(), 5),
        for_range("i", 1, "count").run([call("reset", ["n"])]),
        call("reset", ["n"]),
        ret("n"),
    ];
    ok(&source()
        .with(reset())
        .with(f(0, 0, body).param("count", within(0, 12))));
}

#[test]
fn a_contract_reaches_callers_in_other_files() {
    let files: Vec<_> = [
        "reset(x mut in 0 to 9) where x :: 0:\n  x :: 0\n  return\n",
        "app.first use reset\n\nf(a in 0 to 9) in 0 to 0:\n  n in 0 to 9: a\n  reset(n)\n  return n\n",
    ]
    .iter()
    .enumerate()
    .map(|(index, text)| ast::SourceFile {
        name: Some(["first", "second"][index].to_owned()),
        ..parser::parse_strict_file(text, index as u32).unwrap()
    })
    .collect();
    let module = check_module_files("app", &files, &[], Limits::default());
    assert!(module.is_ok(), "{:?}", module.err());
}

#[test]
fn a_local_binding_cannot_carry_a_contract() {
    let local = writing("g", 0).leaves("x", 0);
    refused(
        &source().with(function("f").body([local.into(), ret_nothing()])),
        SourceCheckError::Unsupported,
    );
}
