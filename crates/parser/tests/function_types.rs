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

#[test]
fn a_parameter_is_named_and_typed() {
    for source in [
        "f: code as (Word) Word\n",
        "f: code as (a) r\n",
        "f: code as (ref [Byte; 4]) Word\n",
        "make(a, r, body (a) r) r: x\n",
        "apply(f(Num) Num) Num: 1\n",
    ] {
        assert!(parser::parse_strict(source).is_err(), "{source}");
    }
}

#[test]
fn a_function_type_is_written_where_a_type_is() {
    for source in [
        "make(a, r, x a) (value a) r: x\n",
        "make(a, r, body(value a) r) r: x\n",
        "make() (word Word) Word: x\n",
    ] {
        parser::parse_strict(source).unwrap_or_else(|d| panic!("{source}: {d:?}"));
    }
}

#[test]
fn function_types_nest_only_so_deep() {
    let source = format!(
        "f: code as {}Word{}\n",
        "(a ".repeat(5000),
        ") r".repeat(5000)
    );
    assert!(parser::parse_strict(&source).is_err());
}

fn parameter_count(source: &str) -> Option<usize> {
    let file = parser::parse_strict(source).unwrap_or_else(|d| panic!("{source}: {d:?}"));
    let Some(Item::Binding(binding)) = file.items.last().map(|item| &item.value) else {
        panic!("no binding in {source}");
    };
    binding.parameters.as_ref().map(|list| list.value.len())
}

#[test]
fn a_space_before_a_function_type_declares_the_same_function() {
    for head in ["g(x Num) Num", "g (x Num) Num"] {
        assert_eq!(parameter_count(&format!("{head}: x\n")), Some(1), "{head}");
    }
}

#[test]
fn a_space_before_anything_else_gives_the_type() {
    assert_eq!(parameter_count("spaced (left, right): value\n"), None);
    assert_eq!(parameter_count("size (Num): value\n"), None);
}
