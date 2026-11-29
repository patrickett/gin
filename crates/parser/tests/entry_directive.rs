//! `#entry` is the one recognised top-level directive; every other `#name` is rejected.
use ast::{FieldAttribute, Item, TypeBody, TypeMember};

const PROGRAM: &str = "#entry\nmain() in 0 to 255: return 0\n";

#[test]
fn entry_is_a_marker_item_before_the_binding() {
    let file = parser::parse_strict(PROGRAM).unwrap();
    assert!(matches!(file.items[0].value, Item::Entry));
    assert!(matches!(file.items[1].value, Item::Binding(_)));
    assert_eq!(
        file.span_table.get(file.items[0].span_id).extract(PROGRAM),
        "#entry"
    );
}

#[test]
fn entry_survives_blank_lines_and_comments_before_its_binding() {
    let source = "#entry\n\n-- the program\nmain() in 0 to 255: return 0\n";
    let file = parser::parse_strict(source).unwrap();
    assert!(matches!(file.items[0].value, Item::Entry));
    assert!(matches!(file.items[1].value, Item::Binding(_)));
}

#[test]
fn unknown_directives_are_unknown_compiler_queries() {
    for name in ["main", "inline", "Entry", "entryx", "size"] {
        let source = format!("#{name}\nmain() in 0 to 255: return 0\n");
        let diagnostics = parser::parse_strict(&source).unwrap_err();
        let text = format!("{diagnostics:?}");
        assert!(text.contains("UnknownCompilerQuery"), "{name}: {text}");
    }
}

#[test]
fn recovery_keeps_the_following_binding_after_an_unknown_directive() {
    let output = parser::parse("#inline\nmain() in 0 to 255: return 0\n").unwrap();
    assert!(
        output
            .file
            .items
            .iter()
            .any(|item| item.value == Item::Error)
    );
    assert!(
        output
            .file
            .items
            .iter()
            .any(|item| matches!(item.value, Item::Binding(_)))
    );
}

#[test]
fn a_bare_hash_and_trailing_tokens_are_rejected() {
    for source in [
        "#\nmain() in 0 to 255: return 0\n",
        "#entry main\n",
        "#entry 3\n",
    ] {
        assert!(parser::parse_strict(source).is_err(), "{source:?}");
    }
}

#[test]
fn the_todo_hole_is_still_an_expression() {
    let file = parser::parse_strict("main() in 0 to 255: return #todo\n").unwrap();
    assert!(matches!(file.items[0].value, Item::Binding(_)));
}

#[test]
fn a_directive_that_is_not_one_is_an_unknown_query() {
    for removed in ["#load\nf(): return\n", "#store\nf(): return\n"] {
        assert!(parser::parse_strict(removed).is_err(), "{removed}");
    }
    assert!(parser::parse_strict("#fetch\nf(): return\n").is_err());
}

#[test]
fn unchecked_is_a_marker_item_before_a_function_and_an_attribute_of_a_method() {
    let source = "#entry\n#unchecked\nmain() in 0 to 255: return 0\n";
    let file = parser::parse_strict(source).unwrap();
    assert!(matches!(file.items[0].value, Item::Entry));
    assert!(matches!(file.items[1].value, Item::Unchecked));
    assert!(matches!(file.items[2].value, Item::Binding(_)));
    assert_eq!(
        file.span_table.get(file.items[1].span_id).extract(source),
        "#unchecked"
    );

    let source = "Cell has\n    address Word\n    #unchecked\n    first(self ref) Word: return self.address\n";
    let file = parser::parse_strict(source).unwrap();
    let Item::Type(declaration) = &file.items[0].value else {
        panic!("type");
    };
    let TypeBody::Has(members) = &declaration.body.value else {
        panic!("has body");
    };
    let TypeMember::Binding(method) = &members[1].value else {
        panic!("method");
    };
    assert!(matches!(
        method.attributes[0].value,
        FieldAttribute::Unchecked { .. }
    ));
}
