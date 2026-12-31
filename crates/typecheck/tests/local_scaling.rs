//! A body's locals are found by name, not by searching all of them: a long body with an arm per
//! local checks within the budget a short one leaves room for.
mod support;

use ast_build::{S, Source, bind, function, name, ret, source, when, within};
use support::check;

/// `count` locals, then an arm for each that returns it.
fn arms(count: i32) -> Source {
    let local = |at: i32| format!("a{at}");
    let mut body: Vec<S> = (0..count).map(|at| bind(&local(at), "x")).collect();
    body.extend((0..count).map(|at| when(name("x").greater(at % 9), [ret(local(at).as_str())])));
    body.push(name("x").into());
    source().with(
        function("f")
            .param("x", within(0, 9))
            .gives(within(0, 9))
            .body(body),
    )
}

#[test]
fn a_body_of_many_locals_and_arms_checks() {
    let checked = check(&arms(256));
    assert!(checked.is_ok(), "{:?}", checked.err());
}
