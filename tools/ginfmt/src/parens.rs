//! Drops the `()` of a function with no parameters where `name:` declares the same function:
//! a top-level function or a `has` method that has a `:` body.

use ast::{Binding, BindingOperator, Item, SourceFile, TypeBody, TypeMember};

use crate::verify;

/// Where the `()` of `binding` is written, when it can go.
fn redundant(source: &str, file: &SourceFile, binding: &Binding) -> Option<(usize, usize)> {
    let parameters = binding.parameters.as_ref()?;
    let body = binding.value.as_ref()?;
    // Further results and alternatives are read only after a written parameter list.
    let needed = !parameters.value.is_empty()
        || body.operator.value != BindingOperator::Colon
        || !binding.extra_results.is_empty()
        || !binding.alternatives.is_empty();
    if needed {
        return None;
    }
    let span = file.span_table.get(parameters.span_id);
    let inner = source[span.start()..span.end()]
        .strip_prefix('(')?
        .strip_suffix(')')?;
    inner.trim().is_empty().then(|| (span.start(), span.end()))
}

fn candidates(source: &str, file: &SourceFile) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let mut unchecked = false;
    for item in &file.items {
        match &item.value {
            Item::Unchecked => unchecked = true,
            Item::Entry => {}
            Item::Binding(binding) => {
                // `#unchecked` marks only a function written with its parameter list.
                if !std::mem::take(&mut unchecked) {
                    found.extend(redundant(source, file, binding));
                }
            }
            Item::Type(declaration) => {
                if let TypeBody::Has(members) = &declaration.body.value {
                    for member in members {
                        if let TypeMember::Binding(method) = &member.value {
                            found.extend(redundant(source, file, method));
                        }
                    }
                }
            }
            _ => unchecked = false,
        }
    }
    found
}

/// The tree of `source`, with a missing parameter list and an empty one reading alike.
fn shape(source: &str, file: &SourceFile) -> String {
    let mut shape = verify::fingerprint(source, file).replace("( ) ", "");
    let empty = "parameters: Some(Spanned { value: [], span_id: «» })";
    shape = shape.replace(empty, "parameters: None");
    shape
}

fn without(source: &str, spans: &[(usize, usize)]) -> String {
    let mut out = source.to_owned();
    for &(start, end) in spans.iter().rev() {
        // `f()in`: the name must not run into what follows. The printer settles the spacing.
        let glued = !out[end..].starts_with([' ', '\n', ':']);
        out.replace_range(start..end, if glued { " " } else { "" });
    }
    out
}

/// `source` without its redundant `()`. A removal that would change the tree is not made.
pub(crate) fn strip(source: &str, file: &SourceFile) -> Option<(String, SourceFile)> {
    let spans = candidates(source, file);
    if spans.is_empty() {
        return None;
    }
    let before = shape(source, file);
    let same = |spans: &[(usize, usize)]| {
        let out = without(source, spans);
        let after = verify::parse_clean(&out).ok()?;
        (shape(&out, &after) == before).then_some((out, after))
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
