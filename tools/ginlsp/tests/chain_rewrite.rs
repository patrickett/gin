//! Rewriting nested `when ... else when ...` conditionals into a `when` chain.

use ast::{Expr, Item, Statement};
use ginlsp::actions::nested_when_to_chain;

fn apply(text: &str, needle: &str) -> Option<String> {
    let offset = text
        .find(needle)
        .unwrap_or_else(|| panic!("{needle:?} not in {text:?}"));
    let (start, end, new_text) = nested_when_to_chain(text, offset)?;
    let mut edited = text.to_owned();
    edited.replace_range(start..end, &new_text);
    Some(edited)
}

/// The conditions, values and fallback of the chain that is the last line of the first function.
fn chain_parts(text: &str) -> (Vec<(String, String)>, String) {
    let file = parser::parse_strict(text).unwrap_or_else(|e| panic!("{e:?}\n{text}"));
    let Item::Binding(binding) = &file.items[0].value else {
        panic!("function")
    };
    let mut value = &binding.value.as_ref().unwrap().expression;
    if let Expr::Block(block) = &value.value {
        value = match &block.statements.last().unwrap().value {
            Statement::Return(ret) => ret.value.as_ref().unwrap(),
            Statement::Expression(expression) => expression,
            other => panic!("{other:?}"),
        };
    }
    let Expr::Chain(chain) = &value.value else {
        panic!("chain, found {:?}", value.value)
    };
    let source = |id| file.span_table.get(id).extract(text).to_owned();
    let arms = chain
        .arms
        .iter()
        .map(|arm| {
            (
                source(arm.value.condition.span_id),
                source(arm.value.value.span_id),
            )
        })
        .collect();
    (arms, source(chain.otherwise.span_id))
}

fn pairs(arms: &[(&str, &str)]) -> Vec<(String, String)> {
    arms.iter()
        .map(|(c, v)| ((*c).to_owned(), (*v).to_owned()))
        .collect()
}

#[test]
fn an_inline_else_when_becomes_a_chain_with_the_else_under_the_last_then() {
    let text = "c(x in 0 to 9) in 0 to 9: when x < 2 then 0 else when x < 5 then 1 else x\n";
    let edited = apply(text, "when").unwrap();
    assert_eq!(
        edited,
        "c(x in 0 to 9) in 0 to 9: when\n    x < 2 then 0\n    x < 5 then 1\n          else x\n"
    );
    let (arms, otherwise) = chain_parts(&edited);
    assert_eq!(arms, pairs(&[("x < 2", "0"), ("x < 5", "1")]));
    assert_eq!(otherwise, "x");
}

#[test]
fn every_level_of_the_nesting_becomes_an_arm_indented_from_its_line() {
    let text = "c(x in 0 to 9) in 0 to 9:\n    y: x\n    return when y < 2 then 0 else when y < 5 then 1 else when y = 7 then 2 else y\n";
    let edited = apply(text, "when").unwrap();
    assert_eq!(
        edited,
        "c(x in 0 to 9) in 0 to 9:\n    y: x\n    return when\n        y < 2 then 0\n        y < 5 then 1\n        y = 7 then 2\n              else y\n"
    );
    assert_eq!(
        chain_parts(&edited).0,
        pairs(&[("y < 2", "0"), ("y < 5", "1"), ("y = 7", "2")])
    );
}

#[test]
fn a_vertical_nesting_is_rewritten_too() {
    let text = "c(x in 0 to 9) in 0 to 9:\n    when x < 2\n        then 0\n        else when x < 5\n             then 1\n             else x\n";
    let edited = apply(text, "when").unwrap();
    assert_eq!(
        edited,
        "c(x in 0 to 9) in 0 to 9:\n    when\n        x < 2 then 0\n        x < 5 then 1\n              else x\n"
    );
}

#[test]
fn from_inside_an_inner_conditional_the_outermost_is_rewritten() {
    let text = "c(x in 0 to 9) in 0 to 9: when x < 2 then 0 else when x < 5 then 1 else when x < 7 then 2 else x\n";
    let from_inner = apply(text, "x < 7").unwrap();
    assert_eq!(from_inner, apply(text, "when").unwrap());
    assert_eq!(chain_parts(&from_inner).0.len(), 3);
}

#[test]
fn values_that_are_conditionals_themselves_are_kept_whole() {
    let text = "c(x in 0 to 9) in 0 to 9: when x < 2 then (when x = 0 then 0 else 1) else when x < 5 then 2 else x\n";
    let edited = apply(text, "x < 5").unwrap();
    assert_eq!(
        chain_parts(&edited).0,
        pairs(&[("x < 2", "(when x = 0 then 0 else 1)"), ("x < 5", "2")])
    );
}

#[test]
fn the_rewrite_is_already_formatted() {
    let text =
        "c(x in 0 to 9) in 0 to 9:\n    return when x < 2 then 0 else when x < 55 then 1 else x\n";
    let edited = apply(text, "when").unwrap();
    assert_eq!(ginfmt::format(&edited).unwrap(), edited);
}

#[test]
fn nothing_is_offered_where_there_is_no_else_when() {
    // A single conditional, and one nested only in its `then`.
    assert_eq!(
        apply(
            "c(x in 0 to 9) in 0 to 9: when x < 2 then 0 else x\n",
            "when"
        ),
        None
    );
    assert_eq!(
        apply(
            "c(x in 0 to 9) in 0 to 9: when x < 2 then (when x = 0 then 0 else 1) else x\n",
            "x = 0"
        ),
        None
    );
    // Outside any conditional.
    assert_eq!(
        apply(
            "c(x in 0 to 9) in 0 to 9: when x < 2 then 0 else when x < 5 then 1 else x\n",
            "c("
        ),
        None
    );
}

#[test]
fn nothing_is_offered_where_a_chain_cannot_stand_or_a_comment_would_be_lost() {
    // A chain's arms cannot be laid out inside brackets.
    let grouped =
        "c(x in 0 to 9) in 0 to 9: (when x < 2 then 0 else when x < 5 then 1 else x) + 0\n";
    assert_eq!(apply(grouped, "when"), None);
    let commented = "c(x in 0 to 9) in 0 to 9:\n    when x < 2\n        then 0 -- small\n        else when x < 5\n             then 1\n             else x\n";
    assert_eq!(apply(commented, "when"), None);
    // Source that does not parse is left alone.
    assert_eq!(
        apply(
            "c(x in 0 to 9: when x < 2 then 0 else when x < 5 then 1 else x\n",
            "when"
        ),
        None
    );
}
