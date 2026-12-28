use ast::{DestructurePattern, DestructureStatement, Expr, Item, SourceFile, SpanId, Statement};

fn imports(file: &SourceFile) -> Vec<&DestructureStatement> {
    file.items
        .iter()
        .filter_map(|item| match &item.value {
            Item::Destructure(destructure) => Some(destructure.as_ref()),
            _ => None,
        })
        .collect()
}

fn spelling(file: &SourceFile, span: SpanId) -> &str {
    file.span_table.get(span).extract(&file.text)
}

fn path(destructure: &DestructureStatement) -> Vec<String> {
    destructure
        .path()
        .unwrap()
        .into_iter()
        .map(|name| name.value)
        .collect()
}

#[test]
fn a_module_is_taken_apart_as_a_value_is() {
    let source = "core.string.utf8 use validate_utf8, Utf8Validation, Utf8Error\nvalue := 1\n";
    let output = parser::parse(source).unwrap();
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    let imports = imports(&output.file);
    assert_eq!(imports.len(), 1);
    assert_eq!(path(imports[0]), ["core", "string", "utf8"]);
    let names = imports[0].path().unwrap();
    assert_eq!(spelling(&output.file, names[2].span_id), "utf8");
    let DestructurePattern::Fields(fields) = &imports[0].pattern.value else {
        panic!("a module has no case to name");
    };
    assert_eq!(fields.binders.value.len(), 3);
    assert_eq!(fields.binders.value[1].value, "Utf8Validation");
    assert_eq!(output.file.items.len(), 2);
}

#[test]
fn a_renamed_name_is_written_as_a_pattern_renames_a_field() {
    let output = parser::parse("core use text: Str, Byte, Flag: Bool\n").unwrap();
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    let fields = imports(&output.file)[0].pattern.value.fields().unwrap();
    let named: Vec<(&str, &str)> = fields
        .named()
        .map(|(binder, field)| (binder.value.as_str(), field.value.as_str()))
        .collect();
    assert_eq!(named, [("text", "Str"), ("Byte", "Byte"), ("Flag", "Bool")]);
}

#[test]
fn a_file_of_the_module_is_named_by_its_path() {
    let output = parser::parse("core.memory.pointer use Address, Pointer\n").unwrap();
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    assert_eq!(
        path(imports(&output.file)[0]),
        ["core", "memory", "pointer"]
    );
}

#[test]
fn names_on_their_own_lines_stop_before_the_following_item() {
    let output = parser::parse("math use (\n    add\n    subtract: sub\n)\nvalue := 1\n").unwrap();
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    let imports = imports(&output.file);
    assert_eq!(
        imports[0]
            .pattern
            .value
            .fields()
            .unwrap()
            .binders
            .value
            .len(),
        2
    );
    assert_eq!(output.file.items.len(), 2);
}

#[test]
fn a_record_is_taken_apart_without_naming_its_type() {
    let file =
        parser::parse_strict("f(pair Pair) Int:\n    pair is (left, right)\n    left\n").unwrap();
    let Item::Binding(function) = &file.items[0].value else {
        panic!("function")
    };
    let Expr::Block(block) = &function.value.as_ref().unwrap().expression.value else {
        panic!("block")
    };
    let Statement::Destructure(destructure) = &block.statements[0].value else {
        panic!("destructure")
    };
    assert!(matches!(
        destructure.pattern.value,
        DestructurePattern::Fields(_)
    ));
}

#[test]
fn parentheses_without_a_binding_are_still_an_expression() {
    let file = parser::parse_strict("value := (1, 2)\nf(pair Pair) Int:\n    (pair)\n").unwrap();
    assert!(imports(&file).is_empty());
}

#[test]
fn malformed_imports_recover_at_following_declaration() {
    for malformed in [
        "math use as",
        "(add) :=",
        "math use add,, sub",
        "(add := math",
    ] {
        let source = format!("{malformed}\nvalue := 1\n");
        let output = parser::parse(&source).unwrap();
        assert!(output.has_errors(), "{source}");
        assert!(
            output.file.items.iter().any(|item| match &item.value {
                Item::Binding(binding) => binding.name.value == "value",
                _ => false,
            }),
            "{source}: {:?}",
            output.file.items
        );
    }
}

#[test]
fn import_names_keep_their_positions_without_fabricating_declarations() {
    let source = "core.string use Label: Text, parse\nThing is Int\n";
    let file = parser::parse_strict(source).unwrap();
    let fields = imports(&file)[0].pattern.value.fields().unwrap();
    let named: Vec<_> = fields.named().collect();
    let written = [
        ("Text", named[0].1),
        ("Label", named[0].0),
        ("parse", named[1].0),
    ];
    for (name, spelled) in written {
        assert_eq!(spelled.value, name);
        assert_eq!(spelling(&file, spelled.span_id), name);
        assert_eq!(
            file.span_table.get(spelled.span_id).start(),
            source.find(name).unwrap()
        );
    }
    let declared: Vec<_> = file
        .items
        .iter()
        .filter_map(|item| match &item.value {
            Item::Binding(binding) => Some(binding.name.value.as_str()),
            Item::Type(declaration) => Some(declaration.name.value.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(declared, ["Thing"]);
}

#[test]
fn every_import_edit_prefix_keeps_valid_spans() {
    let source = "core.café use (\n    Label: Text\n    parse\n)\nThing is Int\n";
    for end in 0..=source.len() {
        if !source.is_char_boundary(end) {
            continue;
        }
        let prefix = &source[..end];
        let output = parser::parse(prefix).expect("bounded import edit");
        let nodes = output.file.syntax_nodes();
        for (node, parent) in &nodes {
            assert!(prefix.get(node.span.to_range()).is_some());
            if let Some(parent) = *parent {
                assert!(nodes[parent].0.span.start() <= node.span.start());
                assert!(node.span.end() <= nodes[parent].0.span.end());
            }
        }
        for diagnostic in &output.diagnostics {
            assert!(prefix.get(diagnostic.span.to_range()).is_some());
        }
    }
}
