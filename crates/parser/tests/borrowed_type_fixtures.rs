//! Small source-only slices, not claims that the complete legacy fixtures parse.
use ast::{Annotation, Convention, Expr, Item, TypeBody, TypePrefixKind};

const BOX_STORAGE: &str = include_str!("fixtures/box_storage_core_box.gin");

#[test]
fn box_storage_fixture_preserves_ordinary_parameter_conventions() {
    for (line, expected) in [
        (
            "read(value ref Resource) Byte: return value.value",
            Convention::Ref,
        ),
        ("write(value mut Resource, next Byte):", Convention::Mut),
        (
            "move_box(value own Box(Resource)) Box(Resource): return value",
            Convention::Own,
        ),
    ] {
        // Select an exact existing line; do not parse or rewrite the full fixture.
        let source = BOX_STORAGE
            .lines()
            .find(|candidate| *candidate == line)
            .unwrap();
        // Keep write's original colon: removing it makes this look like a value call.
        // Its multiline body is omitted, so only that missing body is recovered.
        let output = parser::parse(source).expect(source);
        assert_eq!(output.has_errors(), source.ends_with(':'));
        if source.ends_with(':') {
            assert_eq!(output.diagnostics.len(), 1);
            assert_eq!(output.diagnostics[0].message, "expected an expression");
        }
        let file = output.file;
        let Item::Binding(binding) = &file.items[0].value else {
            panic!("expected fixture function");
        };
        let parameter = &binding.parameters.as_ref().unwrap().value[0].value;
        let convention = parameter.convention.as_ref().unwrap();
        assert_eq!(convention.value.keyword.value, expected);
        assert!(convention.value.group.is_none());
        let keyword = file.span_table.get(convention.value.keyword.span_id);
        assert_eq!(
            keyword.extract(source),
            match expected {
                Convention::Ref => "ref",
                Convention::Mut => "mut",
                Convention::Own => "own",
                Convention::End => "end",
            }
        );
        assert_eq!(file.span_table.get(convention.span_id), keyword);
        assert_eq!(keyword.start(), source.find('(').unwrap() + "(value ".len());
    }
}

#[test]
fn codegen_alias_snippets_preserve_written_borrowed_types() {
    // Exact alias lines from crates/codegen/tests/test_reference_pointer.rs.
    // Only these source-level aliases are tested, not pointer semantics or lowering.
    for (source, target) in [
        ("RefWord is ref Word\n", "Word"),
        ("RefAlias(x) is ref x\n", "x"),
    ] {
        let file = parser::parse_strict(source).expect(source);
        let Item::Type(declaration) = &file.items[0].value else {
            panic!("expected alias");
        };
        let TypeBody::Is(expression) = &declaration.body.value else {
            panic!("expected alias expression");
        };
        let Expr::PrefixedType(borrowed) = &expression.value else {
            panic!("expected written ref prefix");
        };
        assert_eq!(borrowed.keyword.value, TypePrefixKind::Ref);
        assert!(borrowed.group.is_none());
        assert!(matches!(&borrowed.target.value, Expr::Name(name) if name == target));
        assert_eq!(
            file.span_table.get(expression.span_id).extract(source),
            format!("ref {target}")
        );
        assert_keyword(&file, borrowed.keyword.span_id, source.find("ref").unwrap());
    }
}

