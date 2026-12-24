use ast::{
    Argument, Binding, Expr, Item, SourceFile, SpanId, Statement, SyntaxNodeKind, TypeBody,
    TypeMember,
};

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
fn body(binding: &Binding) -> &[ast::Spanned<Statement>] {
    let Expr::Block(block) = &binding.value.as_ref().unwrap().expression.value else {
        panic!("body");
    };
    &block.statements
}
fn local(statement: &ast::Spanned<Statement>) -> &Binding {
    let Statement::Binding(binding) = &statement.value else {
        panic!("local binding");
    };
    binding
}
fn item_name(file: &SourceFile, index: usize) -> (usize, &str) {
    match &file.items[index].value {
        Item::Binding(binding) => written(file, binding.name.span_id),
        Item::Type(declaration) => written(file, declaration.name.span_id),
        other => panic!("declaration: {other:?}"),
    }
}
fn binding(file: &SourceFile, index: usize) -> &Binding {
    let Item::Binding(binding) = &file.items[index].value else {
        panic!("binding");
    };
    binding
}
fn member(file: &SourceFile, index: usize) -> (&str, &Binding) {
    let Item::Type(declaration) = &file.items[0].value else {
        panic!("type");
    };
    let TypeBody::Has(members) = &declaration.body.value else {
        panic!("members");
    };
    let TypeMember::Binding(member) = &members[index].value else {
        panic!("member");
    };
    (&declaration.name.value, member)
}

#[test]
fn end_headers_sever_expression_lists_before_a_stray_close() {
    for header in ["next end: 2", "next end Item: 2"] {
        let source = format!("value := f(\n{header}\n)\nlater := 3\n");
        let output = parser::parse(&source).unwrap();
        assert!(output.has_errors());
        assert_eq!(outline(&output.file), ["value", "next", "later"]);
        let next = binding(&output.file, 1);
        let keyword = next.convention.as_ref().unwrap();
        assert_eq!(keyword.value, ast::BindingConvention::End);
        assert_eq!(
            written(&output.file, keyword.span_id),
            (source.find("end").unwrap(), "end")
        );
        assert_eq!(next.name.value, "next");
        assert!(parser::parse_strict(&source).is_err());
    }
}

#[test]
fn missing_close_preserves_all_supported_following_headers() {
    for header in [
        "next: 2",
        "next Int: 2",
        "next in Byte: 2",
        "next(value in Byte) is >= 0: return value",
        "next(x) Int: return 2",
        "next(\n    x Int\n) Int: return 2",
        "Next is Ready or Failed",
        "Next(element) has value element",
    ] {
        let source = format!("value := f(\n{header}\nlast := 3\n");
        let output = parser::parse(&source).unwrap();
        assert!(output.has_errors(), "{source}");
        let expected = if header.starts_with("Next") {
            "Next"
        } else {
            "next"
        };
        assert_eq!(
            outline(&output.file),
            ["value", expected, "last"],
            "{source}"
        );
        let offset = source
            .find(header.split(['(', ' ', ':']).next().unwrap())
            .unwrap();
        assert_eq!(item_name(&output.file, 1), (offset, expected));
        let first = output.file.span_table.get(output.file.items[0].span_id);
        assert!(first.end() <= offset);
        assert!(parser::parse_strict(&source).is_err());
    }
}

