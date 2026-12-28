//! Single-result source guarantees; no resolution, proof truth, or export inference.

use ast::{
    Annotation, Binding, ClauseItem, Expr, Item, RefinementPredicate, SourceFile, SpanId,
    Statement, SyntaxNodeKind, TypeBody, TypeMember,
};

fn written(file: &SourceFile, span: SpanId) -> (usize, &str) {
    let span = file.span_table.get(span);
    (span.start(), span.extract(&file.text))
}
fn assert_declares(file: &SourceFile, name: &str, offset: usize) {
    assert!(
        file.items
            .iter()
            .any(|item| matches!(&item.value, Item::Binding(binding)
        if written(file, binding.name.span_id) == (offset, name)))
    );
}
fn missing_at(file: &SourceFile, offset: usize) -> bool {
    file.syntax_nodes().iter().any(|(node, _)| {
        matches!(node.kind, SyntaxNodeKind::Expression(expression)
            if expression.value == Expr::Missing)
            && node.span.to_range() == (offset..offset)
    })
}

fn binding(file: &SourceFile, index: usize) -> &Binding {
    let Item::Binding(binding) = &file.items[index].value else {
        panic!("source binding");
    };
    binding
}

#[test]
fn named_header_guarantee_is_a_where_claim_and_return_carries_none() {
    let source = concat!(
        "make(value Int where value >= 0) result Int where result >= value:\n",
        "    return value\n",
    );
    let file = parser::parse_strict(source).unwrap();
    let function = binding(&file, 0);
    assert_eq!(function.result_binder.as_ref().unwrap().value, "result");
    let Annotation::Expression(annotation) = &function.annotation.as_ref().unwrap().value else {
        panic!("written result type");
    };
    assert_eq!(annotation.value, Expr::Name("Int".into()));
    let header = function.contract.as_ref().unwrap();
    assert_eq!(
        file.span_table.get(header.span_id).extract(source),
        "where result >= value"
    );
    assert_eq!(
        file.span_table
            .get(header.value.where_keyword)
            .extract(source),
        "where"
    );
    assert_eq!(header.value.items.len(), 1);
    assert!(header.value.joiners.is_empty());
    let ClauseItem::Claim(RefinementPredicate::Expression(claim)) = &header.value.items[0].value
    else {
        panic!("written claim");
    };
    assert_eq!(
        file.span_table.get(claim.span_id).extract(source),
        "result >= value"
    );
    let Expr::Block(body) = &function.value.as_ref().unwrap().expression.value else {
        panic!("body");
    };
    assert_eq!(body.statements.len(), 1);
    let Statement::Return(returned) = &body.statements[0].value else {
        panic!("return");
    };
    assert_eq!(
        returned.value.as_ref().unwrap().value,
        Expr::Name("value".into())
    );
}

#[test]
fn claims_and_transitions_share_one_where_clause_in_written_order() {
    let source = "f(x Int) result Int where result >= 0, x :: x + 1, x >= 0: return x\n";
    let file = parser::parse_strict(source).unwrap();
    let contract = binding(&file, 0).contract.as_ref().unwrap();
    assert_eq!(contract.value.items.len(), 3);
    assert_eq!(contract.value.joiners.len(), 2);
    for joiner in &contract.value.joiners {
        assert_eq!(file.span_table.get(*joiner).extract(source), ",");
    }
    assert!(matches!(
        contract.value.items[0].value,
        ClauseItem::Claim(RefinementPredicate::Expression(_))
    ));
    assert!(matches!(
        contract.value.items[1].value,
        ClauseItem::Transition(_)
    ));
    assert!(matches!(
        contract.value.items[2].value,
        ClauseItem::Claim(RefinementPredicate::Expression(_))
    ));
    assert_eq!(
        file.span_table
            .get(contract.value.items[1].span_id)
            .extract(source),
        "x :: x + 1"
    );
}

