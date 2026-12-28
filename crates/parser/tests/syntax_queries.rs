use ast::{
    Annotation, Argument, Binding, Expr, Expression, Item, SourceFile, SpanId, Statement,
    SyntaxNode, SyntaxNodeKind,
};

fn binding(file: &SourceFile, index: usize) -> &Binding {
    let Item::Binding(binding) = &file.items[index].value else {
        panic!("binding: {:?}", file.items[index])
    };
    binding
}

fn initializer(binding: &Binding) -> &Expression {
    &binding.value.as_ref().expect("value").expression
}

fn statements(binding: &Binding) -> &[ast::Spanned<Statement>] {
    let Expr::Block(block) = &initializer(binding).value else {
        panic!("block body of {}", binding.name.value)
    };
    &block.statements
}

fn local(binding: &Binding, index: usize) -> &Binding {
    let Statement::Binding(local) = &statements(binding)[index].value else {
        panic!("local")
    };
    local
}

fn returned(binding: &Binding, index: usize) -> &Expression {
    let Statement::Return(returned) = &statements(binding)[index].value else {
        panic!("return")
    };
    returned.value.as_ref().expect("returned value")
}

fn assert_written(file: &SourceFile, id: SpanId, start: usize, text: &str) {
    let span = file.span_table.get(id);
    assert_eq!(span.start(), start, "{text:?}");
    assert_eq!(span.extract(&file.text), text);
}

/// The names of the declarations enclosing an expression, outermost first.
fn owners<'a>(nodes: &[(SyntaxNode<'a>, Option<usize>)], expression: &Expression) -> Vec<&'a str> {
    let mut index = nodes.iter().position(|(node, _)| {
        matches!(node.kind, SyntaxNodeKind::Expression(found) if std::ptr::eq(found, expression))
    });
    assert!(index.is_some(), "expression is a syntax node");
    let mut names = Vec::new();
    while let Some(at) = index {
        match nodes[at].0.kind {
            SyntaxNodeKind::Binding(binding) => names.push(binding.name.value.as_str()),
            SyntaxNodeKind::TypeDeclaration(declaration) => {
                names.push(declaration.name.value.as_str());
            }
            _ => {}
        }
        index = nodes[at].1;
    }
    names.reverse();
    names
}

fn assert_nodes_nest(source: &str, file: &SourceFile) {
    let nodes = file.syntax_nodes();
    for (node, parent) in &nodes {
        assert!(source.get(node.span.to_range()).is_some());
        if let Some(parent) = *parent {
            let parent = nodes[parent].0.span;
            assert!(parent.start() <= node.span.start());
            assert!(node.span.end() <= parent.end());
        }
    }
}