#[test]
fn recovery_restores_body_and_member_scopes_before_the_next_header() {
    let source = "\
Thing has
    read(self):
        value := f(
        next: 2
        return next
    field Int
main:
    value := g(
    local(x) Int: return x
    return local(1)
last := 4
";
    let output = parser::parse(source).unwrap();
    assert!(output.has_errors());
    assert_eq!(outline(&output.file), ["Thing", "main", "last"]);
    let (thing, read) = member(&output.file, 0);
    let next = local(&body(read)[1]);
    assert_eq!([thing, &read.name.value], ["Thing", "read"]);
    assert_eq!(
        written(&output.file, next.name.span_id),
        (source.find("next:").unwrap(), "next")
    );
    let (_, field) = member(&output.file, 1);
    assert_eq!(
        written(&output.file, field.name.span_id),
        (source.find("field Int").unwrap(), "field")
    );
    let main = binding(&output.file, 1);
    let nested = local(&body(main)[1]);
    assert_eq!(main.name.value, "main");
    assert_eq!(
        written(&output.file, nested.name.span_id),
        (source.find("local(x)").unwrap(), "local")
    );
}

#[test]
fn lower_indented_headers_close_the_old_scope_before_parsing() {
    for source in [
        "main:\n    value := f(\nnext: 2\nlast := 3\n",
        "main:\n    value := f(\n        arg Int\nnext: 2\nlast := 3\n",
        "Thing has\n    read(self):\n        value := f(\n    field Int\nlast := 3\n",
    ] {
        let output = parser::parse(source).unwrap();
        assert!(output.has_errors());
        let needle = if source.starts_with("Thing") {
            "field"
        } else {
            "next"
        };
        let name = if needle == "field" {
            let (thing, field) = member(&output.file, 1);
            assert_eq!(thing, "Thing");
            written(&output.file, field.name.span_id)
        } else {
            item_name(&output.file, 1)
        };
        assert_eq!(name, (source.find(needle).unwrap(), needle));
        assert_eq!(outline(&output.file).last(), Some(&"last"));
    }
}

#[test]
fn balanced_multiline_named_arguments_win_even_at_the_statement_indentation() {
    for source in [
        "value := f(\nlabel: 2\n)\nlast := 3\n",
        "main:\n    value := f(\n    label: 2\n    )\n    return value\nlast := 3\n",
        "value := f(\n    nested(\nlabel: 2\n    )\n)\nlast := 3\n",
        "f(\nname: 2\n)\n",
        "fn(\nname: 2\n): return name\n",
    ] {
        let file = parser::parse_strict(source).expect(source);
        assert!(file.syntax_nodes().iter().all(|(node, _)| !matches!(
            node.kind,
            SyntaxNodeKind::Binding(binding)
                if matches!(binding.name.value.as_str(), "name" | "label")
        )));
    }
}

#[test]
fn deeper_named_arguments_stay_inside_an_unfinished_call() {
    let source = "value := f(\n    label: 2\n    other: nested(\n        name: 3\n";
    let output = parser::parse(source).unwrap();
    assert!(output.has_errors());
    assert_eq!(outline(&output.file), ["value"]);
    let Item::Binding(binding) = &output.file.items[0].value else {
        panic!("binding survives");
    };
    let Expr::Call { arguments, .. } = &binding.value.as_ref().unwrap().expression.value else {
        panic!("call survives");
    };
    assert_eq!(arguments.value.len(), 2);
    assert!(
        matches!(&arguments.value[0].value, Argument::Named { name, .. } if name.value == "label")
    );
}

#[test]
fn tabs_and_comment_only_lines_do_not_change_the_recovery_owner_column() {
    let source =
        "main:\n\tvalue := f(\n        -- 🦀 comment\n\tnext: 2\n\treturn next\nlast := 3\n";
    let output = parser::parse(source).unwrap();
    assert!(output.has_errors());
    assert_eq!(outline(&output.file), ["main", "last"]);
    let next = local(&body(binding(&output.file, 0))[1]);
    assert_eq!(
        written(&output.file, next.name.span_id),
        (source.find("next:").unwrap(), "next")
    );
}

#[test]
fn many_unclosed_calls_and_colon_headers_do_not_accumulate_nesting_depth() {
    let source: String = (0..2_000)
        .map(|index| format!("f(\nx{index}: 2\n"))
        .collect();
    let options = parser::ParseOptions {
        limits: parser::ParseLimits {
            diagnostics_max: 3_000,
            ..Default::default()
        },
        ..Default::default()
    };
    let output = parser::parse_with_options(&source, options).unwrap();
    assert!(output.has_errors());
    assert_eq!(outline(&output.file).len(), 2_000);
}

#[test]
fn a_stray_close_after_a_hard_boundary_cannot_hide_an_earlier_declaration() {
    for hard_start in ["last := 2", "Last is Ready"] {
        let source = format!("value := f(\nnext: 1\n{hard_start}\n)\nafter := 3\n");
        let output = parser::parse(&source).unwrap();
        assert!(output.has_errors());
        let declarations = outline(&output.file);
        assert_eq!(&declarations[..2], ["value", "next"], "{source}");
        assert_eq!(declarations.last(), Some(&"after"));
        let offset = source.find("next:").unwrap();
        assert_eq!(item_name(&output.file, 1), (offset, "next"));
        assert!(
            output
                .file
                .span_table
                .get(output.file.items[0].span_id)
                .end()
                <= offset
        );
    }
}

#[test]
fn long_blank_runs_preserve_balanced_and_recovered_call_context() {
    let blank_lines = "\n".repeat(50_000);
    let complete = format!("value := f({blank_lines}label: 2\n)\nlast := 3\n");
    let file = parser::parse_strict(&complete).expect("balanced list with blank lines");
    assert_eq!(outline(&file), ["value", "last"]);
    let incomplete = format!("value := f(g({blank_lines}next: 2\nlast := 3\n");
    let output = parser::parse(&incomplete).unwrap();
    assert!(output.has_errors());
    assert_eq!(outline(&output.file), ["value", "next", "last"]);
    assert_eq!(
        item_name(&output.file, 1),
        (incomplete.find("next:").unwrap(), "next")
    );
}

/// A `name(...) where ...` header ends an unclosed expression list.
#[test]
fn missing_close_preserves_a_following_where_header() {
    let source = "value := f(\nnext() where 2 = 2: return 2\nlast := 3\n";
    let output = parser::parse(source).unwrap();
    assert!(output.has_errors());
    assert_eq!(outline(&output.file), ["value", "next", "last"]);
}
