//! Code actions: edits that resolve a diagnostic the checker already reported.
//!
//! An action is offered only when its edit leaves text that still parses; anything the edit
//! would break is left to the author.

use ginfmt::INDENT;
use std::collections::HashMap;

use ast::SyntaxNodeKind;
use ast::{ConditionalExpression, Expr, SourceFile, SourceTokenKind};
use lsp_types::{
    CodeAction, CodeActionKind, Diagnostic, NumberOrString, Range, TextEdit, Url, WorkspaceEdit,
};

use crate::position::LineIndex;

const FIX_ALL_KIND: &str = "source.fixAll.gin";
pub const REDUNDANT_RETURN: &str = "source-check-redundant-return";
const OMIT_RETURN_TITLE: &str = "Omit redundant `return`";

/// One edit of the file, with the title of the action it belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fix {
    pub edit: ast::Edit,
    pub title: &'static str,
}

/// The fix deleting the `return` keyword at byte `keyword`, and the blanks after it, when the
/// keyword is followed by its value on the same line.
pub fn omit_redundant_return(file: &SourceFile, keyword: usize) -> Option<Fix> {
    let leaves = file.leaves()?;
    let index = leaves.leaf_at(keyword)?;
    if leaves.get(index)?.token.kind != SourceTokenKind::Return
        || leaves.get(index + 1)?.token.kind == SourceTokenKind::Newline
    {
        return None;
    }
    Some(Fix {
        edit: leaves.remove_token(index)?,
        title: OMIT_RETURN_TITLE,
    })
}

/// The text of `file` with every fix applied, when no two fixes overlap and the result parses.
pub fn apply(file: &SourceFile, fixes: &[Fix]) -> Option<String> {
    let edits: Vec<ast::Edit> = fixes.iter().map(|fix| fix.edit.clone()).collect();
    let edited = file.edited(&edits)?;
    parser::parse_strict(&edited).is_ok().then_some(edited)
}

/// Quick fixes for `requested` (the diagnostics the client asks about), one fix for all of
/// `published` when more than one of them can be fixed together, rewrites of the code at
/// `range`, and one fix for all of `published` when `only` asks for source actions. With `only`,
/// just the actions of a kind it names, or of a kind below one it names, are returned.
pub fn code_actions(
    uri: &Url,
    text: &str,
    index: &LineIndex,
    range: Range,
    only: Option<&[CodeActionKind]>,
    requested: &[Diagnostic],
    published: &[Diagnostic],
) -> Vec<CodeAction> {
    let syntax = parser::parse(text).ok().map(|output| output.file);
    let mut actions: Vec<CodeAction> = requested
        .iter()
        .filter_map(|diagnostic| {
            let file = syntax.as_ref()?;
            let fix = fix_of(file, text, index, diagnostic)?;
            apply(file, std::slice::from_ref(&fix))?;
            Some(CodeAction {
                title: fix.title.to_owned(),
                kind: Some(CodeActionKind::QUICKFIX),
                diagnostics: Some(vec![diagnostic.clone()]),
                edit: Some(workspace_edit(
                    uri,
                    edits_of(text, index, std::slice::from_ref(&fix)),
                )),
                is_preferred: Some(true),
                ..CodeAction::default()
            })
        })
        .collect();
    let all: Vec<Fix> = syntax
        .iter()
        .flat_map(|file| {
            published
                .iter()
                .filter_map(|d| fix_of(file, text, index, d))
        })
        .collect();
    if all.len() > 1
        && !actions.is_empty()
        && syntax
            .as_ref()
            .is_some_and(|file| apply(file, &all).is_some())
    {
        actions.push(CodeAction {
            title: format!("Omit all {} redundant `return`s in this file", all.len()),
            kind: Some(CodeActionKind::QUICKFIX),
            edit: Some(workspace_edit(uri, edits_of(text, index, &all))),
            ..CodeAction::default()
        });
    }
    if only.is_some() {
        actions.extend(fix_all(uri, text, index, published, syntax.as_ref()));
    }
    if let Some((start, end, new_text)) =
        nested_when_to_chain(text, index.offset(text, range.start))
    {
        actions.push(CodeAction {
            title: "Convert nested `when` to a `when` chain".to_owned(),
            kind: Some(CodeActionKind::REFACTOR_REWRITE),
            edit: Some(workspace_edit(
                uri,
                vec![TextEdit {
                    range: index.range(text, start, end),
                    new_text,
                }],
            )),
            ..CodeAction::default()
        });
    }
    if let Some(only) = only {
        actions.retain(|action| {
            action
                .kind
                .as_ref()
                .is_some_and(|kind| only.iter().any(|wanted| includes(wanted, kind)))
        });
    }
    actions
}

