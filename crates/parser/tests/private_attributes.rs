use ast::{FieldAttribute, Item, SourceFile, SpanId, TypeBody, TypeMember};

fn written(file: &SourceFile, span: SpanId) -> (usize, &str) {
    let span = file.span_table.get(span);
    (span.start(), span.extract(&file.text))
}

#[test]
fn private_attribute_is_a_parse_error() {
    for source in [
        "Thing has\n    #private\n    value Int\n",
        "#private\nvalue Int\n",
    ] {
        assert!(parser::parse(source).unwrap().has_errors(), "{source}");
        assert!(parser::parse_strict(source).is_err(), "{source}");
    }
}

#[test]
fn underscore_names_are_ordinary_fields() {
    let source = "Thing has\n    _value Int\n    next Int\n";
    let file = parser::parse_strict(source).unwrap();
    let Item::Type(declaration) = &file.items[0].value else {
        panic!("type")
    };
    let TypeBody::Has(members) = &declaration.body.value else {
        panic!("members")
    };
    assert_eq!(members.len(), 2);
    let TypeMember::Binding(field) = &members[0].value else {
        panic!("field")
    };
    assert_eq!(field.name.value, "_value");
    assert!(field.attributes.is_empty());
    assert!(field.is_private());
}

#[test]
fn standalone_attributes_preserve_order_and_punctuation_spans() {
    let source = "Thing has\n    #inline\n    #unchecked\n    poke(self ref) Int: return 1\n";
    let file = parser::parse_strict(source).unwrap();
    let Item::Type(declaration) = &file.items[0].value else {
        panic!("type")
    };
    let TypeBody::Has(members) = &declaration.body.value else {
        panic!("members")
    };
    let TypeMember::Binding(method) = &members[0].value else {
        panic!("method")
    };
    assert_eq!(method.attributes.len(), 2);
    let mut previous = 0;
    for (attribute, spelling) in method.attributes.iter().zip(["#inline", "#unchecked"]) {
        let span = file.span_table.get(attribute.span_id);
        assert_eq!(span.extract(source), spelling);
        assert!(span.start() >= previous);
        previous = span.end();
        let (FieldAttribute::Inline { hash, .. } | FieldAttribute::Unchecked { hash, .. }) =
            attribute.value
        else {
            panic!("attribute");
        };
        assert_eq!(file.span_table.get(hash).extract(source), "#");
    }
}

#[test]
fn unsupported_attachments_are_diagnosed() {
    for source in [
        "#inline\nvalue Int\n",
        "Thing has #inline value Int\n",
        "Thing has\n    #inline value Int\n",
        "Thing has\n    #inline\n    Other is Int\n",
        "Thing has\n    #inline\n",
        "Thing has\n    #inline(arg)\n    value Int\n",
        "Thing has\n    #phantom\n    value Int\n",
        "Thing has\n    #inline\n    receiver.field Int\n",
    ] {
        let output = parser::parse(source).unwrap();
        assert!(output.has_errors(), "{source}");
        assert!(parser::parse_strict(source).is_err(), "{source}");
    }
}

#[test]
fn dangling_attribute_does_not_attach_across_a_dedent() {
    let source = "Thing has\n    #inline\nlater := 1\n";
    let output = parser::parse(source).unwrap();
    assert!(output.has_errors());
    let Item::Binding(later) = &output.file.items[1].value else {
        panic!("later survives")
    };
    assert_eq!(later.name.value, "later");
    assert!(later.attributes.is_empty());
}

#[test]
fn attributed_method_recovers_after_an_unfinished_type_application() {
    let source =
        "Thing has\n    broken Int(\n    #inline\n    peek(self ref) Int: return 1\nlater := 2\n";
    let output = parser::parse(source).unwrap();
    assert!(output.has_errors());
    let Item::Type(declaration) = &output.file.items[0].value else {
        panic!("type");
    };
    let TypeBody::Has(members) = &declaration.body.value else {
        panic!("members");
    };
    let TypeMember::Binding(method) = &members[1].value else {
        panic!("method after broken type");
    };
    assert_eq!(method.name.value, "peek");
    assert_eq!(method.attributes.len(), 1);
    let FieldAttribute::Inline { keyword, .. } = method.attributes[0].value else {
        panic!("inline attribute");
    };
    assert_eq!(
        written(&output.file, keyword),
        (source.find("#inline").unwrap() + 1, "inline")
    );
    assert_eq!(declaration.name.value, "Thing");
    let Item::Binding(later) = &output.file.items[1].value else {
        panic!("later");
    };
    assert_eq!(later.name.value, "later");
}

#[test]
fn attribute_edit_prefixes_remain_recoverable() {
    let source =
        "Thing has\n    -- hé 🦀\n    #inline\n    peek(self ref) Int: return 1\nlater := 1\n";
    for end in 0..=source.len() {
        if !source.is_char_boundary(end) {
            continue;
        }
        let prefix = &source[..end];
        let output = parser::parse(prefix).unwrap();
        for diagnostic in &output.diagnostics {
            assert!(prefix.get(diagnostic.span.to_range()).is_some());
        }
    }
}

#[test]
fn commas_separate_field_attributes_like_newlines() {
    let comma = "Thing has\n    #inline, #unchecked\n    peek(self ref) Int: return 1\n";
    let lines = "Thing has\n    #inline\n    #unchecked\n    peek(self ref) Int: return 1\n";
    for source in [comma, lines] {
        let file = parser::parse_strict(source).unwrap();
        let Item::Type(declaration) = &file.items[0].value else {
            panic!("type")
        };
        let TypeBody::Has(members) = &declaration.body.value else {
            panic!("members")
        };
        let TypeMember::Binding(method) = &members[0].value else {
            panic!("method")
        };
        assert_eq!(method.attributes.len(), 2);
    }
}

#[test]
fn dangling_attribute_commas_are_rejected() {
    for source in [
        "Thing has\n    #inline,\n    peek(self ref) Int: return 1\n",
        "Thing has\n    #inline,, #unchecked\n    peek(self ref) Int: return 1\n",
    ] {
        assert!(parser::parse_strict(source).is_err(), "{source:?}");
    }
}

#[test]
fn an_unchecked_method_marker_is_its_own_keyword() {
    let source = "Thing has\n    #unchecked\n    poke(self ref) Int: return 1\n    #inline\n    peek(self ref) Int: return 1\n";
    let file = parser::parse_strict(source).unwrap();
    let Item::Type(declaration) = &file.items[0].value else {
        panic!("type")
    };
    let TypeBody::Has(members) = &declaration.body.value else {
        panic!("members")
    };
    let attribute = |index: usize| {
        let TypeMember::Binding(method) = &members[index].value else {
            panic!("method")
        };
        method.attributes[0].value.clone()
    };
    let FieldAttribute::Unchecked { keyword, .. } = attribute(0) else {
        panic!("unchecked");
    };
    assert_eq!(
        written(&file, keyword),
        (source.find("unchecked").unwrap(), "unchecked")
    );
    let FieldAttribute::Inline { keyword, .. } = attribute(1) else {
        panic!("inline");
    };
    assert_eq!(
        written(&file, keyword),
        (source.find("inline").unwrap(), "inline")
    );
}
