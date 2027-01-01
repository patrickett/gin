//! Helpers the tests of this crate share.

#![allow(dead_code)]
use ast::Binding;
use ast::Expr;
use ast::Expression;
use ast::Item;
use ast::MatchExpression;
use ast::SourceFile;
use ast::SpanId;
use ast::Statement;
use ast::SyntaxNodeKind;

pub fn assert_binding_at_first(file: &ast::SourceFile, name: &str) {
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

pub fn assert_missing_at(file: &ast::SourceFile, offset: usize) {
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

pub fn assert_written(file: &ast::SourceFile, span: ast::SpanId, text: &str, start: usize) {
    let span = file.span_table.get(span);
    assert_eq!(span.extract(&file.text), text);
    assert_eq!(span.start(), start);
}

pub fn binding(file: &SourceFile, index: usize) -> &Binding {
    let Item::Binding(binding) = &file.items[index].value else {
        panic!("expected binding");
    };
    binding
}

pub fn body(file: &SourceFile) -> &ast::Block {
    let Item::Binding(binding) = &file.items[0].value else {
        panic!("function")
    };
    let Expr::Block(block) = &binding.value.as_ref().unwrap().expression.value else {
        panic!("block body")
    };
    block
}

pub fn case(expression: &Expression) -> &MatchExpression {
    let Expr::Match(case) = &expression.value else {
        panic!("case: {expression:#?}")
    };
    case
}

pub fn declares(file: &SourceFile, name: &str) -> bool {
    file.items
        .iter()
        .any(|item| matches!(&item.value, Item::Binding(binding) if binding.name.value == name))
}

pub fn item_names(file: &ast::SourceFile) -> Vec<&str> {
    file.items
        .iter()
        .filter_map(|item| match &item.value {
            Item::Binding(binding) => Some(binding.name.value.as_str()),
            Item::Type(declaration) => Some(declaration.name.value.as_str()),
            _ => None,
        })
        .collect()
}

pub fn local(statement: &ast::Spanned<Statement>) -> &Binding {
    let Statement::Binding(binding) = &statement.value else {
        panic!("local binding");
    };
    binding
}

pub fn missing_at(file: &SourceFile, offset: usize) -> bool {
    file.syntax_nodes().iter().any(|(node, _)| {
        matches!(node.kind, SyntaxNodeKind::Expression(expression)
            if expression.value == Expr::Missing)
            && node.span.to_range() == (offset..offset)
    })
}

pub fn original_line<'a>(fixture: &'a str, expected: &str) -> &'a str {
    let line = fixture
        .split_inclusive('\n')
        .find(|line| line.trim_end() == expected)
        .expect("claimed original fixture line");
    assert_eq!(line.trim_end(), expected);
    line
}

pub fn outline(file: &SourceFile) -> Vec<&str> {
    file.items
        .iter()
        .filter_map(|item| match &item.value {
            Item::Binding(binding) => Some(binding.name.value.as_str()),
            Item::Type(declaration) => Some(declaration.name.value.as_str()),
            _ => None,
        })
        .collect()
}

/// Names of the bindings and types whose source contains `span`, outermost first.
pub fn owners(file: &ast::SourceFile, span: ast::Span) -> Vec<&str> {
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

pub fn returned(file: &SourceFile) -> &Expression {
    let Item::Binding(binding) = &file.items[0].value else {
        panic!("function")
    };
    let Expr::Block(block) = &binding.value.as_ref().unwrap().expression.value else {
        panic!("block body")
    };
    let Statement::Return(ret) = &block.statements.last().unwrap().value else {
        panic!("return")
    };
    ret.value.as_ref().unwrap()
}

pub fn spelling(file: &SourceFile, span: SpanId) -> &str {
    file.span_table.get(span).extract(&file.text)
}

pub fn text(file: &SourceFile, span: SpanId) -> &str {
    file.span_table.get(span).extract(&file.text)
}

pub fn value(file: &SourceFile, index: usize) -> &Expression {
    let Item::Binding(binding) = &file.items[index].value else {
        panic!("binding")
    };
    &binding.value.as_ref().unwrap().expression
}

pub fn written(file: &SourceFile, span: SpanId) -> (usize, &str) {
    let span = file.span_table.get(span);
    (span.start(), span.extract(&file.text))
}