#[test]
fn a_member_call_keeps_its_name_and_declaration_context() {
    let source = "\
--- café 🦀
find_user(id UserId) User:
    return users.lookup(id)

main:
    result := find_user(";
    let output = parser::parse(source).expect("incomplete source is recoverable");
    let snapshot = output.file.clone();
    let function = binding(&output.file, 0);
    assert_eq!(function.name.value, "find_user");
    let call = returned(function, 0);
    let Expr::Call { callee, .. } = &call.value else {
        panic!("call")
    };
    let Expr::Member { name, .. } = &callee.value else {
        panic!("member callee")
    };
    assert_eq!(name.value, "lookup");
    assert_written(
        &output.file,
        name.span_id,
        source.find("lookup").unwrap(),
        "lookup",
    );
    assert_eq!(owners(&output.file.syntax_nodes(), callee), ["find_user"]);
    assert_eq!(output.file, snapshot, "queries must not mutate syntax");
}

#[test]
fn an_unfinished_call_at_eof_keeps_arguments_and_outer_declarations() {
    for source in [
        "main:\n    result := find_user(",
        "main:\n    result := find_user(\n",
        "main:\n    result := find_user(\n        ",
    ] {
        let output = parser::parse(source).unwrap();
        assert!(output.has_errors());
        let main = binding(&output.file, 0);
        let result = local(main, 0);
        assert_eq!([&main.name.value, &result.name.value], ["main", "result"]);
        let Expr::Call { arguments, .. } = &initializer(result).value else {
            panic!("{source:?}")
        };
        let span = output.file.span_table.get(arguments.span_id);
        assert_eq!(span.start(), source.find('(').unwrap(), "{source:?}");
        assert_eq!(span.end(), source.len(), "{source:?}");
    }
}

#[test]
fn operators_members_and_argument_lists_keep_their_own_spans() {
    let source = "left+right\nbase.member\nf(x)\n";
    let file = parser::parse_strict(source).unwrap();
    let item = |index: usize| {
        let Item::Expression(expression) = &file.items[index].value else {
            panic!("expression item")
        };
        expression
    };
    let Expr::Binary {
        operator, right, ..
    } = &item(0).value
    else {
        panic!("expected written operator");
    };
    assert_eq!(operator.value, ast::BinaryOperator::Add);
    assert_written(&file, operator.span_id, source.find('+').unwrap(), "+");
    assert_eq!(right.value, Expr::Name("right".into()));
    assert_written(&file, right.span_id, source.find("right").unwrap(), "right");
    let Expr::Member { name, .. } = &item(1).value else {
        panic!("member")
    };
    assert_written(
        &file,
        item(1).span_id,
        source.find("base").unwrap(),
        "base.member",
    );
    assert_eq!(name.value, "member");
    assert_written(
        &file,
        name.span_id,
        source.find("member").unwrap(),
        "member",
    );
    let Expr::Call { arguments, .. } = &item(2).value else {
        panic!("call")
    };
    assert_written(&file, arguments.span_id, source.find("(x)").unwrap(), "(x)");
}

#[test]
fn zero_width_missing_arguments_stay_at_their_insertion_point() {
    for source in ["result := f(right: )", "result := f(right:"] {
        let output = parser::parse(source).unwrap();
        let offset = source.find(')').unwrap_or(source.len());
        let result = binding(&output.file, 0);
        assert_eq!(result.name.value, "result");
        let Expr::Call { arguments, .. } = &initializer(result).value else {
            panic!("call")
        };
        let Argument::Named { value, .. } = &arguments.value[0].value else {
            panic!("named argument")
        };
        assert_eq!(value.value, Expr::Missing);
        assert_eq!(
            output.file.span_table.get(value.span_id).to_range(),
            offset..offset
        );
        assert_eq!(owners(&output.file.syntax_nodes(), value), ["result"]);
    }
}

#[test]
fn incomplete_members_keep_the_receiver_without_fabricating_a_name() {
    let source = "value := receiver.";
    let output = parser::parse(source).unwrap();
    let value = binding(&output.file, 0);
    assert_eq!(value.name.value, "value");
    let expression = initializer(value);
    assert!(matches!(expression.value, Expr::IncompleteMember { .. }));
    assert_written(
        &output.file,
        expression.span_id,
        source.find("receiver").unwrap(),
        "receiver.",
    );
}

#[test]
fn parameter_and_named_argument_names_have_different_structural_context() {
    let source = "\
call(left Box(Int), right: 2) Int:
    return use_value(left, label: right)
";
    let file = parser::parse_strict(source).unwrap();
    assert_eq!(file.items.len(), 1);
    let call = binding(&file, 0);
    assert_eq!(call.name.value, "call");
    let parameter = &call.parameters.as_ref().unwrap().value[0].value;
    assert_eq!(parameter.name.value, "left");
    assert_written(
        &file,
        parameter.name.span_id,
        source.find("left").unwrap(),
        "left",
    );
    let Some(Annotation::Expression(annotation)) = parameter
        .annotation
        .as_ref()
        .map(|annotation| &annotation.value)
    else {
        panic!("parameter annotation")
    };
    let Expr::Call { arguments, .. } = &annotation.value else {
        panic!("applied annotation")
    };
    let Argument::Positional(element) = &arguments.value[0].value else {
        panic!("positional")
    };
    assert_eq!(element.value, Expr::Name("Int".into()));
    assert_written(&file, element.span_id, source.find("Int").unwrap(), "Int");
    let Expr::Call { arguments, .. } = &returned(call, 0).value else {
        panic!("returned call")
    };
    let Argument::Named { name, .. } = &arguments.value[1].value else {
        panic!("named argument")
    };
    assert_eq!(name.value, "label");
    assert_written(&file, name.span_id, source.find("label").unwrap(), "label");
}

#[test]
fn comments_and_rejected_items_do_not_fabricate_name_nodes() {
    let source =
        "-- module words\n#unsupported core\nmain:\n    -- inside words\n    return item\n";
    let output = parser::parse(source).unwrap();
    let file = &output.file;
    let nodes = file.syntax_nodes();
    let covering = |offset: usize| {
        nodes.iter().filter(move |(node, _)| {
            node.span.contains(offset)
                && matches!(
                    node.kind,
                    SyntaxNodeKind::Expression(_)
                        | SyntaxNodeKind::Binding(_)
                        | SyntaxNodeKind::TypeDeclaration(_)
                        | SyntaxNodeKind::Statement(_)
                        | SyntaxNodeKind::MatchArm(_)
                )
        })
    };
    assert_eq!(covering(source.find("words").unwrap()).count(), 0);
    let core = source.find("core").unwrap();
    assert_eq!(covering(core).count(), 0);
    assert!(
        file.items
            .iter()
            .any(|item| item.value == Item::Error
                && file.span_table.get(item.span_id).contains(core))
    );
    let inside = source.find("inside").unwrap();
    assert!(covering(inside).all(|(node, _)| !matches!(
        node.kind,
        SyntaxNodeKind::Expression(expression) if matches!(expression.value, Expr::Name(_))
    )));
    let owner = file
        .items
        .iter()
        .find(|item| file.span_table.get(item.span_id).contains(inside))
        .expect("the body comment is inside a declaration");
    assert!(matches!(&owner.value, Item::Binding(main) if main.name.value == "main"));
}

#[test]
fn a_callee_name_is_not_resolved_to_a_same_named_declaration() {
    let source = "lookup() Int: return 1\nmain:\n    result := lookup()\n";
    let file = parser::parse_strict(source).unwrap();
    let main = binding(&file, 1);
    let Expr::Call { callee, .. } = &initializer(local(main, 0)).value else {
        panic!("call")
    };
    assert_eq!(callee.value, Expr::Name("lookup".into()));
    assert_written(
        &file,
        callee.span_id,
        source.rfind("lookup").unwrap(),
        "lookup",
    );
    assert_eq!(owners(&file.syntax_nodes(), callee), ["main", "result"]);
    assert_ne!(callee.span_id, binding(&file, 0).name.span_id);
    assert_ne!(
        file.span_table.get(callee.span_id),
        file.span_table.get(binding(&file, 0).name.span_id)
    );
}

#[test]
fn every_utf8_edit_prefix_keeps_nodes_inside_their_parents() {
    let source = "--- café 🦀\nmain:\n    result := f(right: receiver.member)\n    return result\n";
    for end in (0..=source.len()).filter(|end| source.is_char_boundary(*end)) {
        let prefix = &source[..end];
        let file = parser::parse(prefix).unwrap().file;
        assert_nodes_nest(prefix, &file);
    }
}

#[test]
fn deeply_grouped_traversal_is_iterative_and_debug_does_not_dump_the_ast() {
    let source = format!("value := {}name{}", "(".repeat(100), ")".repeat(100));
    let file = parser::parse_strict(&source).unwrap();
    let nodes = file.syntax_nodes();
    let start = source.find("name").unwrap();
    let mut parent = nodes
        .iter()
        .position(|(node, _)| {
            matches!(node.kind, SyntaxNodeKind::Expression(expression)
                if expression.value == Expr::Name("name".into()))
                && node.span.start() == start
                && node.span.extract(&source) == "name"
        })
        .expect("innermost name");
    let mut depth = 0;
    while let Some(next) = nodes[parent].1 {
        parent = next;
        depth += 1;
    }
    assert!(depth > 100);
    assert!(format!("{nodes:?}").len() < 32 * 1024);
}

#[test]
fn declaration_operators_and_bare_return_keywords_keep_their_spans() {
    let source = "main:\n    value := 1\n    return\n";
    let file = parser::parse_strict(source).unwrap();
    let main = binding(&file, 0);
    assert_eq!(main.name.value, "main");
    let operator = &local(main, 0).value.as_ref().unwrap().operator;
    assert_eq!(operator.value, ast::BindingOperator::ColonEquals);
    assert_written(&file, operator.span_id, source.find(":=").unwrap(), ":=");
    let returned = &statements(main)[1];
    assert!(matches!(&returned.value, Statement::Return(returned) if returned.value.is_none()));
    assert_written(
        &file,
        returned.span_id,
        source.find("return").unwrap(),
        "return",
    );
}
