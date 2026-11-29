//! Puts imports in order: the names of one `use` are sorted, `use` lines with nothing between
//! them are sorted among themselves, and those of them that name the same module become one.

use ast::{ImportSource, Item, SourceFile, SpanId, Spanned};

struct Statement {
    start: usize,
    end: usize,
    /// `use core.memory`, for a statement that only lists names of one module.
    module: Option<String>,
    names: Vec<String>,
    text: String,
}

fn text(source: &str, file: &SourceFile, span: SpanId) -> String {
    let span = file.span_table.get(span);
    source[span.start()..span.end()].to_owned()
}

fn statement(source: &str, file: &SourceFile, item: &Spanned<Item>) -> Option<Statement> {
    let Item::Import(import) = &item.value else {
        return None;
    };
    let span = file.span_table.get(item.span_id);
    let start = source[..span.start()].rfind('\n').map_or(0, |at| at + 1);
    let end = span.start() + source[span.start()..].find('\n')?;
    if span.end() > end || span.start() > start || !source[span.end()..end].trim().is_empty() {
        return None;
    }
    let entries = &import.entries;
    let plain = entries.iter().all(|entry| {
        let entry = &entry.value;
        matches!(entry.source.value, ImportSource::Current(_))
            && entry.members.is_empty()
            && entry.alias.is_none()
    });
    let listed: Vec<SpanId> = match entries.as_slice() {
        _ if plain => entries.iter().map(|entry| entry.span_id).collect(),
        [entry] if entry.value.alias.is_none() => {
            entry.value.members.iter().map(|m| m.span_id).collect()
        }
        _ => Vec::new(),
    };
    let (first, last) = match (listed.first(), listed.last()) {
        (Some(first), Some(last)) => (
            file.span_table.get(*first).start(),
            file.span_table.get(*last).end(),
        ),
        _ => (span.end(), span.end()),
    };
    let module = (first < span.end() && source[last..span.end()].trim().is_empty()).then(|| {
        source[span.start()..first]
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    });
    Some(Statement {
        start,
        end,
        names: listed.iter().map(|id| text(source, file, *id)).collect(),
        text: source[span.start()..span.end()].to_owned(),
        module,
    })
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
        lines.push(format!("{module} {}", names.join(", ")));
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
        let Item::Import(import) = &item.value else {
            continue;
        };
        for entry in &import.entries {
            let from = text(source, file, entry.value.source.span_id);
            let alias = entry
                .value
                .alias
                .as_ref()
                .map(|name| name.value.to_string());
            if entry.value.members.is_empty() {
                found.push(format!("{from} as {alias:?}"));
            }
            for member in &entry.value.members {
                let member = text(source, file, member.span_id);
                found.push(format!("{from} {member} as {alias:?}"));
            }
        }
    }
    let spaced = |entry: String| entry.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut found: Vec<String> = found.into_iter().map(spaced).collect();
    found.sort_unstable();
    found
}
