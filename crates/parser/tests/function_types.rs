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

fn unnamed(source: &str) -> Vec<bool> {
    let Expr::FunctionType { parameters, .. } = cast_target(source) else {
        panic!("not a function type: {source}");
    };
    let empty = |p: &ast::Spanned<ast::Parameter>| p.value.name.value.is_empty();
    parameters.value.iter().map(empty).collect()
}

#[test]
fn a_parameter_may_leave_out_its_name() {
    assert_eq!(unnamed("f: code as (Word) Word\n"), [true]);
    assert_eq!(unnamed("f: code as (a) r\n"), [true]);
    assert_eq!(unnamed("f: code as (a, Word) r\n"), [true, true]);
    assert_eq!(
        unnamed("f: code as (ref [Byte; 4], length Word) Word\n"),
        [true, false]
    );
    assert_eq!(unnamed("f: code as (Box(a)) r\n"), [true]);
    assert_eq!(unnamed("f: code as ((a) r) r\n"), [true]);
}

#[test]
fn a_function_type_is_written_where_a_type_is() {
    for source in [
        "make(a, r, x a) (a) r: x\n",
        "make(a, r, body (a) r) r: x\n",
        "make() (Word) Word: x\n",
    ] {
        parser::parse_strict(source).unwrap_or_else(|d| panic!("{source}: {d:?}"));
    }
}

#[test]
fn function_types_nest_only_so_deep() {
    let source = format!(
        "f: code as {}Word{}\n",
        "(".repeat(5000),
        ") r".repeat(5000)
    );
    assert!(parser::parse_strict(&source).is_err());
}
