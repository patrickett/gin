//! `value is Pattern` as a statement takes the value apart; `module use Names` takes names from
//! a module. An `is` test is only a condition, so a statement `is` always takes apart.

use ast::{DestructurePattern, Expr, Item, SourceFile, Statement};

fn statements(source: &str) -> Vec<Statement> {
    let file = parser::parse_strict(source).unwrap_or_else(|error| panic!("{source}: {error:?}"));
    let Item::Binding(binding) = &file.items.last().expect("an item").value else {
        panic!("{source}");
    };
    let Expr::Block(block) = &binding.value.as_ref().expect("a body").expression.value else {
        panic!("{source}");
    };
    block
        .statements
        .iter()
        .map(|statement| statement.value.clone())
        .collect()
}

fn kinds(source: &str) -> Vec<&'static str> {
    statements(source)
        .iter()
        .map(|statement| match statement {
            Statement::Destructure(destructure) => match destructure.pattern.value {
                DestructurePattern::Case(_) => "case",
                DestructurePattern::Fields(_) => "fields",
                DestructurePattern::Ends(_) => "ends",
            },
            Statement::Expression(expression) if matches!(expression.value, Expr::IsTest(_)) => {
                "test"
            }
            _ => "other",
        })
        .collect()
}

#[test]
fn a_value_is_taken_apart_by_its_case_its_fields_or_its_ends() {
    assert_eq!(
        kinds(
            "main:\n    p is Pair(a, b)\n    slot is .Full(v)\n    p is (a, b)\n    domain of Byte is lower to _upper\n    a\n"
        ),
        ["case", "case", "fields", "ends", "other"]
    );
}

#[test]
fn a_pattern_that_takes_fields_takes_the_value_apart_on_the_last_line_too() {
    assert_eq!(kinds("end(self):\n    self is Token(n)\n"), ["case"]);
    assert_eq!(kinds("end(self):\n    self is (n)\n"), ["fields"]);
}

#[test]
fn a_case_without_fields_takes_the_value_apart_on_any_line() {
    assert_eq!(kinds("end(slot):\n    slot is Empty\n"), ["case"]);
    assert_eq!(kinds("end(slot):\n    slot is .Empty\n"), ["case"]);
    assert_eq!(
        kinds("end(slot):\n    slot is Empty\n    0\n"),
        ["case", "other"]
    );
}

#[test]
fn a_test_in_a_condition_is_not_taken_apart() {
    assert_eq!(
        kinds("main:\n    when slot is Full(v) then v\n    0\n")[0],
        "other"
    );
    assert_eq!(
        kinds("main:\n    ok: slot is Full(v)\n    ok\n")[0],
        "other"
    );
}

#[test]
fn a_module_gives_its_names_with_use_with_or_without_parentheses() {
    for source in [
        "app.shapes use Point, Small\n",
        "app.shapes use (Point, Small)\n",
        "app.shapes use Spot: Point, Small\n",
    ] {
        let file: SourceFile =
            parser::parse_strict(source).unwrap_or_else(|error| panic!("{source}: {error:?}"));
        let Item::Destructure(destructure) = &file.items[0].value else {
            panic!("{source}");
        };
        assert!(
            matches!(destructure.pattern.value, DestructurePattern::Fields(_)),
            "{source}"
        );
        let path = destructure.path().expect("a module path");
        assert_eq!(path.len(), 2, "{source}");
    }
}

#[test]
fn a_value_is_not_taken_apart_with_use_nor_a_module_with_is() {
    for source in [
        "main:\n    p use Pair(a, b)\n    a\n",
        "app.shapes is Point, Small\n",
        "Point, Small := app.shapes\n",
        "app.shapes =: Point\n",
    ] {
        let output = parser::parse(source).unwrap();
        assert!(output.has_errors(), "{source}");
    }
}

#[test]
fn a_module_is_used_only_at_the_top_of_a_file() {
    for source in [
        "main:\n    core.memory use Region\n    0\n",
        "main:\n    p use Pair(a, b)\n    a\n",
        "f(c Flag):\n    when c is 1 then\n        core.memory use Region\n    0\n",
    ] {
        let errors = parser::parse_strict(source).unwrap_err();
        assert!(
            errors[0].message.contains("at the top of a file")
                && errors[0].message.contains("`is`"),
            "{source}: {errors:?}"
        );
    }
    parser::parse_strict("core.memory use Region\nmain:\n    0\n").unwrap();
}
