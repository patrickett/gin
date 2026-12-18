//! `.Name`: a case named against its context, in `or` lists, result headers, values and
//! patterns. A `.` written against what comes before it is still member access.
use ast::{
    Annotation, BinaryOperator, Expr, Expression, Item, MatchPattern, SourceFile, Statement,
    TypeBody,
};

fn parse(text: &str) -> SourceFile {
    parser::parse_strict(text).unwrap_or_else(|diagnostics| panic!("{text}\n{diagnostics:?}"))
}

fn text<'a>(file: &'a SourceFile, expression: &Expression) -> &'a str {
    file.span_table.get(expression.span_id).extract(&file.text)
}

fn type_body(file: &SourceFile, index: usize) -> &Expression {
    let Item::Type(declaration) = &file.items[index].value else {
        panic!("expected a type: {:?}", file.items[index]);
    };
    let TypeBody::Is(expression) = &declaration.body.value else {
        panic!("expected an `is` body");
    };
    expression
}

fn case_name(expression: &Expression) -> Option<&str> {
    match &expression.value {
        Expr::Case { name, .. } => match &name.value {
            Expr::Name(name) => Some(name),
            _ => None,
        },
        _ => None,
    }
}

#[test]
fn an_or_list_mixes_cases_and_names() {
    let file = parse("Failure is .Overflow or Other or .Failed(Text)\n");
    let Expr::Binary {
        left,
        operator,
        right,
    } = &type_body(&file, 0).value
    else {
        panic!("expected an or list");
    };
    assert_eq!(operator.value, BinaryOperator::Or);
    let Expr::Call { callee, .. } = &right.value else {
        panic!("expected `.Failed(Text)` as a call: {right:?}");
    };
    assert_eq!(case_name(callee), Some("Failed"));
    let Expr::Binary {
        left: first,
        right: second,
        ..
    } = &left.value
    else {
        panic!("expected the first two members");
    };
    assert_eq!(case_name(first), Some("Overflow"));
    assert_eq!(text(&file, first), ".Overflow");
    assert!(matches!(&second.value, Expr::Name(name) if name == "Other"));
}

#[test]
fn a_result_header_may_start_with_a_case() {
    let file = parse("f(n Small) .Empty or Grown: .Empty\n");
    let Item::Binding(binding) = &file.items[0].value else {
        panic!("expected a function: {:?}", file.items[0]);
    };
    let Some(Annotation::Expression(first)) = binding.annotation.as_ref().map(|a| &a.value) else {
        panic!("expected a result annotation");
    };
    assert_eq!(case_name(first), Some("Empty"));
    assert_eq!(binding.alternatives.len(), 1);
    let value = binding.value.as_ref().expect("a body");
    assert_eq!(case_name(&value.expression), Some("Empty"));
}

#[test]
fn a_dot_against_a_call_is_still_a_member() {
    let file = parse("g(n Small) Small:\n    make(n).Field\n");
    let Item::Binding(binding) = &file.items[0].value else {
        panic!("expected a function");
    };
    let Expr::Block(block) = &binding.value.as_ref().expect("a body").expression.value else {
        panic!("expected a block");
    };
    let Statement::Expression(value) = &block.statements[0].value else {
        panic!("expected an expression statement");
    };
    assert!(matches!(&value.value, Expr::Member { .. }), "{value:?}");
}

#[test]
fn values_and_patterns_take_cases() {
    let source =
        "f(g Grown) Small:\n    when g is\n        .Value(v) then v\n        .Overflow then 0\n";
    let file = parse(source);
    let Item::Binding(binding) = &file.items[0].value else {
        panic!("expected a function");
    };
    let Expr::Block(block) = &binding.value.as_ref().expect("a body").expression.value else {
        panic!("expected a block");
    };
    let Statement::Expression(value) = &block.statements[0].value else {
        panic!("expected the case");
    };
    let Expr::Match(case) = &value.value else {
        panic!("expected a case: {value:?}");
    };
    let patterns: Vec<(bool, &str)> = case
        .arms
        .value
        .iter()
        .map(|arm| match &arm.value.pattern.value {
            MatchPattern::Variant(pattern) => {
                (pattern.dot.is_some(), pattern.constructor.value.as_str())
            }
            other => panic!("expected a case pattern: {other:?}"),
        })
        .collect();
    assert_eq!(patterns, vec![(true, "Value"), (true, "Overflow")]);
    // The pattern's span includes the dot.
    let first = &case.arms.value[0].value.pattern;
    assert_eq!(
        file.span_table.get(first.span_id).extract(&file.text),
        ".Value(v)"
    );
}

