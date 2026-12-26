use ast::{
    DomainBase, Expr, Item, RefinementPredicate, SourceFile, SyntaxNodeKind, TypeBody, TypeDomain,
};

const INT: &str = include_str!("fixtures/int_prelude.gin");
const BYTE: &str = include_str!("fixtures/byte_prelude.gin");
const HEAP: &str = include_str!("fixtures/box_storage_heap_backend.gin");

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

fn domain(file: &SourceFile) -> &TypeDomain {
    let Item::Type(declaration) = &file.items[0].value else {
        panic!("fixture begins with a type");
    };
    let TypeBody::Domain(domain) = &declaration.body.value else {
        panic!("fixture retains a domain");
    };
    &domain.value
}

fn check_range<'a>(file: &'a SourceFile, lower_text: &str, upper_text: &str) -> &'a TypeDomain {
    let domain = domain(file);
    let source = file.text.as_ref();
    assert_eq!(
        file.span_table
            .get(domain.in_keyword.unwrap())
            .extract(source),
        "in"
    );
    let DomainBase::Range {
        lower,
        to_keyword,
        upper,
    } = &domain.base.value
    else {
        panic!("written range");
    };
    assert_eq!(
        file.span_table.get(lower.span_id).extract(source),
        lower_text
    );
    assert_eq!(file.span_table.get(*to_keyword).extract(source), "to");
    assert_eq!(
        file.span_table.get(upper.span_id).extract(source),
        upper_text
    );
    domain
}

fn check_queries(file: &SourceFile, name: &str) {
    let source = file.text.as_ref();
    let domain = domain(file);
    let DomainBase::Range { to_keyword, .. } = &domain.base.value else {
        panic!("written range");
    };
    let joiners = domain.refinements.iter().map(|clause| clause.value.joiner);
    for (word, keywords) in [
        ("in", vec![domain.in_keyword.unwrap()]),
        ("to", vec![*to_keyword]),
        ("and", joiners.collect()),
    ] {
        let offsets: Vec<_> = source
            .match_indices(&format!(" {word} "))
            .map(|(offset, _)| offset + 1)
            .collect();
        assert_eq!(offsets.len(), keywords.len());
        for (keyword, offset) in keywords.into_iter().zip(offsets) {
            assert_written(file, keyword, word, offset);
            assert_eq!(owners(file, file.span_table.get(keyword)), [name]);
        }
    }
    let item = &file.items[0];
    let Item::Type(declaration) = &item.value else {
        panic!("type item first");
    };
    assert_eq!(declaration.name.value, name);
    assert_written(
        file,
        declaration.name.span_id,
        name,
        source.find(name).unwrap(),
    );
    assert_written(file, item.span_id, source.lines().next().unwrap(), 0);
}

#[test]
fn original_signed_int_declaration_keeps_sign_separate_from_digits() {
    // The rest of int_prelude uses the unsupported dotted method declaration form.
    let source = INT.split_inclusive('\n').next().unwrap();
    assert_eq!(
        source,
        "Int is in -9223372036854775808 to 9223372036854775807\n"
    );
    let file = parser::parse_strict(source).unwrap();
    assert_eq!(file.text.as_ref(), source);
    assert_eq!(file.items.len(), 1);
    let domain = check_range(&file, "-9223372036854775808", "9223372036854775807");
    assert!(domain.refinements.is_empty());
    let DomainBase::Range { lower, .. } = &domain.base.value else {
        unreachable!()
    };
    let Expr::Unary { operator, operand } = &lower.value else {
        panic!("sign must not be folded into a literal");
    };
    assert_eq!(file.span_table.get(operator.span_id).extract(source), "-");
    assert_eq!(
        file.span_table.get(operand.span_id).extract(source),
        "9223372036854775808"
    );
    assert!(matches!(operand.value, Expr::Literal(..)));
    assert_written(&file, operator.span_id, "-", source.find('-').unwrap());
    assert_eq!(
        owners(&file, file.span_table.get(operator.span_id)),
        ["Int"]
    );
    check_queries(&file, "Int");
}

#[test]
fn complete_byte_prelude_keeps_domain_and_extension_outline() {
    let file = parser::parse_strict(BYTE).expect("complete small real fixture");
    assert_eq!(file.text.as_ref(), BYTE);
    assert_eq!(file.items.len(), 2);
    assert!(check_range(&file, "0", "255").refinements.is_empty());
    check_queries(&file, "Byte");
    let types: Vec<_> = file
        .items
        .iter()
        .map(|item| {
            let Item::Type(declaration) = &item.value else {
                panic!("only types");
            };
            declaration.name.value.as_str()
        })
        .collect();
    assert_eq!(types, ["Byte", "Byte"]);
}

#[test]
fn original_mapped_address_retains_written_alignment_predicate() {
    // The complete heap fixture also contains unsupported ownership and control flow.
    let source = HEAP
        .split_inclusive('\n')
        .find(|line| line.starts_with("MappedAddress is "))
        .unwrap();
    assert_eq!(
        source,
        "MappedAddress is in 0 to 18446744073709551615 and self % 4096 = 0\n"
    );
    let file = parser::parse_strict(source).unwrap();
    assert_eq!(file.text.as_ref(), source);
    assert_eq!(file.items.len(), 1);
    let domain = check_range(&file, "0", "18446744073709551615");
    assert_eq!(domain.refinements.len(), 1);
    let clause = &domain.refinements[0].value;
    assert_eq!(file.span_table.get(clause.joiner).extract(source), "and");
    let RefinementPredicate::Expression(expression) = &clause.predicate.value else {
        panic!("explicit self predicate");
    };
    assert_eq!(
        file.span_table.get(expression.span_id).extract(source),
        "self % 4096 = 0"
    );
    let Expr::Binary {
        left,
        operator,
        right,
    } = &expression.value
    else {
        panic!("written equality");
    };
    assert_eq!(file.span_table.get(operator.span_id).extract(source), "=");
    assert_eq!(file.span_table.get(right.span_id).extract(source), "0");
    let Expr::Binary {
        left,
        operator,
        right,
    } = &left.value
    else {
        panic!("written remainder");
    };
    assert_eq!(file.span_table.get(left.span_id).extract(source), "self");
    assert_eq!(file.span_table.get(operator.span_id).extract(source), "%");
    assert_eq!(file.span_table.get(right.span_id).extract(source), "4096");
    check_queries(&file, "MappedAddress");
    assert!(matches!(&left.value, Expr::Name(name) if name == "self"));
    assert_written(&file, left.span_id, "self", source.find("self").unwrap());
    assert_eq!(
        owners(&file, file.span_table.get(left.span_id)),
        ["MappedAddress"]
    );
}
