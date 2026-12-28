use ast::{Item, SourceFile, Span};

/// Each top-level declaration's name, whole span and name span, in item order.
fn declarations(file: &SourceFile) -> Vec<(&str, Span, Span)> {
    file.items
        .iter()
        .filter_map(|item| {
            let name = match &item.value {
                Item::Binding(binding) => &binding.name,
                Item::Type(declaration) => &declaration.name,
                _ => return None,
            };
            Some((
                name.value.as_str(),
                file.span_table.get(item.span_id),
                file.span_table.get(name.span_id),
            ))
        })
        .collect()
}

#[test]
fn incomplete_main_body_keeps_top_level_declarations_visible() {
    let source = "find_user(id Int) Int: return id\nmain:\n    user := find_user(\n";
    let output = parser::parse(source).expect("incomplete source is recoverable");
    assert!(output.has_errors());
    let declarations = declarations(&output.file);
    assert_eq!(
        declarations.iter().map(|d| d.0).collect::<Vec<_>>(),
        ["find_user", "main"]
    );
    for ((name, _, name_span), item) in declarations.iter().zip(&output.file.items) {
        assert!(matches!(item.value, Item::Binding(_)));
        assert_eq!(name_span.start(), source.find(name).unwrap());
        assert_eq!(name_span.extract(source), *name);
    }
}

#[test]
fn duplicates_and_private_sections_keep_source_order_without_markers_or_expressions() {
    let source = "same := 1\nprivate\nsame() := 2\nsame Int\nsame()\n";
    let output = parser::parse(source).expect("parse completes");
    assert!(!output.has_errors());
    let declarations = declarations(&output.file);
    assert_eq!(declarations.len(), 3);
    assert_eq!(
        declarations.iter().map(|d| d.0).collect::<Vec<_>>(),
        ["same", "same", "same"]
    );
    assert_eq!(
        declarations
            .iter()
            .map(|d| d.1.extract(source))
            .collect::<Vec<_>>(),
        ["same := 1", "same() := 2", "same Int"]
    );
    assert!(
        declarations
            .windows(2)
            .all(|pair| pair[0].1.end() <= pair[1].1.start())
    );
    for (_, span, name_span) in declarations {
        assert!(output.file.items.iter().any(|item| {
            output.file.span_table.get(item.span_id) == span
                && matches!(item.value, Item::Binding(_))
        }));
        assert_eq!(name_span.start(), span.start());
        assert_eq!(name_span.extract(source), "same");
    }
}

#[test]
fn malformed_top_level_items_are_skipped_without_hiding_later_declarations() {
    let source = "first := 1\n    bad := 2\nlater := 3\n";
    let output = parser::parse(source).expect("syntax errors are recoverable");
    assert!(output.has_errors());
    assert!(
        output
            .file
            .items
            .iter()
            .any(|item| item.value == Item::Error)
    );
    assert_eq!(
        declarations(&output.file)
            .iter()
            .map(|d| d.0)
            .collect::<Vec<_>>(),
        ["first", "later"]
    );
}

#[test]
fn local_bindings_are_not_top_level_declarations() {
    let source = "main:\n    local := 1\n    return local\nlast := 2\n";
    let output = parser::parse(source).expect("parse completes");
    assert!(!output.has_errors());
    let declarations = declarations(&output.file);
    assert_eq!(
        declarations.iter().map(|d| d.0).collect::<Vec<_>>(),
        ["main", "last"]
    );
    assert!(matches!(output.file.items[0].value, Item::Binding(_)));
    assert_eq!(
        declarations[0].1.extract(source),
        "main:\n    local := 1\n    return local"
    );
}
