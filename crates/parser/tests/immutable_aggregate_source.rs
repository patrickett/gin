//! Source representation only: none of these assertions establish checked ownership or privacy.
use ast::{
    Annotation, Argument, Binding, DomainBase, Expr, Item, RefinementPredicate, SourceFile, SpanId,
    Statement, TypeBody, TypeMember,
};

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

const WINDOW: &str = concat!(
    "--- hé 🦀\n",
    "Window(element) has\n",
    "    payload element\n",
    "    lower in 0 to 16\n",
    "    upper in 0 to 16 where >= lower\n",
    "\n",
    "make_window(element Type, payload element,\n",
    "            lower in 0 to 16, upper in 0 to 16 where >= lower) Window(element):\n",
    "    return Window(payload: payload, lower: lower, upper: upper)\n",
    "\n",
    "rebuild_window(element Type, window Window(element)) Window(element):\n",
    "    window is Window(payload, lower, upper)\n",
    "    return Window(payload: payload, lower: lower, upper: upper)\n",
    "\n",
    "take_window(element Type, window Window(element)) element:\n",
    "    window is Window(payload, lower, upper)\n",
    "    return payload\n",
);

#[test]
fn actual_window_and_unrelated_names_retain_raw_source_roles() {
    for source in [
        WINDOW.to_owned(),
        WINDOW
            .replace("Window", "Parcel")
            .replace("window", "parcel")
            .replace("payload", "cargo")
            .replace("lower", "start")
            .replace("upper", "finish")
            .replace("element", "content"),
    ] {
        let file = parser::parse_strict(&source).unwrap();
        assert_eq!(outline(&file).len(), 4);
        let Item::Type(declaration) = &file.items[0].value else {
            panic!("aggregate");
        };
        assert_eq!(declaration.parameters.as_ref().unwrap().value.len(), 1);
        let TypeBody::Has(members) = &declaration.body.value else {
            panic!("fields");
        };
        assert_eq!(members.len(), 3);
        for member in members {
            let TypeMember::Binding(field) = &member.value else {
                panic!("ordinary field");
            };
            assert!(field.attributes.is_empty());
        }
        let TypeMember::Binding(upper) = &members[2].value else {
            panic!("upper field");
        };
        let Annotation::Domain { domain, .. } = &upper.annotation.as_ref().unwrap().value else {
            panic!("literal-bounded metadata");
        };
        assert!(matches!(domain.value.base.value, DomainBase::Range { .. }));
        assert_eq!(domain.value.refinements.len(), 1);
        let RefinementPredicate::ImplicitComparison { right, .. } =
            &domain.value.refinements[0].value.predicate.value
        else {
            panic!("cross-field refinement");
        };
        let TypeMember::Binding(lower) = &members[1].value else {
            panic!("lower field");
        };
        assert_eq!(right.value, Expr::Name(lower.name.value.clone()));
        for item in &file.items[2..] {
            let Item::Binding(function) = &item.value else {
                panic!("function");
            };
            let Expr::Block(body) = &function.value.as_ref().unwrap().expression.value else {
                panic!("body");
            };
            let Statement::Destructure(pattern) = &body.statements[0].value else {
                panic!("explicit pattern, not a call");
            };
            let fields = pattern
                .pattern
                .value
                .case()
                .unwrap()
                .fields
                .as_ref()
                .unwrap();
            assert_eq!(fields.binders.value.len(), 3);
            let item_span = file.span_table.get(item.span_id);
            for binder in &fields.binders.value {
                let span = file.span_table.get(binder.span_id);
                assert_eq!(span.extract(&source), binder.value);
                assert!(item_span.to_range().contains(&span.start()));
            }
            for (delimiter, spelling) in [(fields.open, "("), (fields.close, ")")] {
                assert_eq!(written(&file, delimiter).1, spelling);
            }
            assert_eq!(written(&file, pattern.keyword).1, "is");
            let Expr::Name(subject) = &pattern.value.value else {
                panic!("named subject");
            };
            assert_eq!(written(&file, pattern.value.span_id).1, subject);
        }
        let Item::Binding(make) = &file.items[1].value else {
            panic!("constructor body");
        };
        let Expr::Block(body) = &make.value.as_ref().unwrap().expression.value else {
            panic!("body");
        };
        let Statement::Return(returned) = &body.statements[0].value else {
            panic!("return");
        };
        let Expr::Call { arguments, .. } = &returned.value.as_ref().unwrap().value else {
            panic!("construction remains a call");
        };
        assert!(
            arguments
                .value
                .iter()
                .all(|argument| matches!(argument.value, Argument::Named { .. }))
        );
    }
}

#[test]
fn every_utf8_edit_prefix_and_modified_delimiter_remains_queryable() {
    for end in (0..=WINDOW.len()).filter(|end| WINDOW.is_char_boundary(*end)) {
        let source = &WINDOW[..end];
        let output = parser::parse(source).unwrap();
        for (node, _) in output.file.syntax_nodes() {
            assert!(source.get(node.span.to_range()).is_some());
        }
    }
    for source in [
        WINDOW.replacen("Window(element)", "Window(element", 1),
        WINDOW.replacen(
            "Window(payload, lower, upper)",
            "Window(payload, lower, upper",
            1,
        ),
        WINDOW.replacen("upper in", "#private upper in", 1),
    ] {
        let output = parser::parse(&source).unwrap();
        assert!(output.has_errors());
        assert!(parser::parse_strict(&source).is_err());
        for (node, _) in output.file.syntax_nodes() {
            assert!(source.get(node.span.to_range()).is_some());
        }
        assert!(outline(&output.file).contains(&"take_window"));
    }
}

#[test]
fn sequential_patterns_in_nested_bodies_keep_local_ancestry_and_source_order() {
    let source = concat!(
        "outer():\n",
        "    inner(value Parcel):\n",
        "        value is Parcel(child, limit)\n",
        "        child is Envelope(payload)\n",
        "        return payload\n",
        "    marker is Marker()\n",
        "    return\n",
        "later := 1\n",
    );
    let file = parser::parse_strict(source).unwrap();
    assert_eq!(outline(&file), ["outer", "later"]);
    let Item::Binding(outer) = &file.items[0].value else {
        panic!("outer");
    };
    let inner = local(&body(outer)[0]);
    assert_eq!([&outer.name.value, &inner.name.value], ["outer", "inner"]);
    let case = |statement: &ast::Spanned<Statement>| {
        let Statement::Destructure(pattern) = &statement.value else {
            panic!("pattern");
        };
        pattern.pattern.value.case().unwrap().clone()
    };
    let envelope = case(&body(inner)[1]);
    assert_eq!(
        written(&file, envelope.constructor.span_id),
        (source.find("Envelope").unwrap(), "Envelope")
    );
    let binder = &envelope.fields.as_ref().unwrap().binders.value[0];
    let offset = source.find("Envelope(payload)").unwrap() + "Envelope(".len();
    assert_eq!(written(&file, binder.span_id), (offset, "payload"));
    let marker = case(&body(outer)[1]);
    assert_eq!(
        written(&file, marker.constructor.span_id),
        (source.find("Marker").unwrap(), "Marker")
    );
}
