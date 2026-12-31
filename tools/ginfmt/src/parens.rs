//! Drops the `()` of a function with no parameters where `name:` declares the same function:
//! a top-level function or a `has` method that has a `:` body.

use ast::{
    Annotation, Binding, BindingOperator, Edit, Expr, Item, SourceFile, SourceTokenKind, Span,
    TypeBody, TypeMember,
};

use crate::verify;

/// Where the `()` of `binding` is written, when it can go.
fn redundant(file: &SourceFile, binding: &Binding) -> Option<Span> {
    let parameters = binding.parameters.as_ref()?;
    let body = binding.value.as_ref()?;
    // Further results and alternatives are read only after a written parameter list, and without
    // one a binding given a function type is made machine code.
    let returns_function = matches!(&binding.annotation, Some(written)
        if matches!(&written.value, Annotation::Expression(expression)
            if matches!(expression.value, Expr::FunctionType { .. })));
    let needed = returns_function
        || !parameters.value.is_empty()
        || body.operator.value != BindingOperator::Colon
        || !binding.extra_results.is_empty()
        || !binding.alternatives.is_empty();
    if needed {
        return None;
    }
    let span = file.span_table.get(parameters.span_id);
    let first = file
        .tokens
        .partition_point(|token| token.span.start() < span.start());
    let written = file.tokens.get(first..first + 2)?;
    let empty = written[0].kind == SourceTokenKind::ParenOpen
        && written[1].kind == SourceTokenKind::ParenClose
        && written[0].span.start() == span.start()
        && written[1].span.end() == span.end();
    empty.then_some(span)
}

fn candidates(file: &SourceFile) -> Vec<Span> {
    let mut found = Vec::new();
    let mut unchecked = false;
    for item in &file.items {
        match &item.value {
            Item::Unchecked => unchecked = true,
            Item::Entry => {}
            Item::Binding(binding) => {
                // `#unchecked` marks only a function written with its parameter list.
                if !std::mem::take(&mut unchecked) {
                    found.extend(redundant(file, binding));
                }
            }
            Item::Type(declaration) => {
                if let TypeBody::Has(members) = &declaration.body.value {
                    for member in members {
                        if let TypeMember::Binding(method) = &member.value {
                            found.extend(redundant(file, method));
                        }
                    }
                }
            }
            _ => unchecked = false,
        }
    }
    found
}

/// The tree of `file`, with a missing parameter list and an empty one reading alike.
fn shape(file: &SourceFile) -> String {
    let mut shape = verify::fingerprint(file).replace("( ) ", "");
    let empty = "parameters: Some(Spanned { value: [], span_id: «» })";
    shape = shape.replace(empty, "parameters: None");
    shape
}

/// The edits that remove `spans`. `f()in`: the name must not run into the token that follows
/// without a blank, so that case leaves one; the printer settles the spacing.
fn removals(file: &SourceFile, spans: &[Span]) -> Vec<Edit> {
    spans
        .iter()
        .map(|span| {
            let next = file
                .tokens
                .partition_point(|token| token.span.start() < span.end());
            let glued = file.tokens.get(next).is_some_and(|token| {
                token.span.start() == span.end()
                    && !matches!(
                        token.kind,
                        SourceTokenKind::Newline | SourceTokenKind::Colon
                    )
            });
            Edit {
                span: *span,
                text: if glued { " " } else { "" }.to_owned(),
            }
        })
        .collect()
}

/// `file` without its redundant `()`, with the text it is written as. A removal that would
/// change the tree is not made.
pub(crate) fn strip(file: &SourceFile) -> Option<(String, SourceFile)> {
    let spans = candidates(file);
    if spans.is_empty() {
        return None;
    }
    let before = shape(file);
    let same = |spans: &[Span]| {
        let out = file.edited(&removals(file, spans))?;
        let after = verify::parse_clean(&out).ok()?;
        (shape(&after) == before).then_some((out, after))
    };
    if let Some(all) = same(&spans) {
        return Some(all);
    }
    let mut kept = Vec::new();
    let mut result = None;
    for span in spans {
        kept.push(span);
        match same(&kept) {
            Some(next) => result = Some(next),
            None => {
                kept.pop();
            }
        }
    }
    result
}
