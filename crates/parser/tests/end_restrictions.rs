use ast::{
    Annotation, Argument, Binding, BindingConvention, Convention, Expr, Item, SourceFile, SpanId,
    Statement, TypeBody, TypeMember, TypePrefixKind,
};

fn written(file: &SourceFile, span: SpanId) -> (usize, &str) {
    let span = file.span_table.get(span);
    (span.start(), span.extract(&file.text))
}
fn locals(function: &Binding) -> Vec<&Binding> {
    let Expr::Block(block) = &function.value.as_ref().unwrap().expression.value else {
        panic!("body");
    };
    block
        .statements
        .iter()
        .filter_map(|statement| match &statement.value {
            Statement::Binding(binding) => Some(binding.as_ref()),
            _ => None,
        })
        .collect()
}
fn declares_later(file: &SourceFile) -> bool {
    file.items.iter().any(|item| match &item.value {
        Item::Binding(binding) => binding.name.value == "later",
        Item::Type(declaration) => declaration.name.value == "later",
        _ => false,
    })
}

fn binding(file: &SourceFile, index: usize) -> &Binding {
    let Item::Binding(binding) = &file.items[index].value else {
        panic!("expected binding");
    };
    binding
}

#[test]
fn parameters_locals_and_neutral_headers_keep_written_end() {
    let source = concat!(
        "--- hé 🦀\n",
        "forward(tx end Transaction) Transaction: return tx\n",
        "root end Transaction: make()\n",
        "inferred end: make()\n",
        "header end\n",
        "work():\n",
        "    typed end Transaction: make()\n",
        "    local end: make()\n",
    );
    let file = parser::parse_strict(source).unwrap();
    let function = binding(&file, 0);
    assert!(function.convention.is_none());
    let parameter = &function.parameters.as_ref().unwrap().value[0].value;
    let convention = parameter.convention.as_ref().unwrap();
    assert_eq!(convention.value.keyword.value, Convention::End);
    assert!(convention.value.group.is_none());
    for index in 1..=3 {
        let binding = binding(&file, index);
        assert!(binding.parameters.is_none());
        assert_eq!(
            binding.convention.as_ref().unwrap().value,
            BindingConvention::End
        );
        assert!(binding.result_binder.is_none());
        assert_eq!(binding.annotation.is_some(), index == 1);
    }
    let mut keywords = vec![written(&file, convention.value.keyword.span_id)];
    let work = locals(binding(&file, 4));
    for binding in (1..=3).map(|index| binding(&file, index)).chain(work) {
        let convention = binding.convention.as_ref().unwrap();
        assert_eq!(convention.value, BindingConvention::End);
        keywords.push(written(&file, convention.span_id));
    }
    assert_eq!(keywords, source.match_indices("end").collect::<Vec<_>>());
    let header = binding(&file, 3);
    assert_eq!(header.name.value, "header");
    assert_eq!(written(&file, file.items[3].span_id).1, "header end");
    let span = file
        .span_table
        .get(header.convention.as_ref().unwrap().span_id);
    assert_eq!(
        span.to_range().end,
        source.find("header end").unwrap() + "header end".len()
    );
}

#[test]
fn absent_conventions_do_not_synthesize_owner_markers() {
    let file = parser::parse_strict(
        "forward(tx Transaction) Transaction: return tx\nlocal Transaction: make()\n",
    )
    .unwrap();
    assert!(binding(&file, 0).convention.is_none());
    assert!(binding(&file, 1).convention.is_none());
    assert!(
        binding(&file, 0).parameters.as_ref().unwrap().value[0]
            .value
            .convention
            .is_none()
    );
}

#[test]
fn explicit_results_and_fields_fail_at_end_and_recover() {
    for header in [
        "make() end Transaction",
        "make() result end Transaction",
        "Thing has make() end Transaction",
        "Thing has make() result end Transaction",
        "Thing has field end Transaction",
        "Thing has field end",
        "Thing has address end Pointer(Item)",
    ] {
        let source = format!("{header}\nlater := 2\n");
        let output = parser::parse(&source).unwrap();
        assert!(output.has_errors(), "{source}");
        assert!(parser::parse_strict(&source).is_err());
        assert_eq!(output.diagnostics[0].span.extract(&source), "end");
        assert_eq!(
            output.diagnostics[0].span.start(),
            source.find("end").unwrap()
        );
        assert!(declares_later(&output.file));
    }
}

