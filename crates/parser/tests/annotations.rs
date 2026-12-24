use ast::{
    Annotation, BinaryOperator, Binding, DomainBase, Expr, Item, RefinementPredicate, SourceFile,
    SpanId, Statement, SyntaxNodeKind, TypeBody, TypeMember,
};

/// Names of the bindings and types whose source contains `span`, outermost first.
fn owners(file: &ast::SourceFile, span: ast::Span) -> Vec<&str> {
    file.syntax_nodes()
        .into_iter()
        .filter(|(node, _)| node.span.start() <= span.start() && span.end() <= node.span.end())
        .filter_map(|(node, _)| match node.kind {
            SyntaxNodeKind::Binding(binding) => Some(binding.name.value.as_str()),
            SyntaxNodeKind::TypeDeclaration(declaration) => Some(declaration.name.value.as_str()),
            _ => None,
        })
        .collect()
}

fn assert_written(file: &ast::SourceFile, span: ast::SpanId, text: &str, start: usize) {
    let span = file.span_table.get(span);
    assert_eq!(span.extract(&file.text), text);
    assert_eq!(span.start(), start);
}

fn assert_binding_at_first(file: &ast::SourceFile, name: &str) {
    let start = file.text.find(name).unwrap();
    assert!(
        file.syntax_nodes().iter().any(|(node, _)| matches!(
            node.kind,
            SyntaxNodeKind::Binding(binding) if binding.name.value == name
                && file.span_table.get(binding.name.span_id).start() == start
                && file.span_table.get(binding.name.span_id).extract(&file.text) == name
        )),
        "{}",
        file.text
    );
}

fn assert_missing_at(file: &ast::SourceFile, offset: usize) {
    assert!(
        file.syntax_nodes().iter().any(|(node, _)| matches!(
            node.kind,
            SyntaxNodeKind::Expression(expression) if expression.value == Expr::Missing
                && node.span.start() == offset
                && node.span.end() == offset
        )),
        "{}",
        file.text
    );
}

fn item_names(file: &ast::SourceFile) -> Vec<&str> {
    file.items
        .iter()
        .filter_map(|item| match &item.value {
            Item::Binding(binding) => Some(binding.name.value.as_str()),
            Item::Type(declaration) => Some(declaration.name.value.as_str()),
            _ => None,
        })
        .collect()
}

fn binding(file: &SourceFile, index: usize) -> &Binding {
    let Item::Binding(binding) = &file.items[index].value else {
        panic!("expected ordinary binding");
    };
    binding
}

fn text(file: &SourceFile, span: SpanId) -> &str {
    file.span_table.get(span).extract(&file.text)
}

#[test]
fn implicit_domain_refinement_is_retained_after_a_base_type() {
    let file = parser::parse_strict("y Int and in 100 to 200: 155\n").unwrap();
    let Annotation::Refined {
        base: Some(base),
        refinements,
    } = &binding(&file, 0).annotation.as_ref().unwrap().value
    else {
        panic!("refined annotation with a base type");
    };
    assert_eq!(text(&file, base.span_id), "Int");
    assert_eq!(refinements.len(), 1);
    let RefinementPredicate::ImplicitDomain(domain) = &refinements[0].predicate.value else {
        panic!("implicit domain refinement");
    };
    assert!(domain.in_keyword.is_some());
    assert_eq!(text(&file, domain.span_id), "in 100 to 200");
    let DomainBase::Range { to_keyword, .. } = &domain.base.value else {
        panic!("range domain");
    };
    assert_eq!(text(&file, *to_keyword), "to");
}