/// The one action fixing every auto-fixable problem in `published`, when they apply together.
fn fix_all(
    uri: &Url,
    text: &str,
    index: &LineIndex,
    published: &[Diagnostic],
    file: Option<&SourceFile>,
) -> Option<CodeAction> {
    let file = file?;
    let fixes: Vec<Fix> = published
        .iter()
        .filter_map(|d| fix_of(file, text, index, d))
        .collect();
    if fixes.is_empty() {
        return None;
    }
    apply(file, &fixes)?;
    Some(CodeAction {
        title: "Fix all auto-fixable problems".to_owned(),
        kind: Some(CodeActionKind::new(FIX_ALL_KIND)),
        edit: Some(workspace_edit(uri, edits_of(text, index, &fixes))),
        ..CodeAction::default()
    })
}

/// Whether `kind` is `wanted` or a kind below it (`source.fixAll.gin` is below `source`).
fn includes(wanted: &CodeActionKind, kind: &CodeActionKind) -> bool {
    kind.as_str()
        .strip_prefix(wanted.as_str())
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

/// `when a then x else when b then y else z` around `offset`, as the byte range to replace and a
/// chain that tries the same conditions in the same order:
///
/// ```text
/// when
///     a then x
///     b then y
///            else z
/// ```
///
/// The outermost such conditional around `offset` is taken. `None` when there is none with at
/// least two arms, when a condition or value spans lines, when a comment is inside it, or when
/// the chain would not parse where the conditional is (inside brackets, say).
pub fn nested_when_to_chain(text: &str, offset: usize) -> Option<(usize, usize, String)> {
    let file = parser::parse_strict(text).ok()?;
    let (outer, span) = file.syntax_nodes().iter().find_map(|(node, _)| {
        let SyntaxNodeKind::Expression(expression) = node.kind else {
            return None;
        };
        let Expr::Conditional(case) = &expression.value else {
            return None;
        };
        let around = node.span.start() <= offset && offset <= node.span.end();
        (around && matches!(case.else_branch.value, Expr::Conditional(_)))
            .then_some((case.as_ref(), node.span))
    })?;
    let leaves = file.leaves()?;
    let node = leaves.within(span);
    if leaves.has_comment_within(node.clone()) {
        return None;
    }
    let single_line = |id| !leaves.has_newline_within(leaves.within(file.span_table.get(id)));
    let source = |id| file.text_of_id(id);
    let mut arms: Vec<(&str, &str)> = Vec::new();
    let mut case: &ConditionalExpression = outer;
    let mut lines = true;
    loop {
        lines &= single_line(case.condition.span_id) && single_line(case.then_branch.span_id);
        arms.push((
            source(case.condition.span_id),
            source(case.then_branch.span_id),
        ));
        match &case.else_branch.value {
            Expr::Conditional(next) => case = next,
            _ => break,
        }
    }
    lines &= single_line(case.else_branch.span_id);
    let otherwise = source(case.else_branch.span_id);
    if arms.len() < 2 || !lines {
        return None;
    }
    let base = file.text_of(leaves.indentation(node.start)?);
    let arm_indent = format!("{base}{}", " ".repeat(INDENT));
    let mut new_text = String::from("when\n");
    for (condition, value) in &arms {
        new_text.push_str(&format!("{arm_indent}{condition} then {value}\n"));
    }
    let under_then = arms
        .last()
        .map_or(0, |(condition, _)| condition.chars().count() + 1);
    new_text.push_str(&format!(
        "{arm_indent}{}else {otherwise}",
        " ".repeat(under_then)
    ));
    let edit = leaves.replace(node, new_text)?;
    let (start, end) = (edit.span.start(), edit.span.end());
    let edited = file.edited(std::slice::from_ref(&edit))?;
    is_chain_at(&parser::parse_strict(&edited).ok()?, start, arms.len())
        .then_some((start, end, edit.text))
}

fn is_chain_at(file: &SourceFile, start: usize, arms: usize) -> bool {
    file.syntax_nodes().iter().any(|(node, _)| {
        node.span.start() == start
            && matches!(node.kind, SyntaxNodeKind::Expression(expression)
                if matches!(&expression.value, Expr::Chain(chain) if chain.arms.len() == arms))
    })
}

/// The fix for `diagnostic` when it is a checker warning with one, at the position it reports.
fn fix_of(
    file: &SourceFile,
    text: &str,
    index: &LineIndex,
    diagnostic: &Diagnostic,
) -> Option<Fix> {
    if diagnostic.code != Some(NumberOrString::String(REDUNDANT_RETURN.to_owned())) {
        return None;
    }
    omit_redundant_return(file, index.offset(text, diagnostic.range.start))
}

fn edits_of(text: &str, index: &LineIndex, fixes: &[Fix]) -> Vec<TextEdit> {
    fixes
        .iter()
        .map(|fix| TextEdit {
            range: index.range(text, fix.edit.span.start(), fix.edit.span.end()),
            new_text: fix.edit.text.clone(),
        })
        .collect()
}

fn workspace_edit(uri: &Url, edits: Vec<TextEdit>) -> WorkspaceEdit {
    WorkspaceEdit {
        changes: Some(HashMap::from([(uri.clone(), edits)])),
        ..WorkspaceEdit::default()
    }
}

/// Whether `range` and `other` share any position (touching counts).
pub fn overlaps(range: &Range, other: &Range) -> bool {
    range.start <= other.end && other.start <= range.end
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str, word: &str) -> usize {
        text.find(word).unwrap()
    }

    fn delete(start: usize, end: usize) -> Fix {
        Fix {
            edit: ast::Edit {
                span: ast::Span::new(start, end),
                text: String::new(),
            },
            title: OMIT_RETURN_TITLE,
        }
    }

    fn parse(text: &str) -> SourceFile {
        parser::parse(text).unwrap().file
    }

    #[test]
    fn omitting_a_return_deletes_the_keyword_and_its_blanks() {
        let text = "f(n in 0 to 9) in 0 to 9:\n    m: n\n    return m\n";
        let file = parse(text);
        let fix = omit_redundant_return(&file, at(text, "return")).unwrap();
        assert_eq!(
            apply(&file, &[fix]).unwrap(),
            "f(n in 0 to 9) in 0 to 9:\n    m: n\n    m\n"
        );
    }

    #[test]
    fn a_value_on_the_next_line_is_not_a_fix() {
        let text = "f(n in 0 to 9) in 0 to 9:\n    return\n    n\n";
        assert_eq!(
            omit_redundant_return(&parse(text), at(text, "return")),
            None
        );
    }

    #[test]
    fn a_return_with_nothing_after_it_is_not_a_fix() {
        let text = "f(n in 0 to 9) in 0 to 9: return";
        assert_eq!(
            omit_redundant_return(&parse(text), at(text, "return")),
            None
        );
    }

    #[test]
    fn several_fixes_apply_together() {
        let text = "a(n in 0 to 9) in 0 to 9: return n\n\nb(n in 0 to 9) in 0 to 9: return n\n";
        let file = parse(text);
        let fixes: Vec<Fix> = text
            .match_indices("return")
            .map(|(at, _)| omit_redundant_return(&file, at).unwrap())
            .collect();
        assert_eq!(fixes.len(), 2);
        assert_eq!(
            apply(&file, &fixes).unwrap(),
            "a(n in 0 to 9) in 0 to 9: n\n\nb(n in 0 to 9) in 0 to 9: n\n"
        );
    }

    #[test]
    fn overlapping_fixes_are_rejected() {
        let text = "a(n in 0 to 9) in 0 to 9: return n\n";
        let start = at(text, "return");
        assert_eq!(
            apply(
                &parse(text),
                &[delete(start, start + 7), delete(start + 3, start + 7)]
            ),
            None
        );
    }

    #[test]
    fn touching_fixes_apply_together() {
        let text = "a(n in 0 to 9) in 0 to 9: return n\n";
        let start = at(text, "return");
        let split = [delete(start, start + 3), delete(start + 3, start + 7)];
        assert_eq!(
            apply(&parse(text), &split).unwrap(),
            "a(n in 0 to 9) in 0 to 9: n\n"
        );
    }

    #[test]
    fn a_result_that_does_not_parse_is_rejected() {
        let text = "f(n in 0 to 9) in 0 to 9: return n\n";
        let colon = at(text, ":");
        assert_eq!(apply(&parse(text), &[delete(colon, colon + 1)]), None);
    }

    #[test]
    fn a_fix_outside_the_text_is_rejected() {
        assert_eq!(
            apply(&parse("f(n in 0 to 9) in 0 to 9: n\n"), &[delete(0, 99)]),
            None
        );
    }
}
