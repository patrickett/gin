//! Puts imports in order: the names taken from a module, `core.memory use Region, carve`, are
//! sorted, such lines with nothing between them are sorted among themselves, and those of them
//! that name the same module become one.

use ast::{
    DestructurePattern, Item, Leaves, PatternFields, SourceFile, SourceTokenKind, SpanId, Spanned,
};

struct Statement {
    start: usize,
    end: usize,
    /// `core.memory`, for a statement that takes names from a module.
    module: Option<String>,
    names: Vec<String>,
    text: String,
}

fn text(file: &SourceFile, span: SpanId) -> String {
    file.text_of_id(span).to_owned()
}

/// Each binder of `core.memory use Region, text: Str` as written, with the field it renames.
fn entries(file: &SourceFile, fields: &PatternFields) -> Vec<String> {
    fields
        .binders
        .value
        .iter()
        .zip(&fields.selectors)
        .map(|(binder, selector)| {
            let start = file.span_table.get(binder.span_id).start();
            let end = file
                .span_table
                .get(selector.as_ref().unwrap_or(binder).span_id)
                .end();
            file.text_of(ast::Span::new(start, end)).to_owned()
        })
        .collect()
}

/// An import statement alone on its line, from column 0: its tokens, with nothing before them
/// on the line and nothing but blanks after.
fn statement(file: &SourceFile, leaves: &Leaves, item: &Spanned<Item>) -> Option<Statement> {
    let Item::Destructure(destructure) = &item.value else {
        return None;
    };
    let DestructurePattern::Fields(fields) = &destructure.pattern.value else {
        return None;
    };
    destructure.path()?;
    let span = file.span_table.get(item.span_id);
    let range = leaves.within(span);
    let (first, last) = (range.start, range.end.checked_sub(1)?);
    let starts_line = first == 0 || leaves.get(first - 1)?.token.kind == SourceTokenKind::Newline;
    let unindented = leaves.leading(leaves.get(first)?).is_empty();
    let ends_line = leaves.get(last + 1)?.token.kind == SourceTokenKind::Newline
        && leaves
            .trailing(leaves.get(last)?)
            .iter()
            .all(|t| t.kind == ast::TriviaKind::Blank);
    if !(starts_line && unindented && ends_line) || leaves.has_newline_within(range) {
        return None;
    }
    Some(Statement {
        start: span.start(),
        end: leaves.get(last + 1)?.token.span.start(),
        names: entries(file, fields),
        text: file.text_of(span).to_owned(),
        module: Some(text(file, destructure.value.span_id)),
    })
}

/// `core.memory use Address, Region`.
/// `core.memory use Address, Region`; a line too long to stay one takes its names in
/// parentheses, `core.memory use (Address, Region)`, and the wrapper breaks inside them.
fn taken(names: &[&str], module: &str) -> String {
    let bare = format!("{module} use {}", names.join(", "));
    let width = crate::Options::default().width.unwrap_or(usize::MAX);
    if bare.chars().count() <= width {
        bare
    } else {
        format!("{module} use ({})", names.join(", "))
    }
}

fn lines(run: &[Statement]) -> Vec<String> {
    let mut modules: Vec<(&str, Vec<&str>)> = Vec::new();
    let mut lines = Vec::new();
    for statement in run {
        let Some(module) = &statement.module else {
            lines.push(statement.text.clone());
            continue;
        };
        let names = statement.names.iter().map(String::as_str);
        match modules.iter_mut().find(|(known, _)| known == module) {
            Some((_, listed)) => listed.extend(names),
            None => modules.push((module, names.collect())),
        }
    }
    for (module, mut names) in modules {
        names.sort_unstable();
        lines.push(taken(&names, module));
    }
    lines.sort_unstable();
    lines
}

pub fn sort(file: &SourceFile) -> String {
    let Some(leaves) = file.leaves() else {
        return file.text.to_string();
    };
    let mut edits: Vec<ast::Edit> = Vec::new();
    let mut run: Vec<Statement> = Vec::new();
    let flush = |run: &mut Vec<Statement>, edits: &mut Vec<ast::Edit>| {
        if let (Some(first), Some(last)) = (run.first(), run.last()) {
            edits.push(ast::Edit {
                span: ast::Span::new(first.start, last.end),
                text: lines(run).join("\n"),
            });
        }
        run.clear();
    };
    for item in &file.items {
        let next = statement(file, &leaves, item);
        let adjacent = match (&next, run.last()) {
            (Some(next), Some(last)) => next.start == last.end + 1,
            _ => false,
        };
        if !adjacent {
            flush(&mut run, &mut edits);
        }
        run.extend(next);
    }
    flush(&mut run, &mut edits);
    file.edited(&edits)
        .expect("runs of import lines do not overlap")
}

/// Every name the file imports with where it comes from, in order of spelling: what `sort`
/// must leave as it was.
pub fn imported(file: &SourceFile) -> Vec<String> {
    let mut found = Vec::new();
    for item in &file.items {
        let Item::Destructure(destructure) = &item.value else {
            continue;
        };
        let Some(fields) = destructure.pattern.value.fields() else {
            continue;
        };
        let from = text(file, destructure.value.span_id);
        for entry in entries(file, fields) {
            found.push(format!("{from} {entry}"));
        }
    }
    let spaced = |entry: String| entry.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut found: Vec<String> = found.into_iter().map(spaced).collect();
    found.sort_unstable();
    found
}