#[test]
fn four_forms_retain_written_source_without_resolution_or_synthetic_subjects() {
    let source = concat!(
        "plain Box(Int): value\n",
        "bounded in 9 to 1 and < max: value\n",
        "refined Int and refined > 0 and < max and < max: value\n",
        "predicate is >= 0 and < max: value\n",
    );
    let file = parser::parse_strict(source).unwrap();
    assert_eq!(file.items.len(), 4);
    let Annotation::Expression(expression) = &binding(&file, 0).annotation.as_ref().unwrap().value
    else {
        panic!("plain annotation");
    };
    assert_eq!(text(&file, expression.span_id), "Box(Int)");
    let Annotation::Domain { is_keyword, domain } =
        &binding(&file, 1).annotation.as_ref().unwrap().value
    else {
        panic!("domain annotation");
    };
    assert_eq!(*is_keyword, None);
    let DomainBase::Range { lower, upper, .. } = &domain.value.base.value else {
        panic!("reversed range is source syntax, not a typecheck error");
    };
    assert_eq!(text(&file, lower.span_id), "9");
    assert_eq!(text(&file, upper.span_id), "1");
    let Annotation::Refined { base, refinements } =
        &binding(&file, 2).annotation.as_ref().unwrap().value
    else {
        panic!("refined expression");
    };
    assert_eq!(text(&file, base.as_ref().unwrap().span_id), "Int");
    assert_eq!(refinements.len(), 3);
    assert!(matches!(
        &refinements[0].value.predicate.value,
        RefinementPredicate::Expression(expression)
            if text(&file, expression.span_id) == "refined > 0"
    ));
    let spans: Vec<_> = refinements.iter().map(|clause| clause.span_id).collect();
    assert_eq!(text(&file, spans[1]), "and < max");
    assert_eq!(text(&file, spans[2]), "and < max");
    assert!(file.span_table.get(spans[1]).end() <= file.span_table.get(spans[2]).start());
    let Annotation::Predicate {
        predicate,
        refinements,
        ..
    } = &binding(&file, 3).annotation.as_ref().unwrap().value
    else {
        panic!("predicate annotation");
    };
    let RefinementPredicate::ImplicitComparison { operator, right } = &predicate.value else {
        panic!("implicit subject must remain implicit");
    };
    assert_eq!(operator.value, BinaryOperator::GreaterOrEqual);
    assert_eq!(text(&file, right.span_id), "0");
    assert_eq!(refinements.len(), 1);
}

#[test]
fn parameter_return_and_local_roles_stop_at_their_own_delimiters() {
    let source = concat!(
        "f(x in Byte, y Count where < max) in Count:\n",
        "    local is >= 0 and < max: x\n",
        "    return local\n",
        "defaults(x: 1, y Int): return y\n",
    );
    let file = parser::parse_strict(source).unwrap();
    let function = binding(&file, 0);
    let parameters = &function.parameters.as_ref().unwrap().value;
    assert_eq!(parameters.len(), 2);
    assert_eq!(
        text(
            &file,
            parameters[0].value.annotation.as_ref().unwrap().span_id
        ),
        "in Byte"
    );
    assert_eq!(
        text(
            &file,
            parameters[1].value.annotation.as_ref().unwrap().span_id
        ),
        "Count where < max"
    );
    assert_eq!(
        text(&file, function.annotation.as_ref().unwrap().span_id),
        "in Count"
    );
    for annotation in [
        parameters[0].value.annotation.as_ref().unwrap(),
        function.annotation.as_ref().unwrap(),
    ] {
        assert!(matches!(
            annotation.value,
            Annotation::Domain {
                is_keyword: None,
                ..
            }
        ));
    }
    let Expr::Block(block) = &function.value.as_ref().unwrap().expression.value else {
        panic!("function body");
    };
    let Statement::Binding(local) = &block.statements[0].value else {
        panic!("local annotation");
    };
    assert!(matches!(
        local.annotation.as_ref().unwrap().value,
        Annotation::Predicate { .. }
    ));
    let defaults = &binding(&file, 1).parameters.as_ref().unwrap().value;
    assert!(defaults[0].value.annotation.is_none());
    assert!(defaults[0].value.default.is_some());
    assert!(defaults[1].value.default.is_none());
}

#[test]
fn generic_and_nonreceiver_method_parameters_use_parameter_annotations() {
    let source = concat!(
        "Generic(element in Type, size in 0 to max) is Ready\n",
        "Thing has\n",
        "    method(self, value Int where > 0) Int: return value\n",
    );
    let file = parser::parse_strict(source).unwrap();
    let Item::Type(generic) = &file.items[0].value else {
        panic!("generic type")
    };
    let parameters = &generic.parameters.as_ref().unwrap().value;
    for parameter in parameters {
        assert!(matches!(
            parameter.value.annotation.as_ref().unwrap().value,
            Annotation::Domain {
                is_keyword: None,
                ..
            }
        ));
    }
    let Item::Type(thing) = &file.items[1].value else {
        panic!("type")
    };
    let TypeBody::Has(members) = &thing.body.value else {
        panic!("members")
    };
    let TypeMember::Binding(method) = &members[0].value else {
        panic!("method")
    };
    let parameters = &method.parameters.as_ref().unwrap().value;
    assert!(parameters[0].value.annotation.is_none());
    assert!(matches!(
        parameters[1].value.annotation.as_ref().unwrap().value,
        Annotation::Refined { .. }
    ));
}

