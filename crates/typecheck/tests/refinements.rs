//! Refinement clauses beyond implicit comparisons: `and in L to U`.
mod support;

use ast::BinaryOperator::Greater;
use ast_build::{Source, Ty, bind_as, function, ret, source, within};
use support::check;
use typecheck::SourceCheckError;

fn byte() -> Ty {
    within(0, 255)
}

/// A local of type `ty` holding `value`.
fn holding(ty: Ty, value: i32) -> Source {
    source().with(
        function("f")
            .gives(byte())
            .body([bind_as("y", ty, value), ret("y")]),
    )
}

#[test]
fn implicit_domain_refinement_accepts_an_interior_value() {
    check(&holding(byte().also_within(100, 200), 155)).expect("155 lies inside 100 to 200");
}

#[test]
fn implicit_domain_refinement_rejects_an_exterior_value() {
    assert_eq!(
        check(&holding(byte().also_within(100, 200), 55)),
        Err(SourceCheckError::Unproved),
    );
}

#[test]
fn implicit_domain_refinement_is_conjunctive_with_earlier_clauses() {
    let both = || byte().that_is(Greater, 10).also_within(100, 200);
    // The base domain admits 5, but the `and in` clause excludes it.
    assert_eq!(check(&holding(both(), 5)), Err(SourceCheckError::Unproved),);
    check(&holding(both(), 155)).expect("155 satisfies every clause");
}
