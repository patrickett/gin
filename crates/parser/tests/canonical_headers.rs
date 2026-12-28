use ast::{Annotation, Expr, Item, SourceFile, SpanId, SyntaxNodeKind, TypeBody, TypeMember};

fn outline(file: &SourceFile) -> Vec<&str> {
    file.items
        .iter()
        .filter_map(|item| match &item.value {
            Item::Binding(binding) => Some(binding.name.value.as_str()),
            Item::Type(declaration) => Some(declaration.name.value.as_str()),
            _ => None,
        })
        .collect()
}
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
fn is_keyword(annotation: &ast::Spanned<Annotation>) -> Option<SpanId> {
    let Annotation::Domain { is_keyword, .. } = &annotation.value else {
        panic!("domain annotation");
    };
    *is_keyword
}

fn annotation(file: &SourceFile, index: usize) -> &Annotation {
    let Item::Binding(binding) = &file.items[index].value else {
        panic!("written binding");
    };
    &binding.annotation.as_ref().unwrap().value
}

#[test]
fn canonical_example_distinguishes_type_definitions_and_value_membership() {
    let source = "\
Byte is in 0 to 255
count in Byte: 42
read(value in Byte) Byte: return value
";
    let file = parser::parse_strict(source).expect("canonical domain headers");
    let Item::Type(byte) = &file.items[0].value else {
        panic!("type definition keeps is");
    };
    assert!(matches!(byte.body.value, TypeBody::Domain(_)));
    assert!(matches!(
        annotation(&file, 1),
        Annotation::Domain {
            is_keyword: None,
            ..
        }
    ));
    let Item::Binding(read) = &file.items[2].value else {
        panic!("ordinary function");
    };
    let parameter = &read.parameters.as_ref().unwrap().value[0].value;
    assert!(matches!(
        parameter.annotation.as_ref().unwrap().value,
        Annotation::Domain {
            is_keyword: None,
            ..
        }
    ));
    assert!(matches!(annotation(&file, 2), Annotation::Expression(_)));
    assert_eq!(file.text.as_ref(), source);
    assert_eq!(outline(&file), ["Byte", "count", "read"]);
}

#[test]
fn canonical_in_is_consistent_across_supported_header_positions() {
    let source = "\
value in Byte: 1
read(value in Byte) in Byte:
    local in Byte: value
    return local
Generic(value in 0 to 9) is Ready
Thing has
    method(self, value in Byte) Byte: return value
";
    let file = parser::parse_strict(source).unwrap();
    for index in [0, 1] {
        assert!(matches!(
            annotation(&file, index),
            Annotation::Domain {
                is_keyword: None,
                ..
            }
        ));
    }
    let Item::Binding(read) = &file.items[1].value else {
        panic!("function");
    };
    let Expr::Block(body) = &read.value.as_ref().unwrap().expression.value else {
        panic!("body");
    };
    let ast::Statement::Binding(local) = &body.statements[0].value else {
        panic!("local");
    };
    let Item::Type(generic) = &file.items[2].value else {
        panic!("generic");
    };
    let Item::Type(thing) = &file.items[3].value else {
        panic!("type");
    };
    let TypeBody::Has(members) = &thing.body.value else {
        panic!("members");
    };
    let TypeMember::Binding(method) = &members[0].value else {
        panic!("method");
    };
    for annotation in [
        read.parameters.as_ref().unwrap().value[0]
            .value
            .annotation
            .as_ref(),
        local.annotation.as_ref(),
        generic.parameters.as_ref().unwrap().value[0]
            .value
            .annotation
            .as_ref(),
        method.parameters.as_ref().unwrap().value[1]
            .value
            .annotation
            .as_ref(),
    ] {
        assert!(is_keyword(annotation.unwrap()).is_none());
    }
    for (node, _) in file.syntax_nodes() {
        assert!(source.get(node.span.to_range()).is_some());
    }
}