#[test]
fn ownership_grouped_header_preserves_distinct_keyword_roles() {
    // Exact source from crates/parser/tests/ownership_parser_tests.rs.
    let source = "borrow(value ref{r} Entity) ref{r} Entity: return value\n";
    let file = parser::parse_strict(source).expect(source);
    let Item::Binding(binding) = &file.items[0].value else {
        panic!("expected function");
    };
    let convention = binding.parameters.as_ref().unwrap().value[0]
        .value
        .convention
        .as_ref()
        .unwrap();
    assert_eq!(convention.value.keyword.value, Convention::Ref);
    let Annotation::Expression(expression) = &binding.annotation.as_ref().unwrap().value else {
        panic!("expected return annotation");
    };
    let Expr::PrefixedType(borrowed) = &expression.value else {
        panic!("expected borrowed return type");
    };
    assert_eq!(borrowed.keyword.value, TypePrefixKind::Ref);
    for group in [
        convention.value.group.as_ref().unwrap(),
        borrowed.group.as_ref().unwrap(),
    ] {
        assert_eq!(file.span_table.get(group.span_id).extract(source), "{r}");
        assert_eq!(group.value.components.len(), 1);
        assert_eq!(group.value.components[0].value, "r");
        assert_eq!(file.span_table.get(group.value.open).extract(source), "{");
        assert_eq!(
            file.span_table
                .get(group.value.close.unwrap())
                .extract(source),
            "}"
        );
        let whole = file.span_table.get(group.span_id);
        assert_eq!(file.span_table.get(group.value.open).start(), whole.start());
        assert_eq!(
            file.span_table.get(group.value.close.unwrap()).end(),
            whole.end()
        );
        let span = file.span_table.get(group.value.components[0].span_id);
        assert_eq!(span.extract(source), "r");
        assert_eq!(span.start(), whole.start() + 1);
    }
    let groups: Vec<_> = source.match_indices('{').map(|(at, _)| at).collect();
    assert_eq!(groups.len(), 2);
    for (group, offset) in [
        convention.value.group.as_ref().unwrap(),
        borrowed.group.as_ref().unwrap(),
    ]
    .into_iter()
    .zip(groups)
    {
        assert_eq!(file.span_table.get(group.span_id).start(), offset);
    }
    let offsets: Vec<_> = source
        .match_indices("ref")
        .map(|(offset, _)| offset)
        .collect();
    assert_eq!(offsets.len(), 2);
    assert_keyword(&file, convention.value.keyword.span_id, offsets[0]);
    assert_keyword(&file, borrowed.keyword.span_id, offsets[1]);
}

#[test]
fn header_only_wrapper_preserves_nested_borrowed_types() {
    // Deliberately new header-only wrapper, not an existing fixture program.
    let source = "nested(value ref mut Item) ref Box(mut Item)\n";
    let file = parser::parse_strict(source).expect(source);
    let Item::Binding(binding) = &file.items[0].value else {
        panic!("expected header");
    };
    let parameter = &binding.parameters.as_ref().unwrap().value[0].value;
    assert_eq!(
        parameter.convention.as_ref().unwrap().value.keyword.value,
        Convention::Ref
    );
    let Annotation::Expression(expression) = &parameter.annotation.as_ref().unwrap().value else {
        panic!("expected parameter annotation");
    };
    let Expr::PrefixedType(inner) = &expression.value else {
        panic!("expected nested prefix");
    };
    assert_eq!(inner.keyword.value, TypePrefixKind::Mut);
    let Annotation::Expression(result) = &binding.annotation.as_ref().unwrap().value else {
        panic!("expected return annotation");
    };
    let Expr::PrefixedType(outer) = &result.value else {
        panic!("expected borrowed result");
    };
    assert_eq!(outer.keyword.value, TypePrefixKind::Ref);
    let Expr::Call { arguments, .. } = &outer.target.value else {
        panic!("expected type call");
    };
    let ast::Argument::Positional(argument) = &arguments.value[0].value else {
        panic!("expected positional type argument");
    };
    let Expr::PrefixedType(argument) = &argument.value else {
        panic!("expected borrowed argument");
    };
    assert_eq!(argument.keyword.value, TypePrefixKind::Mut);
    let refs: Vec<_> = source.match_indices("ref").map(|(at, _)| at).collect();
    let muts: Vec<_> = source.match_indices("mut").map(|(at, _)| at).collect();
    assert_eq!((refs.len(), muts.len()), (2, 2));
    let convention = parameter.convention.as_ref().unwrap();
    assert_keyword(&file, convention.value.keyword.span_id, refs[0]);
    assert_keyword(&file, outer.keyword.span_id, refs[1]);
    assert_keyword(&file, inner.keyword.span_id, muts[0]);
    assert_keyword(&file, argument.keyword.span_id, muts[1]);
}

fn assert_keyword(file: &ast::SourceFile, keyword: ast::SpanId, start: usize) {
    let span = file.span_table.get(keyword);
    assert_eq!(span.start(), start);
    assert_eq!(span.end(), start + 3);
    assert_eq!(span.extract(&file.text), &file.text[start..start + 3]);
}
