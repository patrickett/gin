use ast::{Expr, Item, SourceFile, SyntaxNodeKind, TypeBody, TypeMember};

const SUM_TYPES: &str = include_str!("fixtures/type_sum_generic_payloads.gin");
const STORAGE: &str = include_str!("fixtures/box_storage_growth_copy_append.gin");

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

// These fixtures also contain unsupported ranges, ownership, and control flow. Select complete
// supported declarations from the original bytes, rather than rewriting them into lookalikes.
fn snippet<'a>(fixture: &'a str, start: &str, end: &str) -> &'a str {
    let start = fixture.find(start).expect("fixture start marker");
    let length = fixture[start..].find(end).expect("fixture end marker");
    assert!(length > 0);
    &fixture[start..start + length]
}

fn declaration(file: &SourceFile, index: usize) -> &ast::TypeDeclaration {
    let Item::Type(declaration) = &file.items[index].value else {
        panic!("expected real fixture type declaration");
    };
    declaration
}

#[test]
fn real_sum_type_snippet_retains_or_calls_extensions_and_queries() {
    let source = snippet(SUM_TYPES, "Error is Empty or Full\n", "Holder has\n");
    let file = parser::parse_strict(source).expect("supported sum type fixture snippet");
    assert_eq!(file.text.as_ref(), source);
    let types: Vec<_> = file
        .items
        .iter()
        .map(|item| {
            let Item::Type(declaration) = &item.value else {
                panic!("only types");
            };
            let written = file.span_table.get(declaration.name.span_id);
            (declaration.name.value.as_str(), written.extract(source))
        })
        .collect();
    assert_eq!(
        types,
        [
            ("Error", "Error"),
            ("Attempt", "Attempt"),
            ("Attempt", "Attempt"),
        ]
    );
    let TypeBody::Is(expression) = &declaration(&file, 1).body.value else {
        panic!("expected written sum expression");
    };
    let Expr::Binary { left, right, .. } = &expression.value else {
        panic!("expected written or");
    };
    assert!(matches!(left.value, Expr::Call { .. }));
    assert!(matches!(right.value, Expr::Call { .. }));
    let parameters = declaration(&file, 1).parameters.as_ref().unwrap();
    assert_eq!(parameters.value[0].value.name.value, "element");
    let Expr::Call { callee, .. } = &left.value else {
        unreachable!();
    };
    assert!(matches!(&callee.value, Expr::Name(name) if name == "Block"));
    assert_written(
        &file,
        callee.span_id,
        "Block",
        source.find("Block(element)").unwrap(),
    );
    assert_eq!(
        owners(&file, file.span_table.get(callee.span_id)),
        ["Attempt"]
    );
    let offset = source.find("return").unwrap();
    let statement = file
        .syntax_nodes()
        .into_iter()
        .find(|(node, _)| {
            matches!(node.kind, SyntaxNodeKind::Statement(_)) && node.span.start() == offset
        })
        .expect("return statement")
        .0;
    assert!(statement.span.extract(source).starts_with("return"));
    assert_eq!(owners(&file, statement.span), ["Attempt", "finish"]);
}

#[test]
fn real_generic_has_snippet_retains_fields_method_and_receiver() {
    let source = snippet(
        SUM_TYPES,
        "Block(element) has\n",
        "Error is Empty or Full\n",
    );
    let file = parser::parse_strict(source).expect("supported generic has fixture snippet");
    assert_eq!(file.items.len(), 1);
    let declaration = declaration(&file, 0);
    let TypeBody::Has(members) = &declaration.body.value else {
        panic!("expected fields and method");
    };
    let names: Vec<_> = members
        .iter()
        .map(|member| {
            let TypeMember::Binding(binding) = &member.value else {
                panic!("supported member must not recover");
            };
            binding.name.value.as_str()
        })
        .collect();
    assert_eq!(names, ["value", "count", "finish"]);
    let TypeMember::Binding(method) = &members[2].value else {
        unreachable!();
    };
    assert_eq!(
        method.parameters.as_ref().unwrap().value[0]
            .value
            .name
            .value,
        "self"
    );
    assert!(matches!(
        method.value.as_ref().unwrap().expression.value,
        Expr::Block(_)
    ));
    let TypeMember::Binding(count) = &members[1].value else {
        unreachable!();
    };
    let Some(ast::Annotation::Expression(expression)) = count
        .annotation
        .as_ref()
        .map(|annotation| &annotation.value)
    else {
        panic!("written field type");
    };
    let Expr::Call { callee, .. } = &expression.value else {
        panic!("type call");
    };
    assert!(matches!(&callee.value, Expr::Name(name) if name == "Count"));
    assert_written(
        &file,
        callee.span_id,
        "Count",
        source.find("Count(element)").unwrap(),
    );
    assert_eq!(
        owners(&file, file.span_table.get(callee.span_id)),
        ["Block", "count"]
    );
    assert_eq!(declaration.name.value, "Block");
}

#[test]
fn real_inline_method_line_retains_source_body_and_outline() {
    let source = STORAGE
        .split_inclusive('\n')
        .find(|line| line.starts_with("Marker has "))
        .expect("real inline Marker declaration");
    let file = parser::parse_strict(source).expect("supported inline method fixture line");
    assert_eq!(source, "Marker has release(self): return\n");
    assert_eq!(file.items.len(), 1);
    let TypeBody::Has(members) = &declaration(&file, 0).body.value else {
        panic!("inline has");
    };
    let TypeMember::Binding(release) = &members[0].value else {
        panic!("method");
    };
    let receiver = &release.parameters.as_ref().unwrap().value[0].value.name;
    assert_eq!(receiver.value, "self");
    assert_written(
        &file,
        receiver.span_id,
        "self",
        source.find("self").unwrap(),
    );
    assert_eq!(
        owners(&file, file.span_table.get(receiver.span_id)),
        ["Marker", "release"]
    );
    assert_eq!(declaration(&file, 0).name.value, "Marker");
    assert_written(&file, file.items[0].span_id, source.trim_end(), 0);
}
