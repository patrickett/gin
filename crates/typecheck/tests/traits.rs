//! A trait is a `has` block of methods with no fields; `Type has Trait` adds its methods.
mod support;

use ast_build::{
    E, Function, Record, Source, bind_as, domain_of, function, name, numbers, record, ret, source,
    within,
};
use support::check;
use typecheck::{AggregateKind, InfixOperator, SourceCheckError, SourceType};

fn of_two(name_: &str, value: E) -> Function {
    function(name_).bare("self").param("rhs", "Self").body([
        bind_as("a", domain_of("Self"), "self"),
        bind_as("b", domain_of("Self"), "rhs"),
        ret(value),
    ])
}

fn add() -> Function {
    of_two("add", name("a") + "b")
}

fn numeric() -> Record {
    record("Numeric")
        .method(add().infix("+"))
        .method(of_two("multiply", name("a") * "b").infix("*"))
}

fn closing(name: &str) -> Function {
    function(name).bare("self")
}

/// `name is in 0 to upper`, providing the trait and closing itself.
fn provider(source: Source, name: &str, upper: i32, trait_name: &str) -> Source {
    source
        .with(numbers(name, 0, upper))
        .with(record(name).provides(trait_name).method(closing("close")))
}

fn program() -> Source {
    provider(source().with(numeric()), "Count", 9, "Numeric")
}

fn total(upper: i32, value: E) -> Function {
    function("total")
        .param("a", "Count")
        .param("b", "Count")
        .gives(within(0, upper))
        .body([ret(value)])
}

fn range(lower: i64, upper: i64) -> SourceType {
    SourceType::Integer {
        lower: lower.into(),
        upper: upper.into(),
    }
}

#[test]
fn a_trait_is_not_a_type_and_its_defaults_become_methods_of_the_provider() {
    let checked = check(&program()).unwrap();
    let kinds: Vec<_> = checked
        .aggregates
        .iter()
        .map(|a| (a.name.as_str(), a.kind))
        .collect();
    assert_eq!(kinds, [("Count", AggregateKind::Domain)]);
    let named = |name: &str| checked.functions.iter().find(|f| f.name == name).unwrap();
    assert_eq!(named("Count.add").infix, Some(InfixOperator::Add));
    assert_eq!(named("Count.multiply").infix, Some(InfixOperator::Multiply));
    assert!(checked.functions.iter().any(|f| f.name == "Count.close"));
}

#[test]
fn a_default_result_is_inferred_from_the_provider() {
    let checked = check(&provider(program(), "Wide", 99, "Numeric")).unwrap();
    let result = |name: &str| {
        checked
            .functions
            .iter()
            .find(|f| f.name == name)
            .unwrap()
            .result
    };
    assert_eq!(result("Count.add"), range(0, 18));
    assert_eq!(result("Count.multiply"), range(0, 81));
    assert_eq!(result("Wide.add"), range(0, 198));
}

#[test]
fn operators_use_the_provided_methods() {
    let with = |function| check(&program().with(function));
    assert!(with(total(18, name("a") + "b")).is_ok());
    assert!(with(total(81, name("a") * "b")).is_ok());
    assert!(with(total(17, name("a") + "b")).is_err());
    let twice = function("total")
        .param("a", "Count")
        .gives(within(0, 18))
        .body([ret(name("a") + "a")]);
    assert_eq!(with(twice), Err(SourceCheckError::UseAfterMove));
}

#[test]
fn a_type_may_write_a_method_instead_of_taking_the_default() {
    let written = record("Count")
        .provides("Numeric")
        .method(closing("close"))
        .method(add().gives(within(0, 18)));
    let source = source()
        .with(numeric())
        .with(numbers("Count", 0, 9))
        .with(written)
        .with(total(18, name("a") + "b"));
    let checked = check(&source).unwrap();
    let adds: Vec<_> = checked
        .functions
        .iter()
        .filter(|f| f.name == "Count.add")
        .collect();
    assert_eq!(adds.len(), 1, "written once, not also provided");
    // The override keeps the operator the trait attaches to `add`.
    assert_eq!(adds[0].infix, Some(InfixOperator::Add));
}

#[test]
fn a_required_method_without_a_default_must_be_written() {
    let closes = || source().with(record("Closes").method(closing("close").required()));
    let missing = closes()
        .with(numbers("Count", 0, 9))
        .with(record("Count").provides("Closes"));
    assert_eq!(check(&missing), Err(SourceCheckError::MissingBody));
    check(&provider(closes(), "Count", 9, "Closes")).unwrap();
}

#[test]
fn a_trait_may_supply_the_terminal_method() {
    let source = source()
        .with(record("Closes").method(closing("close")))
        .with(numbers("Count", 0, 9))
        .with(record("Count").provides("Closes"));
    check(&source).unwrap();
}

#[test]
fn unknown_traits_and_traits_used_as_types_are_rejected() {
    let unknown = provider(source(), "Count", 9, "Missing");
    assert_eq!(check(&unknown), Err(SourceCheckError::UnknownName));
    let as_type = source()
        .with(numeric())
        .with(function("f").param("x", "Numeric"));
    assert!(check(&as_type).is_err());
}

#[test]
fn two_traits_may_not_provide_the_same_method() {
    let source = source()
        .with(record("A").method(closing("one")))
        .with(record("B").method(closing("one")))
        .with(numbers("Count", 0, 9))
        .with(record("Count").provides("A").provides("B"));
    assert_eq!(check(&source), Err(SourceCheckError::Duplicate));
}

#[test]
fn a_trait_cannot_be_marked_unrestricted() {
    let closes = record("Closes").method(closing("close")).unrestricted();
    assert_eq!(
        check(&source().with(closes)),
        Err(SourceCheckError::UnrestrictedTarget)
    );
}
