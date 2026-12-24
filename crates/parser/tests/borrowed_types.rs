use ast::{
    Annotation, BinaryOperator, Convention, Expr, Item, SyntaxNodeKind, TypeBody, TypePrefixKind,
};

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

fn assert_binding_at_first(file: &ast::SourceFile, name: &str) {
    let start = file.text.find(name).unwrap();
    assert!(
        file.syntax_nodes().iter().any(|(node, _)| matches!(
            node.kind,
            SyntaxNodeKind::Binding(binding) if binding.name.value == name
                && file.span_table.get(binding.name.span_id).start() == start
                && file.span_table.get(binding.name.span_id).extract(&file.text) == name
        )),
        "{}",
        file.text
    );
}

fn assert_missing_at(file: &ast::SourceFile, offset: usize) {
    assert!(
        file.syntax_nodes().iter().any(|(node, _)| matches!(
            node.kind,
            SyntaxNodeKind::Expression(expression) if expression.value == Expr::Missing
                && node.span.start() == offset
                && node.span.end() == offset
        )),
        "{}",
        file.text
    );
}

fn item_names(file: &ast::SourceFile) -> Vec<&str> {
    file.items
        .iter()
        .filter_map(|item| match &item.value {
            Item::Binding(binding) => Some(binding.name.value.as_str()),
            Item::Type(declaration) => Some(declaration.name.value.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn borrowed_alias_is_source_syntax_without_resolution_or_lowering() {
    let source = "RefItem is ref Item\n";
    let file = parser::parse_strict(source).expect("a written borrowed type alias");
    assert_eq!(file.text.as_ref(), source);
    assert_eq!(item_names(&file), ["RefItem"]);
}

#[test]
fn convention_and_type_groups_remain_distinct_written_roles() {
    let source = "inspect(value ref{slot} mut{target.items} Item) ref{result} Item: return value\n";
    let file = parser::parse_strict(source).expect("grouped convention and borrowed types");
    let Item::Binding(binding) = &file.items[0].value else {
        panic!("written function");
    };
    let parameter = &binding.parameters.as_ref().unwrap().value[0].value;
    let convention = parameter.convention.as_ref().unwrap();
    assert_eq!(convention.value.keyword.value, Convention::Ref);
    assert_eq!(
        file.span_table.get(convention.span_id).extract(source),
        "ref{slot}"
    );
    assert_eq!(
        convention.value.group.as_ref().unwrap().value.components[0].value,
        "slot"
    );
    let Annotation::Expression(expression) = &parameter.annotation.as_ref().unwrap().value else {
        panic!("written parameter type");
    };
    let Expr::PrefixedType(borrowed) = &expression.value else {
        panic!("type constructor, not another convention");
    };
    assert_eq!(borrowed.keyword.value, TypePrefixKind::Mut);
    let components: Vec<_> = borrowed
        .group
        .as_ref()
        .unwrap()
        .value
        .components
        .iter()
        .map(|component| component.value.as_str())
        .collect();
    assert_eq!(components, ["target", "items"]);
    assert_eq!(borrowed.target.value, Expr::Name("Item".into()));
    assert_written(
        &file,
        convention.value.keyword.span_id,
        "ref",
        source.find("ref{slot}").unwrap(),
    );
    assert_written(
        &file,
        borrowed.keyword.span_id,
        "mut",
        source.find("mut{target").unwrap(),
    );
}

#[test]
fn borrowed_prefixes_do_not_expand_value_predicate_or_numeric_domain_grammar() {
    for rejected in [
        // A value is never written as a borrow (`a_value_is_never_written_as_a_borrow`); nor
        // does a borrowed type widen the predicate and domain grammars.
        "value Int and ref Item: 1",
        "value is ref Item: 1",
        "value in ref Item: 1",
        "T is in ref Item",
        "T is 0 to mut Item",
        "T is ref Item to limit",
        "T is Box(ref Item) to limit",
    ] {
        let source = format!("{rejected}\nlater := 2\n");
        let output = parser::parse(&source).unwrap();
        assert!(output.has_errors(), "{source}");
        assert!(parser::parse_strict(&source).is_err(), "{source}");
        assert_binding_at_first(&output.file, "later");
    }
}

#[test]
fn orphan_closes_do_not_hide_borrowed_fields_after_unfinished_value_calls() {
    for keyword in ["ref", "mut"] {
        let source = format!(
            "Thing has\n    broken := f(\n    field {keyword}{{arena}} Item\n\
             )\n    next Int\nlater := 1\n"
        );
        let output = parser::parse(&source).unwrap();
        assert!(output.has_errors());
        let offset = source.find("field").unwrap();
        let field = output
            .file
            .syntax_nodes()
            .into_iter()
            .find_map(|(node, _)| match node.kind {
                SyntaxNodeKind::Binding(binding) if binding.name.value == "field" => {
                    Some(binding.name.span_id)
                }
                _ => None,
            })
            .expect(&source);
        assert_written(&output.file, field, "field", offset);
        assert_eq!(
            owners(&output.file, output.file.span_table.get(field)),
            ["Thing", "field"]
        );
        assert_binding_at_first(&output.file, "later");
    }
}

#[test]
fn type_prefixes_nest_without_collapsing_and_follow_postfix_precedence() {
    let source = concat!(
        "Nested is ref{outer} mut{inner} Box(ref{argument} Item).Member\n",
        "Union is ref First or mut Second\n",
        "Grouped is ref (First or mut Second)\n",
        "Thing has field own ref Item, method(self ref, value own mut Item) ref mut Item\n",
    );
    let file = parser::parse_strict(source).unwrap();
    let Item::Type(declaration) = &file.items[0].value else {
        panic!("type");
    };
    let TypeBody::Is(expression) = &declaration.body.value else {
        panic!("alias");
    };
    let Expr::PrefixedType(first) = &expression.value else {
        panic!("outer");
    };
    let Expr::PrefixedType(second) = &first.target.value else {
        panic!("inner");
    };
    assert_eq!(first.keyword.value, TypePrefixKind::Ref);
    assert_eq!(second.keyword.value, TypePrefixKind::Mut);
    assert!(matches!(second.target.value, Expr::Member { .. }));
    let Item::Type(declaration) = &file.items[1].value else {
        panic!("type");
    };
    let TypeBody::Is(expression) = &declaration.body.value else {
        panic!("alias");
    };
    let Expr::Binary {
        left,
        operator,
        right,
    } = &expression.value
    else {
        panic!("union");
    };
    assert_eq!(operator.value, BinaryOperator::Or);
    assert!(matches!(left.value, Expr::PrefixedType(_)));
    assert!(matches!(right.value, Expr::PrefixedType(_)));
    let Item::Type(declaration) = &file.items[2].value else {
        panic!("type");
    };
    let TypeBody::Is(expression) = &declaration.body.value else {
        panic!("alias");
    };
    let Expr::PrefixedType(outer) = &expression.value else {
        panic!("borrow");
    };
    assert!(matches!(outer.target.value, Expr::Group(_)));
}

#[test]
fn group_paths_preserve_spacing_and_missing_parts_without_resolving_them() {
    let source = "f(x ref { arena . Items . values } mut { other } Item) ref{result} Item\n";
    let file = parser::parse_strict(source).unwrap();
    let Item::Binding(binding) = &file.items[0].value else {
        panic!("function");
    };
    let convention = binding.parameters.as_ref().unwrap().value[0]
        .value
        .convention
        .as_ref()
        .unwrap();
    let group = convention.value.group.as_ref().unwrap();
    assert_eq!(
        file.span_table.get(group.span_id).extract(source),
        "{ arena . Items . values }"
    );
    assert_eq!(group.value.components.len(), 3);
    assert!(group.value.close.is_some());
    for bad in [
        "f(x ref{} Item): return x",
        "f(x ref{Root} Item): return x",
        "f(x ref{self} Item): return x",
        "f(x ref{root.Self} Item): return x",
        "f(x ref{root..part} Item): return x",
        "f(x ref{root.} Item): return x",
        "f(x own{root} Item): return x",
        "Alias is ref @{root} Item",
        "Alias is own{root} Item",
    ] {
        let source = format!("{bad}\nlater := 2\n");
        let output = parser::parse(&source).unwrap();
        assert!(output.has_errors(), "{source}");
        assert_binding_at_first(&output.file, "later");
    }
}

#[test]
fn missing_group_closes_stop_at_parameter_and_header_boundaries() {
    for source in [
        "f(x ref{group, next Item): return next\nlater := 2\n",
        "f(x ref{group): return x\nlater := 2\n",
        "f() ref{group: return 1\nlater := 2\n",
        "Alias is ref{group\nNext has field Item\nlater := 2\n",
    ] {
        let output = parser::parse(source).unwrap();
        assert!(output.has_errors(), "{source}");
        assert_binding_at_first(&output.file, "later");
        assert!(parser::parse_strict(source).is_err());
    }
    for source in ["Alias is ref", "Alias is mut{group}", "f() ref{group}"] {
        let output = parser::parse(source).unwrap();
        assert_missing_at(&output.file, source.len());
    }
}

#[test]
fn reserved_group_words_are_retained_as_invalid_components_not_reinterpreted() {
    let mut paths = Vec::new();
    for keyword in lexer::TokenKind::KEYWORDS {
        paths.push(format!("g.{}", keyword.keyword().unwrap()));
    }
    for path in paths {
        let source = format!("Alias is ref{{{path}}} Item\nlater := 2\n");
        let output = parser::parse(&source).unwrap();
        assert!(output.has_errors());
        let Item::Type(declaration) = &output.file.items[0].value else {
            panic!("malformed group must not destroy the declaration: {source}");
        };
        let TypeBody::Is(expression) = &declaration.body.value else {
            panic!("alias");
        };
        let Expr::PrefixedType(borrowed) = &expression.value else {
            panic!("borrow");
        };
        let group = borrowed.group.as_ref().unwrap();
        assert!(group.value.close.is_some());
        let components: Vec<_> = group
            .value
            .components
            .iter()
            .map(|component| component.value.as_str())
            .collect();
        assert_eq!(components, path.split('.').collect::<Vec<_>>());
        assert_eq!(borrowed.target.value, Expr::Name("Item".into()));
        let word = group.value.components.last().unwrap();
        assert_written(
            &output.file,
            word.span_id,
            path.rsplit('.').next().unwrap(),
            source.find('}').unwrap() - word.value.len(),
        );
        let group_span = output.file.span_table.get(group.span_id);
        let word_span = output.file.span_table.get(word.span_id);
        assert!(group_span.start() < word_span.start() && word_span.end() < group_span.end());
    }
    let output = parser::parse("f(x ref{g.when}) Item: return x\n").unwrap();
    assert!(output.has_errors());
    assert!(matches!(output.file.items[0].value, Item::Binding(_)));
}

#[test]
fn a_value_is_never_written_as_a_borrow() {
    for (source, word) in [
        ("first(c ref Cell) ref Cell: ref c\n", "ref"),
        ("first(c mut Cell) mut Cell:\n    return mut c\n", "mut"),
        ("go(c mut Cell):\n    h: mut c\n    poke(h)\n", "mut"),
        ("go(c ref Cell):\n    look(ref c)\n", "ref"),
        (
            "go(table mut [Byte; 8]) Window: Window(len: 4, data: mut table.[0; 4])\n",
            "mut",
        ),
        ("go(values mut [Byte; 4]) mut Byte: mut values.[1]\n", "mut"),
    ] {
        let flaws = parser::parse_strict(source).unwrap_err();
        let expected = format!(
            "the type it is given to decides the loan, so write `{word}` in that parameter, result, field or binding type"
        );
        assert!(
            flaws.iter().any(|flaw| flaw.message.contains(&expected)),
            "{source}: {flaws:?}"
        );
    }
}