#[test]
fn end_restrictions_remain_separate_from_annotation_type_prefixes() {
    for (spelling, kind) in [
        ("own", TypePrefixKind::Own),
        ("ref", TypePrefixKind::Ref),
        ("mut", TypePrefixKind::Mut),
    ] {
        let source = format!(
            "forward(tx end {spelling} Item) Item: return tx\n\
             root end {spelling} Item: make()\n\
             work():\n    local end {spelling} Item: make()\n"
        );
        let file = parser::parse_strict(&source).unwrap();
        let parameter = &binding(&file, 0).parameters.as_ref().unwrap().value[0].value;
        assert_eq!(
            parameter.convention.as_ref().unwrap().value.keyword.value,
            Convention::End
        );
        for annotation in [
            parameter.annotation.as_ref().unwrap(),
            binding(&file, 1).annotation.as_ref().unwrap(),
        ] {
            let Annotation::Expression(expression) = &annotation.value else {
                panic!("type annotation");
            };
            let Expr::PrefixedType(prefix) = &expression.value else {
                panic!("prefixed type");
            };
            assert_eq!(prefix.keyword.value, kind);
        }
        let work = locals(binding(&file, 2));
        let keywords: Vec<_> = [
            parameter.annotation.as_ref().unwrap(),
            binding(&file, 1).annotation.as_ref().unwrap(),
            work[0].annotation.as_ref().unwrap(),
        ]
        .into_iter()
        .map(|annotation| {
            let Annotation::Expression(expression) = &annotation.value else {
                panic!("type annotation");
            };
            let Expr::PrefixedType(prefix) = &expression.value else {
                panic!("prefixed type");
            };
            assert_eq!(prefix.keyword.value, kind);
            written(&file, prefix.keyword.span_id)
        })
        .collect();
        let expected: Vec<_> = source
            .match_indices(&format!("{spelling} Item"))
            .map(|(offset, _)| (offset, spelling))
            .collect();
        assert_eq!(keywords, expected);
    }
}

#[test]
fn malformed_restrictions_never_become_successful_annotations() {
    for header in [
        "tx end end Transaction",
        "tx own end Transaction",
        "tx end{group} Transaction",
        "tx end{ Transaction",
        "f(tx end end Transaction)",
        "f(tx own end Transaction)",
        "f(tx ref end Transaction)",
        "f(tx mut end Transaction)",
        "f(tx ref{group} end Transaction)",
        "f(tx end{group} Transaction)",
        "f(tx end{} Transaction)",
    ] {
        let source = format!("{header}\nlater := 2\n");
        let output = parser::parse(&source).unwrap();
        assert!(output.has_errors(), "{source}");
        assert!(parser::parse_strict(&source).is_err(), "{source}");
        assert!(declares_later(&output.file), "{source}");
    }
}

#[test]
fn multiline_end_parameters_remain_inside_the_parameter_list() {
    let source = "read(\n    tx end Transaction\n) Transaction: return tx\n";
    let file = parser::parse_strict(source).unwrap();
    let parameters = &binding(&file, 0).parameters.as_ref().unwrap().value;
    assert_eq!(parameters.len(), 1);
    assert_eq!(
        parameters[0]
            .value
            .convention
            .as_ref()
            .unwrap()
            .value
            .keyword
            .value,
        Convention::End
    );
}

#[test]
fn ordinary_end_identifiers_remain_names() {
    let source = concat!(
        "end := 1\n",
        "read(end Transaction) Transaction: return end\n",
        "value := object.end(end)\n",
        "named := f(\nend: 1\n)\n",
        "Thing has end Transaction\n",
    );
    let file = parser::parse_strict(source).unwrap();
    assert_eq!(binding(&file, 0).name.value, "end");
    assert!(
        binding(&file, 1).parameters.as_ref().unwrap().value[0]
            .value
            .convention
            .is_none()
    );
    let read = binding(&file, 1);
    let returned = {
        let Expr::Block(block) = &read.value.as_ref().unwrap().expression.value else {
            panic!("body");
        };
        let Statement::Return(returned) = &block.statements[0].value else {
            panic!("return");
        };
        returned.value.as_ref().unwrap()
    };
    let Expr::Call { callee, arguments } =
        &binding(&file, 2).value.as_ref().unwrap().expression.value
    else {
        panic!("method call");
    };
    let Expr::Member { name: method, .. } = &callee.value else {
        panic!("member");
    };
    let Argument::Positional(argument) = &arguments.value[0].value else {
        panic!("positional argument");
    };
    let Expr::Call { arguments, .. } = &binding(&file, 3).value.as_ref().unwrap().expression.value
    else {
        panic!("named call");
    };
    let Argument::Named { name: named, .. } = &arguments.value[0].value else {
        panic!("named argument");
    };
    let Item::Type(thing) = &file.items[4].value else {
        panic!("type");
    };
    let TypeBody::Has(members) = &thing.body.value else {
        panic!("members");
    };
    let TypeMember::Binding(field) = &members[0].value else {
        panic!("field");
    };
    for expression in [returned, argument] {
        assert_eq!(expression.value, Expr::Name("end".into()));
    }
    let names = [
        binding(&file, 0).name.span_id,
        read.parameters.as_ref().unwrap().value[0]
            .value
            .name
            .span_id,
        returned.span_id,
        method.span_id,
        argument.span_id,
        named.span_id,
        field.name.span_id,
    ]
    .map(|span| written(&file, span));
    assert_eq!(
        names.to_vec(),
        source.match_indices("end").collect::<Vec<_>>()
    );
}
