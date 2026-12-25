use ast::{
    Annotation, Binding, BindingConvention, Expr, Expression, Item, SourceFile, SpanId, Statement,
    TypePrefixKind,
};

fn binding(file: &SourceFile, index: usize) -> &Binding {
    let Item::Binding(binding) = &file.items[index].value else {
        panic!("expected binding");
    };
    binding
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

fn annotation(binding: &Binding) -> &Expression {
    let Annotation::Expression(expression) = &binding.annotation.as_ref().unwrap().value else {
        panic!("expected expression annotation");
    };
    expression
}

fn assert_header(binding: &Binding, ends: bool) {
    assert_eq!(
        binding.convention.as_ref().map(|keyword| keyword.value),
        ends.then_some(BindingConvention::End)
    );
    assert_eq!(annotation(binding).value, Expr::Name("Item".into()));
}

#[test]
fn qualifier_only_headers_do_not_fabricate_annotations() {
    for source in ["x end", "x end: value"] {
        let file = parser::parse_strict(source).expect(source);
        let binding = binding(&file, 0);
        assert_eq!(
            binding.convention.as_ref().unwrap().value,
            BindingConvention::End
        );
        assert!(binding.annotation.is_none(), "{source}");
    }
}

#[test]
fn a_local_is_restricted_only_where_it_is_written() {
    for local in [false, true] {
        let local_text = if local { "end " } else { "" };
        let source =
            format!("make_transaction Item:\n    tx {local_text}Item: value\n    return tx\n");
        let file = parser::parse_strict(&source).unwrap();
        assert_header(binding(&file, 0), false);
        let Expr::Block(body) = &binding(&file, 0).value.as_ref().unwrap().expression.value else {
            panic!("body");
        };
        let Statement::Binding(local_binding) = &body.statements[0].value else {
            panic!("local declaration");
        };
        assert_eq!(
            written(&file, local_binding.name.span_id),
            (source.find("tx ").unwrap(), "tx")
        );
        assert_header(local_binding, local);
    }
}

#[test]
fn aliases_never_supply_unwritten_permissions() {
    let source = "Owner is mut Item\nforward(tx Owner) Owner: return tx\n";
    let file = parser::parse_strict(source).unwrap();
    let function = binding(&file, 1);
    assert!(function.convention.is_none());
    assert!(
        function.parameters.as_ref().unwrap().value[0]
            .value
            .convention
            .is_none()
    );
    assert_eq!(annotation(function).value, Expr::Name("Owner".into()));
}

#[test]
fn convention_queries_have_exact_keyword_spans_and_declaration_owners() {
    let source = "--- hé 🦀\nheld end mut Item: value\n";
    let file = parser::parse_strict(source).unwrap();
    let offset = source.find("end").unwrap();
    let held = binding(&file, 0);
    assert_eq!(held.name.value, "held");
    let keyword = held.convention.as_ref().unwrap();
    assert_eq!(keyword.value, BindingConvention::End);
    assert_eq!(written(&file, keyword.span_id), (offset, "end"));
    let Expr::PrefixedType(prefix) = &annotation(held).value else {
        panic!("storage prefix");
    };
    assert_eq!(prefix.keyword.value, TypePrefixKind::Mut);
    assert_eq!(written(&file, prefix.keyword.span_id), (offset + 4, "mut"));
}

#[test]
fn ref_mut_and_nested_storage_annotations_remain_type_prefixes() {
    for (header, kinds) in [
        ("x ref Item", vec![TypePrefixKind::Ref]),
        ("f() mut Item", vec![TypePrefixKind::Mut]),
        (
            "x end mut ref mut Item",
            vec![
                TypePrefixKind::Mut,
                TypePrefixKind::Ref,
                TypePrefixKind::Mut,
            ],
        ),
    ] {
        let file = parser::parse_strict(header).unwrap();
        let binding = binding(&file, 0);
        assert_eq!(binding.convention.is_some(), header.contains("end"));
        let mut expression = annotation(binding);
        for kind in kinds {
            let Expr::PrefixedType(prefix) = &expression.value else {
                panic!("prefix")
            };
            assert_eq!(prefix.keyword.value, kind);
            expression = &prefix.target;
        }
        assert_eq!(expression.value, Expr::Name("Item".into()));
    }
}

#[test]
fn missing_targets_preserve_headers_and_following_items() {
    for header in ["x end mut"] {
        let source = format!("{header}\nlater := 2\n");
        let output = parser::parse(&source).unwrap();
        assert!(output.has_errors(), "{source}");
        let convention = binding(&output.file, 0).convention.as_ref();
        assert_eq!(
            written(&output.file, convention.unwrap().span_id),
            (source.find("end mut").unwrap(), "end")
        );
        assert_declares(&output.file, "later", source.find("later").unwrap());
    }
    {
        let source = "x end mut";
        let output = parser::parse(source).unwrap();
        assert!(output.has_errors());
        let Expr::PrefixedType(prefix) = &annotation(binding(&output.file, 0)).value else {
            panic!("storage prefix");
        };
        assert_eq!(prefix.target.value, Expr::Missing);
        let span = output.file.span_table.get(prefix.target.span_id);
        assert_eq!(span.to_range(), source.len()..source.len());
    }
}

#[test]
fn malformed_binding_convention_groups_do_not_become_storage_prefixes() {
    for header in ["x end{g} Item", "f() end{g} Item"] {
        let source = format!("{header}\nlater := 2\n");
        let output = parser::parse(&source).unwrap();
        assert!(output.has_errors(), "{source}");
        assert!(parser::parse_strict(&source).is_err());
        // Unsupported header attachments reject the header, not a fabricated type layer.
        let offset = source.find("end").unwrap();
        assert!(output.file.items.iter().any(|item| {
            let span = output.file.span_table.get(item.span_id);
            matches!(item.value, Item::Error) && span.to_range().contains(&offset)
        }));
        assert_declares(&output.file, "later", source.find("later").unwrap());
    }
}