#[test]
fn a_bare_pattern_has_no_dot() {
    let file = parse("f(c Color) Small:\n    when c is\n        Red then 0\n        Blue then 1\n");
    let Item::Binding(binding) = &file.items[0].value else {
        panic!("expected a function");
    };
    let Expr::Block(block) = &binding.value.as_ref().expect("a body").expression.value else {
        panic!("expected a block");
    };
    let Statement::Expression(value) = &block.statements[0].value else {
        panic!("expected the case");
    };
    let Expr::Match(case) = &value.value else {
        panic!("expected a case");
    };
    for arm in &case.arms.value {
        let MatchPattern::Variant(pattern) = &arm.value.pattern.value else {
            panic!("expected a case pattern");
        };
        assert!(pattern.dot.is_none());
    }
}

#[test]
fn a_range_may_begin_or_join_an_or_list() {
    for source in [
        "Maybe is in 0 to 3 or .Nothing\n",
        "Maybe is .Nothing or in 0 to 3\n",
    ] {
        let file = parse(source);
        let Expr::Binary { left, right, .. } = &type_body(&file, 0).value else {
            panic!("expected an or list: {source}");
        };
        let within = [left, right]
            .into_iter()
            .find(|side| matches!(side.value, Expr::Within { .. }))
            .expect("a range member");
        assert_eq!(text(&file, within), "in 0 to 3");
    }
    // A range alone is still the declaration's domain.
    let file = parse("Small is in 0 to 9\n");
    let Item::Type(declaration) = &file.items[0].value else {
        panic!("expected a type");
    };
    assert!(matches!(declaration.body.value, TypeBody::Domain(_)));
}

#[test]
fn a_destructuring_statement_may_name_a_case_with_its_dot() {
    let file = parse("f(s Slot) Small:\n    s is .Full(v)\n    v\n");
    let Item::Binding(binding) = &file.items[0].value else {
        panic!("expected a function");
    };
    let Expr::Block(block) = &binding.value.as_ref().expect("a body").expression.value else {
        panic!("expected a block");
    };
    let Statement::Destructure(destructure) = &block.statements[0].value else {
        panic!("expected a destructure: {:?}", block.statements[0]);
    };
    assert!(destructure.pattern.value.case().unwrap().dot.is_some());
    assert_eq!(
        destructure.pattern.value.case().unwrap().constructor.value,
        "Full"
    );
}

#[test]
fn a_pattern_may_name_the_case_of_one_instance_of_a_union() {
    let source = "f(m Nested) Small:\n    when m is\n        Maybe(Point).None then 1\n        Maybe.None then 2\n        .None then 3\n";
    let file = parse(source);
    let Item::Binding(binding) = &file.items[0].value else {
        panic!("expected a function");
    };
    let Expr::Block(block) = &binding.value.as_ref().expect("a body").expression.value else {
        panic!("expected a block");
    };
    let Statement::Expression(value) = &block.statements[0].value else {
        panic!("expected the case");
    };
    let Expr::Match(case) = &value.value else {
        panic!("expected a case");
    };
    let written: Vec<(Option<&str>, &str)> = case
        .arms
        .value
        .iter()
        .map(|arm| match &arm.value.pattern.value {
            MatchPattern::Variant(pattern) => (
                pattern
                    .qualifier
                    .as_ref()
                    .map(|qualifier| text(&file, qualifier)),
                pattern.constructor.value.as_str(),
            ),
            other => panic!("expected a case pattern: {other:?}"),
        })
        .collect();
    assert_eq!(
        written,
        vec![
            (Some("Maybe(Point)"), "None"),
            (Some("Maybe"), "None"),
            (None, "None")
        ]
    );
    let first = &case.arms.value[0].value.pattern;
    assert_eq!(
        file.span_table.get(first.span_id).extract(&file.text),
        "Maybe(Point).None"
    );
    // A case pattern with binders is not a qualifier: `Maybe(Point)` alone binds `Point`.
    let file = parse("f(m Nested) Small:\n    when m is\n        Full(v) then v\n");
    let Item::Binding(binding) = &file.items[0].value else {
        panic!("expected a function");
    };
    let Expr::Block(block) = &binding.value.as_ref().expect("a body").expression.value else {
        panic!("expected a block");
    };
    let Statement::Expression(value) = &block.statements[0].value else {
        panic!("expected the case");
    };
    let Expr::Match(case) = &value.value else {
        panic!("expected a case");
    };
    let MatchPattern::Variant(pattern) = &case.arms.value[0].value.pattern.value else {
        panic!("expected a case pattern");
    };
    assert!(pattern.qualifier.is_none());
    assert!(pattern.fields.is_some());
}