#[test]
fn unnamed_result_may_open_a_claim_with_a_comparison() {
    let source = "f(x Int) Int where >= 10: return x\n";
    let file = parser::parse_strict(source).unwrap();
    let contract = binding(&file, 0).contract.as_ref().unwrap();
    let ClauseItem::Claim(RefinementPredicate::ImplicitComparison { operator, right }) =
        &contract.value.items[0].value
    else {
        panic!("implicit comparison");
    };
    assert_eq!(file.span_table.get(operator.span_id).extract(source), ">=");
    assert_eq!(file.span_table.get(right.span_id).extract(source), "10");
}

#[test]
fn anonymous_and_generic_results_keep_written_names_without_label_classification() {
    let source = concat!(
        "plain(value Int) Int where value >= 0: return value\n",
        "label(value Int) True where value > 0: return True\n",
        "generic(element Type, value element) result element where result = value: return value\n",
        "collision(result Int) result Int where result = result: return result\n",
    );
    let file = parser::parse_strict(source).unwrap();
    for index in [0, 1] {
        assert!(binding(&file, index).result_binder.is_none());
        assert!(binding(&file, index).contract.is_some());
    }
    let Annotation::Expression(label) = &binding(&file, 1).annotation.as_ref().unwrap().value
    else {
        panic!("unresolved result occurrence");
    };
    assert_eq!(label.value, Expr::Name("True".into()));
    let generic = binding(&file, 2);
    assert_eq!(generic.result_binder.as_ref().unwrap().value, "result");
    let Annotation::Expression(annotation) = &generic.annotation.as_ref().unwrap().value else {
        panic!("generic annotation");
    };
    assert_eq!(annotation.value, Expr::Name("element".into()));
    let collision = binding(&file, 3);
    assert_eq!(collision.result_binder.as_ref().unwrap().value, "result");
    assert_eq!(
        collision.parameters.as_ref().unwrap().value[0]
            .value
            .name
            .value,
        "result"
    );
}

#[test]
fn result_binder_and_header_keyword_queries_do_not_create_body_declarations() {
    let source = "--- hé 🦀\nf(value Int) result Int where result = value: return value\n";
    let file = parser::parse_strict(source).unwrap();
    let function = binding(&file, 0);
    let name = function.result_binder.as_ref().unwrap();
    assert_eq!(name.value, "result");
    assert_eq!(
        written(&file, name.span_id),
        (source.find("result").unwrap(), "result")
    );
    assert_eq!(function.name.value, "f");
    let clause = function.contract.as_ref().unwrap();
    let ClauseItem::Claim(RefinementPredicate::Expression(claim)) = &clause.value.items[0].value
    else {
        panic!("written claim");
    };
    let Expr::Binary { left, .. } = &claim.value else {
        panic!("comparison");
    };
    assert_eq!(left.value, Expr::Name("result".into()));
    assert_eq!(
        written(&file, left.span_id),
        (source.rfind("result").unwrap(), "result")
    );
    assert_eq!(
        written(&file, clause.value.where_keyword),
        (source.find("where").unwrap(), "where")
    );
    assert_eq!(file.items.len(), 1);
    assert!(function.value.as_ref().is_some_and(|value| !matches!(
        &value.expression.value,
        Expr::Block(block) if block
            .statements
            .iter()
            .any(|statement| matches!(statement.value, Statement::Binding(_)))
    )));
}

#[test]
fn missing_header_claims_and_method_separators_preserve_their_owners() {
    for source in ["f() result Int where", "f() result Int where result >"] {
        let output = parser::parse(source).unwrap();
        assert!(output.has_errors());
        let function = binding(&output.file, 0);
        assert_eq!(function.result_binder.as_ref().unwrap().value, "result");
        assert!(function.contract.is_some());
        assert!(missing_at(&output.file, source.len()), "{source}");
    }
    let source = "Thing has\n    first() result Int where result > 0\n    next Int\nlater := 2\n";
    let file = parser::parse_strict(source).unwrap();
    let Item::Type(thing) = &file.items[0].value else {
        panic!("type");
    };
    let TypeBody::Has(members) = &thing.body.value else {
        panic!("members");
    };
    assert_eq!(members.len(), 2);
    let TypeMember::Binding(method) = &members[0].value else {
        panic!("method");
    };
    assert!(method.result_binder.is_some() && method.contract.is_some());
    let TypeMember::Binding(field) = &members[1].value else {
        panic!("field");
    };
    assert!(field.result_binder.is_none() && field.contract.is_none());
}