#[test]
fn query_keywords_keep_exact_spelling_annotation_ancestors_and_owner() {
    let source = "--- hé 🦀\nf(x in 0 to max where < max) is >= 0 and < max: return x\n";
    let file = parser::parse_strict(source).unwrap();
    let function = binding(&file, 0);
    let Annotation::Predicate {
        is_keyword,
        refinements,
        ..
    } = &function.annotation.as_ref().unwrap().value
    else {
        panic!("predicate return annotation");
    };
    assert_written(&file, *is_keyword, "is", source.find("is ").unwrap());
    assert_eq!(owners(&file, file.span_table.get(*is_keyword)), ["f"]);
    let parameter = &function.parameters.as_ref().unwrap().value[0].value;
    let Annotation::Domain { domain, .. } = &parameter.annotation.as_ref().unwrap().value else {
        panic!("domain parameter annotation");
    };
    let DomainBase::Range { to_keyword, .. } = &domain.value.base.value else {
        panic!("range domain");
    };
    for (word, keyword) in [
        ("in", domain.value.in_keyword.unwrap()),
        ("to", *to_keyword),
        ("and", refinements[0].value.joiner),
    ] {
        let offsets: Vec<_> = source
            .match_indices(&format!(" {word} "))
            .map(|(offset, _)| offset + 1)
            .collect();
        assert_eq!(offsets.len(), 1);
        assert_written(&file, keyword, word, offsets[0]);
        assert_eq!(owners(&file, file.span_table.get(keyword)), ["f"]);
    }
}

#[test]
fn missing_operands_with_real_closing_parentheses_preserve_later_declarations() {
    for header in [
        "f(x in): return x",
        "f(x in 0 to): return x",
        "f(x Int where <): return x",
        "f(x is >=): return x",
        "f(x is >= 0 and): return x",
    ] {
        let source = format!("{header}\nLater has\n    value Int\nlast := 2\n");
        let output = parser::parse(&source).unwrap();
        assert!(output.has_errors(), "{source}");
        let function = binding(&output.file, 0);
        assert!(
            function.parameters.as_ref().unwrap().value[0]
                .value
                .annotation
                .is_some()
        );
        let close = source.find(')').unwrap();
        assert_missing_at(&output.file, close);
        assert_eq!(owners(&output.file, ast::Span::new(close, close)), ["f"]);
        assert_eq!(item_names(&output.file), ["f", "Later", "last"]);
    }
}

#[test]
fn missing_value_and_return_annotation_operands_do_not_consume_later_declarations() {
    for header in [
        "value in",
        "value in 0 to",
        "value Int and <",
        "value is >=",
        "f() in",
        "f() is >= 0 and",
    ] {
        let source = format!("{header}\nlater := 2\n");
        let output = parser::parse(&source).unwrap();
        assert!(output.has_errors(), "{source}");
        assert!(binding(&output.file, 0).annotation.is_some());
        assert_eq!(
            item_names(&output.file),
            [header.split([' ', '(']).next().unwrap(), "later"]
        );
        assert!(parser::parse_strict(&source).is_err());
    }
}

#[test]
fn local_annotation_queries_keep_both_declaration_owners() {
    let source = "--- hé 🦀\nmain:\n    local is >= 0 and < max: 1\n    return local\n";
    let file = parser::parse_strict(source).unwrap();
    let Expr::Block(block) = &binding(&file, 0).value.as_ref().unwrap().expression.value else {
        panic!("function body");
    };
    let Statement::Binding(local) = &block.statements[0].value else {
        panic!("local annotation");
    };
    let Annotation::Predicate { is_keyword, .. } = &local.annotation.as_ref().unwrap().value else {
        panic!("local predicate");
    };
    assert_written(&file, *is_keyword, "is", source.find("is ").unwrap());
    assert_eq!(
        owners(&file, file.span_table.get(*is_keyword)),
        ["main", "local"]
    );
}

#[test]
fn unsupported_header_shapes_do_not_swallow_later_items() {
    for header in [
        "f(x Int: 1): return x",
        "Thing has value own{arena} Int",
        "Thing has method(self ref mut): return self",
        "Thing has method(self) Int: return own Int",
        "f(ref x Int): return x",
        "f(x is >= 0\n    and < max): return x",
    ] {
        let source = format!("{header}\nlater := 2\n");
        let output = parser::parse(&source).unwrap();
        assert!(output.has_errors(), "{source}");
        assert_binding_at_first(&output.file, "later");
    }
}

#[test]
fn newlines_separate_parameters_but_nested_expression_groups_can_span_lines() {
    let source = concat!(
        "f(x in Byte\n    y Count where < max) Int: return x\n",
        "value Int and (value >\n    0): 1\n",
    );
    let file = parser::parse_strict(source).unwrap();
    assert_eq!(
        binding(&file, 0).parameters.as_ref().unwrap().value.len(),
        2
    );
    assert!(matches!(
        binding(&file, 1).annotation.as_ref().unwrap().value,
        Annotation::Refined { .. }
    ));
}

