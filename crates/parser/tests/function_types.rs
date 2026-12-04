//! `(file Word, length Word) Word` after `as`: the type of a function, its parameters written as
//! a function declares them.
use ast::{Expr, Item};

fn cast_target(source: &str) -> Expr {
    let file = parser::parse_strict(source).unwrap_or_else(|d| panic!("{source}: {d:?}"));
    let Some(Item::Binding(binding)) = file.items.last().map(|item| &item.value) else {
        panic!("no binding in {source}");
    };
    let value = &binding.value.as_ref().expect("a value").expression.value;
    let Expr::Cast { target, .. } = value else {
        panic!("not a cast: {value:?}");
    };
    target.value.clone()
}

#[test]
fn parameters_and_a_result() {
    let Expr::FunctionType { parameters, result } =
        cast_target("write: code as (file Word, length Word) Word\n")
    else {
        panic!("not a function type");
    };
    let names: Vec<_> = parameters
        .value
        .iter()
        .map(|parameter| parameter.value.name.value.as_str())
        .collect();
    assert_eq!(names, ["file", "length"]);
    assert!(result.is_some());
}

#[test]
fn no_result_and_no_parameters() {
    let Expr::FunctionType { parameters, result } = cast_target("exit: code as (status Word)\n")
    else {
        panic!("not a function type");
    };
    assert_eq!(parameters.value.len(), 1);
    assert!(result.is_none());
    let Expr::FunctionType { parameters, .. } = cast_target("tick: code as () Word\n") else {
        panic!("not a function type");
    };
    assert!(parameters.value.is_empty());
}

#[test]
fn an_expression_in_parentheses_is_still_one() {
    assert!(matches!(
        cast_target("size: value as (Word)\n"),
        Expr::Group(_)
    ));
}
