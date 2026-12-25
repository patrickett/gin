//! One-shot queries for agents and scripts: the language server's answers without the protocol.
//!
//! A target is a name (its first whole-word occurrence in the file) or `line:column`, one-based.
//! Answers are plain text, one finding per line, with paths and positions an editor can follow.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ast::SyntaxNodeKind;
use lsp_types::{DiagnosticSeverity, HoverContents, MarkedString, Position, Url};

use crate::analysis::{analyze, canonical};
use crate::diagnostics::convert;
use crate::hover::{HoverState, hover};
use crate::navigate::definition;
use crate::position::LineIndex;

pub const USAGE: &str = "usage: ginlsp check <file>\n       ginlsp hover <file> <name|line:col>\n       ginlsp definition <file> <name|line:col>\n       ginlsp symbols <file>";

pub fn run(args: &[String]) -> Result<String, String> {
    let [command, file, rest @ ..] = args else {
        return Err(USAGE.to_owned());
    };
    let path = canonical(Path::new(file));
    let text = std::fs::read_to_string(&path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    match (command.as_str(), rest) {
        ("check", []) => Ok(check(&path, &text)),
        ("symbols", []) => symbols(&text),
        ("hover", [target]) => hover_at(&path, &text, target),
        ("definition", [target]) => definition_at(&path, &text, target),
        _ => Err(USAGE.to_owned()),
    }
}

fn check(path: &Path, text: &str) -> String {
    let buffers = BTreeMap::from([(path.to_owned(), text.to_owned())]);
    let analysis = analyze(path, text, &buffers);
    let uri_of = |p: &Path| Url::from_file_path(p).ok();
    let mut lines = Vec::new();
    for (file, diagnostics) in convert(&analysis, path, &uri_of) {
        for d in diagnostics {
            let severity = match d.severity {
                Some(DiagnosticSeverity::ERROR) => "error",
                Some(DiagnosticSeverity::WARNING) => "warning",
                _ => "note",
            };
            let code = match &d.code {
                Some(lsp_types::NumberOrString::String(code)) => code.as_str(),
                _ => "",
            };
            lines.push(format!(
                "{}:{}:{}: {severity}[{code}]: {}",
                file.display(),
                d.range.start.line + 1,
                d.range.start.character + 1,
                d.message.replace('\n', "\n    "),
            ));
        }
    }
    if lines.is_empty() {
        "no diagnostics".to_owned()
    } else {
        lines.join("\n")
    }
}

fn symbols(text: &str) -> Result<String, String> {
    let output = parser::parse(text).map_err(|_| "the file does not parse".to_owned())?;
    let index = LineIndex::new(text);
    let mut lines = Vec::new();
    for symbol in crate::symbols::document_symbols(&output.file, text, &index) {
        lines.push(format!(
            "{}:{} {}",
            symbol.selection_range.start.line + 1,
            symbol.selection_range.start.character + 1,
            symbol.name
        ));
    }
    Ok(lines.join("\n"))
}

fn hover_at(path: &Path, text: &str, target: &str) -> Result<String, String> {
    let index = LineIndex::new(text);
    let offset = resolve(text, &index, target)?;
    let buffers = BTreeMap::from([(path.to_owned(), text.to_owned())]);
    let state = HoverState::with_buffers(&path.display().to_string(), text, &buffers);
    let found =
        hover(&state, text, &index, offset).ok_or_else(|| format!("nothing at {target}"))?;
    Ok(hover_text(found.contents))
}

fn hover_text(contents: HoverContents) -> String {
    let marked = |m: MarkedString| match m {
        MarkedString::String(s) => s,
        MarkedString::LanguageString(l) => l.value,
    };
    match contents {
        HoverContents::Scalar(m) => marked(m),
        HoverContents::Array(ms) => ms.into_iter().map(marked).collect::<Vec<_>>().join("\n\n"),
        HoverContents::Markup(m) => m.value,
    }
}

fn definition_at(path: &Path, text: &str, target: &str) -> Result<String, String> {
    let index = LineIndex::new(text);
    let offset = resolve(text, &index, target)?;
    let read = |p: &Path| std::fs::read_to_string(p).ok();
    let found = definition(path, text, offset, &read)
        .ok_or_else(|| format!("no definition of {target}"))?;
    let file: PathBuf = found
        .uri
        .to_file_path()
        .unwrap_or_else(|()| PathBuf::from(found.uri.path()));
    Ok(format!(
        "{}:{}:{}",
        file.display(),
        found.range.start.line + 1,
        found.range.start.character + 1
    ))
}

fn resolve(text: &str, index: &LineIndex, target: &str) -> Result<usize, String> {
    if let Some((line, column)) = target.split_once(':')
        && let (Ok(line), Ok(column)) = (line.parse::<u32>(), column.parse::<u32>())
    {
        if line == 0 || column == 0 {
            return Err("line and column are one-based".to_owned());
        }
        return Ok(index.offset(text, Position::new(line - 1, column - 1)));
    }
    let file = parser::parse(text)
        .map_err(|_| "the file does not parse".to_owned())?
        .file;
    if let Some(declared) = crate::symbols::declared(&file)
        .into_iter()
        .find(|d| d.name == target)
    {
        return Ok(declared.name_start);
    }
    file.syntax_nodes()
        .into_iter()
        .find_map(|(node, _)| match node.kind {
            SyntaxNodeKind::Name(name) if name == target => Some(node.span.start()),
            _ => None,
        })
        .ok_or_else(|| format!("no name `{target}` in the syntax tree"))
}