#[test]
fn old_header_is_in_is_recovered_faithfully_but_is_not_strict_syntax() {
    for (header, errors) in [
        ("value is in Byte: 1", 1),
        ("read(value is in Byte) is in Byte: return value", 2),
        ("Generic(value is in Byte) is Ready", 1),
    ] {
        let source = format!("Byte is in 0 to 255\n{header}\nlater := 2\n");
        let output = parser::parse(&source).unwrap();
        assert!(output.has_errors(), "{source}");
        assert_eq!(output.diagnostics.len(), errors);
        assert_eq!(output.file.text.as_ref(), source);
        for diagnostic in &output.diagnostics {
            assert_eq!(diagnostic.span.extract(&source), "is");
            assert!(diagnostic.message.contains("in"));
            assert!(
                diagnostic
                    .help
                    .as_ref()
                    .is_some_and(|help| help.contains("in"))
            );
        }
        let (parameters, annotation) = match &output.file.items[1].value {
            Item::Binding(binding) => (binding.parameters.as_ref(), binding.annotation.as_ref()),
            Item::Type(declaration) => (declaration.parameters.as_ref(), None),
            other => panic!("unexpected item: {other:?}"),
        };
        let keywords: Vec<_> = parameters
            .iter()
            .flat_map(|parameters| &parameters.value)
            .filter_map(|parameter| parameter.value.annotation.as_ref())
            .chain(annotation)
            .map(|annotation| written(&output.file, is_keyword(annotation).unwrap()))
            .collect();
        let diagnosed: Vec<_> = output
            .diagnostics
            .iter()
            .map(|diagnostic| (diagnostic.span.start(), "is"))
            .collect();
        assert_eq!(keywords, diagnosed);
        let names = outline(&output.file);
        assert_eq!(names.last(), Some(&"later"));
        assert!(parser::parse_strict(&source).is_err());
    }
}

#[test]
fn noncanonical_header_diagnostics_do_not_discard_domains_or_later_items() {
    let source = "value is in 0 to\nNext has\n    member Int\nlater := 2\n";
    let output = parser::parse(source).unwrap();
    assert!(output.has_errors());
    assert!(matches!(
        annotation(&output.file, 0),
        Annotation::Domain {
            is_keyword: Some(_),
            ..
        }
    ));
    assert_eq!(outline(&output.file), ["value", "Next", "later"]);
    assert_declares(&output.file, "later", source.find("later").unwrap());
}

#[test]
fn predicate_is_and_type_definition_is_in_remain_canonical() {
    let source = "\
Byte is in 0 to 255
positive is >= 0 and < limit: value
check(value is >= 0) is >= 0: return value
";
    let file = parser::parse_strict(source).unwrap();
    assert!(matches!(annotation(&file, 1), Annotation::Predicate { .. }));
    assert!(matches!(annotation(&file, 2), Annotation::Predicate { .. }));
    assert_eq!(file.items.len(), 3);
}

#[test]
fn canonical_header_holes_remain_owned_at_close_paren_and_eof() {
    for source in [
        "f(value in): return value\nlater := 2\n",
        "value in\n    -- hé 🦀\n    ",
    ] {
        let output = parser::parse(source).unwrap();
        assert!(output.has_errors());
        let offset = source.find(')').unwrap_or(source.len());
        let nodes = output.file.syntax_nodes();
        let (_, mut parent) = *nodes
            .iter()
            .find(|(node, _)| {
                matches!(node.kind, SyntaxNodeKind::Expression(expression)
                    if expression.value == Expr::Missing)
                    && node.span.to_range() == (offset..offset)
            })
            .expect("missing expression");
        let mut owned = false;
        while let Some(index) = parent {
            owned |= matches!(
                nodes[index].0.kind,
                SyntaxNodeKind::Binding(_) | SyntaxNodeKind::TypeDeclaration(_)
            );
            parent = nodes[index].1;
        }
        assert!(owned);
    }
}

#[test]
fn noncanonical_spelling_diagnostics_respect_the_diagnostic_budget() {
    let options = parser::ParseOptions {
        limits: parser::ParseLimits {
            diagnostics_max: 1,
            ..Default::default()
        },
        ..Default::default()
    };
    assert!(matches!(
        parser::parse_with_options("read(value is in Byte) is in Byte: return value\n", options),
        Err(parser::ParseFailure::LimitExceeded {
            limit: parser::ParseLimit::Diagnostics,
            ..
        })
    ));
}