#[test]
fn trailing_layout_keeps_header_holes_at_eof_without_consuming_the_body_dedent() {
    for header in [
        "value is",
        "value in",
        "value in 0 to",
        "value Int and <",
        "f() in",
    ] {
        for enclosing_body in [false, true] {
            let source = if enclosing_body {
                format!("main:\n    {header}\n        -- hé 🦀\n        ")
            } else {
                format!("{header}\n    -- hé 🦀\n    ")
            };
            let output = parser::parse(&source).unwrap();
            assert!(output.has_errors());
            assert_missing_at(&output.file, source.len());
            let owners = owners(&output.file, ast::Span::new(source.len(), source.len()));
            let expected = if header.starts_with("f(") {
                "f"
            } else {
                "value"
            };
            assert_eq!(*owners.last().unwrap(), expected);
            if enclosing_body {
                assert_eq!(owners[0], "main");
            }
        }
    }
}

#[test]
fn root_disjunctions_cannot_be_silently_folded_into_a_header_component() {
    for header in [
        "value is self < max or flag: 1",
        "value in Byte or Other: 1",
        "f(x Int where x > 0 or flag): return x",
    ] {
        let source = format!("{header}\nlater := 2\n");
        let output = parser::parse(&source).unwrap();
        assert!(output.has_errors());
        assert_binding_at_first(&output.file, "later");
    }
    let source = "value is (self < max or flag): 1\n";
    assert!(parser::parse_strict(source).is_ok());
}

#[test]
fn header_annotations_obey_expression_and_diagnostic_budgets() {
    use parser::{ParseFailure, ParseLimit, ParseLimits, ParseOptions};

    for (source, limits, expected) in [
        (
            "f(x in - -limit to max): return x\n",
            ParseLimits {
                expression_depth_max: 2,
                ..Default::default()
            },
            ParseLimit::ExpressionDepth,
        ),
        (
            "value in 0 to and : 1\n",
            ParseLimits {
                diagnostics_max: 1,
                ..Default::default()
            },
            ParseLimit::Diagnostics,
        ),
    ] {
        let options = ParseOptions {
            limits,
            ..Default::default()
        };
        let ParseFailure::LimitExceeded { limit, span, .. } =
            parser::parse_with_options(source, options).unwrap_err()
        else {
            panic!("expected a budget refusal");
        };
        assert_eq!(limit, expected);
        assert!(source.get(span.to_range()).is_some());
    }
}

#[test]
fn eof_annotation_scans_remain_cancellable_after_lexing_and_layout() {
    use parser::{ParseFailure, ParseOptions};
    use std::cell::Cell;

    let source = format!("value in\n{}", "\n".repeat(4_000));
    let baseline = Cell::new(0usize);
    let count = || {
        baseline.set(baseline.get() + 1);
        false
    };
    let options = ParseOptions {
        is_cancelled: Some(&count),
        ..Default::default()
    };
    assert!(
        parser::parse_with_options(&source, options)
            .unwrap()
            .has_errors()
    );
    let cutoff = baseline.get() - 1_000;
    let visits = Cell::new(0usize);
    let cancelled = || {
        visits.set(visits.get() + 1);
        visits.get() == cutoff
    };
    let options = ParseOptions {
        is_cancelled: Some(&cancelled),
        ..Default::default()
    };
    assert!(matches!(
        parser::parse_with_options(&source, options),
        Err(ParseFailure::Cancelled { .. })
    ));
    assert_eq!(visits.get(), cutoff);
}

#[test]
fn many_parameter_refinements_remain_flat_and_source_ordered() {
    let source = format!(
        "f(value Int where < limit{}): return value\n",
        " and < limit".repeat(1_999)
    );
    let file = parser::parse_strict(&source).unwrap();
    let parameter = &binding(&file, 0).parameters.as_ref().unwrap().value[0];
    let Annotation::Refined { refinements, .. } =
        &parameter.value.annotation.as_ref().unwrap().value
    else {
        panic!("written parameter clauses");
    };
    assert_eq!(refinements.len(), 2_000);
    assert_eq!(file, file.clone());
    let RefinementPredicate::ImplicitComparison { right, .. } =
        &refinements.last().unwrap().value.predicate.value
    else {
        panic!("last clause");
    };
    assert_eq!(right.value, Expr::Name("limit".into()));
    assert_written(
        &file,
        right.span_id,
        "limit",
        source.rfind("limit").unwrap(),
    );
    assert_eq!(owners(&file, file.span_table.get(right.span_id)), ["f"]);
}
