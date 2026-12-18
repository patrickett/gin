//! Puts imports in order: the names taken from a module, `core.memory use Region, carve`, are
//! sorted, such lines with nothing between them are sorted among themselves, and those of them
//! that name the same module become one.

use ast::{DestructurePattern, Item, PatternFields, SourceFile, SpanId, Spanned};

struct Statement {
    start: usize,
    end: usize,
    /// `core.memory`, for a statement that takes names from a module.
    module: Option<String>,
    names: Vec<String>,
    text: String,
}

fn text(source: &str, file: &SourceFile, span: SpanId) -> String {
    let span = file.span_table.get(span);
    source[span.start()..span.end()].to_owned()
}

/// Each binder of `core.memory use Region, text: Str` as written, with the field it renames.
fn entries(source: &str, file: &SourceFile, fields: &PatternFields) -> Vec<String> {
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
            source[start..end].to_owned()
        })
        .collect()
}

fn statement(source: &str, file: &SourceFile, item: &Spanned<Item>) -> Option<Statement> {
    let Item::Destructure(destructure) = &item.value else {
        return None;
    };
    let DestructurePattern::Fields(fields) = &destructure.pattern.value else {
        return None;
    };
    destructure.path()?;
    let span = file.span_table.get(item.span_id);
    let start = source[..span.start()].rfind('\n').map_or(0, |at| at + 1);
    let end = span.start() + source[span.start()..].find('\n')?;
    if span.end() > end || span.start() > start || !source[span.end()..end].trim().is_empty() {
        return None;
    }
    let module = text(source, file, destructure.value.span_id);
    Some(Statement {
        start,
        end,
        names: entries(source, file, fields),
        text: source[span.start()..span.end()].to_owned(),
        module: Some(module),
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

pub fn sort(source: &str, file: &SourceFile) -> String {
    let mut out = String::with_capacity(source.len());
    let mut written = 0;
    let mut run: Vec<Statement> = Vec::new();
    let flush = |run: &mut Vec<Statement>, out: &mut String, written: &mut usize| {
        let (Some(first), Some(last)) = (run.first(), run.last()) else {
            return;
        };
        out.push_str(&source[*written..first.start]);
        *written = last.end;
        out.push_str(&lines(run).join("\n"));
        run.clear();
    };
    for item in &file.items {
        let next = statement(source, file, item);
        let adjacent = match (&next, run.last()) {
            (Some(next), Some(last)) => next.start == last.end + 1,
            _ => false,
        };
        if !adjacent {
            flush(&mut run, &mut out, &mut written);
        }
        run.extend(next);
    }
    flush(&mut run, &mut out, &mut written);
    out.push_str(&source[written..]);
    out
}

/// Every name the file imports with where it comes from, in order of spelling: what `sort`
/// must leave as it was.
pub fn imported(source: &str, file: &SourceFile) -> Vec<String> {
    let mut found = Vec::new();
    for item in &file.items {
        let Item::Destructure(destructure) = &item.value else {
            continue;
        };
        let Some(fields) = destructure.pattern.value.fields() else {
            continue;
        };
        let from = text(source, file, destructure.value.span_id);
        for entry in entries(source, file, fields) {
            found.push(format!("{from} {entry}"));
        }
    }
    let spaced = |entry: String| entry.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut found: Vec<String> = found.into_iter().map(spaced).collect();
    found.sort_unstable();
    found
}
