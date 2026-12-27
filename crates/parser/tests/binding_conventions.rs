use ast::{
    Annotation, Binding, BindingConvention, Expr, Expression, Item, SourceFile, SyntaxNodeKind,
    TypePrefixKind,
};

fn binding(file: &SourceFile, index: usize) -> &Binding {
    let Item::Binding(binding) = &file.items[index].value else {
        panic!("expected binding");
    };
    binding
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
        let offset = source.find("tx ").unwrap();
        let hit = file.node_at_offset(offset).unwrap();
        let local_binding = hit
            .ancestors
            .iter()
            .find_map(|node| match node.kind {
                SyntaxNodeKind::Binding(binding) if binding.name.value == "tx" => Some(binding),
                _ => None,
            })
            .expect("local declaration");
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
    for position in offset..offset + 3 {
        let hit = file.node_at_offset(position).unwrap();
        let SyntaxNodeKind::BindingConvention(keyword) = hit.node.kind else {
            panic!("expected binding convention: {hit:?}");
        };
        assert_eq!(keyword.value, BindingConvention::End);
        assert_eq!(hit.node.span.to_range(), offset..offset + 3);
        assert_eq!(file.span_table.get(keyword.span_id).extract(source), "end");
        let owners: Vec<_> = hit.declarations.iter().map(|owner| owner.name).collect();
        assert_eq!(owners, ["held"]);
        assert!(format!("{hit:?}").len() < 16_384);
    }
    let hit = file.node_at_offset(offset + 4).unwrap();
    assert!(
        matches!(hit.node.kind, SyntaxNodeKind::TypePrefixKeyword(keyword)
        if keyword.value == TypePrefixKind::Mut)
    );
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
        let hit = output
            .file
            .node_at_offset(source.find("end mut").unwrap())
            .unwrap();
        assert!(matches!(
            hit.node.kind,
            SyntaxNodeKind::BindingConvention(_)
        ));
        let hit = output
            .file
            .node_at_offset(source.find("later").unwrap())
            .unwrap();
        assert!(matches!(hit.node.kind, SyntaxNodeKind::Name("later")));
    }
    {
        let source = "x end mut";
        let output = parser::parse(source).unwrap();
        assert!(output.has_errors());
        let hit = output.file.node_at_offset(source.len()).unwrap();
        assert!(
            matches!(hit.node.kind, SyntaxNodeKind::Expression(expression)
            if expression.value == Expr::Missing)
        );
        assert_eq!(hit.node.span.start(), source.len());
    }
}

#[test]
fn malformed_binding_convention_groups_do_not_become_storage_prefixes() {
    for header in ["x end{g} Item", "f() end{g} Item"] {
        let source = format!("{header}\nlater := 2\n");
        let output = parser::parse(&source).unwrap();
        assert!(output.has_errors(), "{source}");
        assert!(parser::parse_strict(&source).is_err());
        let hit = output
            .file
            .node_at_offset(source.find("end").unwrap())
            .unwrap();
        // Unsupported header attachments reject the header, not a fabricated type layer.
        assert!(matches!(hit.node.kind, SyntaxNodeKind::Item(item)
            if matches!(item.value, Item::Error)));
        let hit = output
            .file
            .node_at_offset(source.find("later").unwrap())
            .unwrap();
        assert!(matches!(hit.node.kind, SyntaxNodeKind::Name("later")));
    }
}
