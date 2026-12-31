//! The last expression of a function's body is its result; `return` is for leaving early.
mod support;

use ast_build::{Function, bind, function, name, ret, ret_nothing, source, when, within};
use support::check;
use typecheck::{CheckedSourceBodyKind, CheckedSourceFile};

fn returned_kind(checked: &CheckedSourceFile, name: &str) -> CheckedSourceBodyKind {
    let index = checked
        .functions
        .iter()
        .position(|f| f.name == name)
        .unwrap();
    let body = checked.bodies[index].clone().expect("recorded");
    let CheckedSourceBodyKind::Block { result, .. } = body.expressions[body.root as usize].kind
    else {
        panic!("block body");
    };
    let CheckedSourceBodyKind::Return { value } = body.expressions[result as usize].kind else {
        panic!("the tail is recorded as the result");
    };
    body.expressions[value as usize].kind.clone()
}

/// `name(n in 0 to 100) in 0 to upper`
fn of_hundred(name: &str, upper: i32) -> Function {
    function(name)
        .param("n", within(0, 100))
        .gives(within(0, upper))
}

#[test]
fn a_local_then_its_name_is_the_result() {
    let double =
        of_hundred("double", 200).body([bind("twice", name("n") + "n"), name("twice").into()]);
    let checked = check(&source().with(double)).unwrap();
    assert!(matches!(
        returned_kind(&checked, "double"),
        CheckedSourceBodyKind::Binary { .. }
    ));
}

#[test]
fn a_guard_that_returns_precedes_the_tail() {
    let pick = of_hundred("pick", 200).body([
        when(name("n").less(50), [ret("n")]),
        (name("n") + 100).into(),
    ]);
    check(&source().with(pick)).unwrap();
}

#[test]
fn a_tail_outside_the_declared_result_is_rejected() {
    // 100 + 100 does not fit in 0 to 150.
    let over = of_hundred("over", 150).body([(name("n") + 100).into()]);
    assert!(check(&source().with(over)).is_err());
}

#[test]
fn a_unit_function_may_end_in_a_unit_expression() {
    check(
        &source()
            .with(function("noop").body([ret_nothing()]))
            .with(function("wrapper").body([name("noop").call([]).into()])),
    )
    .unwrap();
}