#[test]
fn logical_or_requires_grouping_and_outcome_rows_are_not_flattened() {
    let source = "f(x Int) result Int where (result = x or result > x) and x >= 0: return x\n";
    assert!(parser::parse_strict(source).is_ok());
    // On a field or a parameter `where` begins its claim.
    for claimed in [
        "Thing has field Int where field >= 0\n",
        "f(x Int where x >= 0) Int: return x\n",
    ] {
        assert!(parser::parse_strict(claimed).is_ok(), "{claimed}");
    }
    for refused in [
        "Thing has field Int and field >= 0\n",
        "Thing has field and >= 0\n",
        "f(x Int and x >= 0) Int: return x\n",
        "f(x in 0 to 9 and x >= 1) Int: return x\n",
    ] {
        let errors = parser::parse_strict(refused).unwrap_err();
        assert!(
            errors[0].message.contains("begins with `where`"),
            "{refused}: {errors:?}"
        );
    }
    // After `is`, and after the first claim, `and` joins the next one.
    for joined in [
        "f(x is >= 0 and < 9) Int: return x\n",
        "f(x Int where x >= 0 and x < 9) Int: return x\n",
        // A binding inside an expression is no parameter: its claim begins with `and`.
        "f(x in 0 to 9 where x > (n in 0 to 9 and n > 0: n)) Int: return x\n",
        "f(x Array(Int, (n in 0 to 9 and n > 0: n))) Int: return 1\n",
    ] {
        assert!(parser::parse_strict(joined).is_ok(), "{joined}");
    }
    for header in [
        "f(x Int) result Int where result = x or Error",
        "f(x Int) True where x > 0 or False where x <= 0",
        "f(x Int) first Int, second Int",
        "f(x Int) result Int where not result < x",
    ] {
        let source = format!("{header}\nlater := 2\n");
        let output = parser::parse(&source).unwrap();
        assert!(output.has_errors(), "{source}");
        assert!(parser::parse_strict(&source).is_err(), "{source}");
        assert_declares(&output.file, "later", source.find("later").unwrap());
    }
}

#[test]
fn unannotated_header_guarantees_work_at_top_level_and_in_nested_bodies() {
    let source = concat!(
        "plain() where 1 = 1: return 1\n",
        "outer():\n    inner() where 2 = 2: return 2\n",
        "Thing has method() where 3 = 3: return 3\n",
    );
    let file = parser::parse_strict(source).unwrap();
    let Expr::Block(body) = &binding(&file, 1).value.as_ref().unwrap().expression.value else {
        panic!("outer body");
    };
    let Statement::Binding(inner) = &body.statements[0].value else {
        panic!("nested binding");
    };
    let Item::Type(thing) = &file.items[2].value else {
        panic!("type");
    };
    let TypeBody::Has(members) = &thing.body.value else {
        panic!("members");
    };
    let TypeMember::Binding(method) = &members[0].value else {
        panic!("method");
    };
    for function in [binding(&file, 0), inner.as_ref(), method.as_ref()] {
        assert!(function.parameters.as_ref().unwrap().value.is_empty());
        assert!(function.result_binder.is_none());
        assert!(function.annotation.is_none());
        assert!(function.contract.is_some());
    }
}

#[test]
fn explicit_result_end_is_a_flaw_not_a_named_result_binder() {
    for source in ["make() end Transaction", "Thing has make() end Transaction"] {
        let output = parser::parse(source).unwrap();
        assert!(output.has_errors());
        let diagnostic = output
            .diagnostics
            .iter()
            .find(|diagnostic| diagnostic.message.contains("not a result"))
            .unwrap();
        assert_eq!(diagnostic.span.extract(source), "end");
        assert_eq!(diagnostic.category, diagnostic::Category::Flaw);
        assert!(parser::parse_strict(source).is_err());
    }
    // Contextual rejection does not reserve the identifier throughout the source.
    assert!(parser::parse_strict("end(value Int) Int: return value\n").is_ok());
}
