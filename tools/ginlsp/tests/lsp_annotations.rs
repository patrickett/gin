//! Annotation tests over `tests/lsp/*.gin`, driven in-process through `Server::handle`: what the
//! server says of files, packages, comments and columns. What hovering a part of the syntax says
//! is asked of a built tree, in `hover_trees`.
//!
//! Each `.gin` file is one test. An annotation is a `--` comment that asks the server about the
//! code on the nearest line above it that is not itself an annotation:
//!
//! - `-- ^ hover: <text>`: the hover markdown contains `<text>`. Repeat the line to check several.
//! - `-- ^ hover: null`: no hover. `-- ^ hover-not: <text>`: the markdown does not contain it.
//! - `-- ^ hover-range: L:C-L:C`: the exact hover range.
//! - `-- ^ def: L:C` or `-- ^ def: <relpath> L:C`: go-to-definition starts there. `def: null`: none.
//! - `-- ^ diag: <text>`: a diagnostic covering the target line contains `<text>`. `diag: null`: none.
//! - `-- clean`: no file of the test publishes a diagnostic.
//! - `... !gap <reason>`: a known failure. The test fails if the expectation starts to pass.
//! - `-- ^ hover` with no expectation asks a question. The test fails with the actual answer;
//!   `GIN_BLESS=1` writes the answer into the line. Blessing never changes other lines.
//!
//! The caret sits in the column it points at, counted in UTF-16 units as LSP counts them. A
//! caret cannot reach columns 0 and 1 after `--`, so `-- @N hover: ...` names the 1-based column
//! N. Positions in annotations are 1-based `L:C`, and a range's end is exclusive. Line numbers are
//! those of the file section, counted from the line after its `-- file:` header.
//!
//! `-- file: <relpath>` starts another file of the test. The text before the first one is
//! `main.gin`. `mod.flask` is written verbatim (its lines are not Gin) and makes a package.
//!
//! Column 0 inside a body: checked with `ginterpreter`, a `--` comment at column 0 between two
//! indented body lines does not end the body, so annotations need no indentation.
//!
//! Run `GIN_LSP_FILTER=<substring>` to run the files whose names contain it.

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Component, Path, PathBuf};

use ginlsp::server::Server;
use lsp_types::Url;
use serde_json::{Value, json};

const SUITE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/lsp");
const MAIN: &str = "main.gin";
const PACKAGE: &str = "mod.flask";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Hover,
    HoverNot,
    HoverRange,
    Def,
    Diag,
}

impl Kind {
    fn parse(word: &str) -> Option<Self> {
        match word {
            "hover" => Some(Self::Hover),
            "hover-not" => Some(Self::HoverNot),
            "hover-range" => Some(Self::HoverRange),
            "def" => Some(Self::Def),
            "diag" => Some(Self::Diag),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Hover => "hover",
            Self::HoverNot => "hover-not",
            Self::HoverRange => "hover-range",
            Self::Def => "def",
            Self::Diag => "diag",
        }
    }

    fn blessable(self) -> bool {
        matches!(self, Self::Hover | Self::Def | Self::Diag)
    }
}

enum Expect {
    Null,
    Text(String),
    Span([u32; 4]),
    At {
        file: Option<String>,
        line: u32,
        column: u32,
    },
}

struct Annotation {
    section: usize,
    line: usize,
    source: usize,
    target: u32,
    column: u32,
    kind: Kind,
    head: String,
    expect: Option<Expect>,
    gap: Option<String>,
}

struct Section {
    path: String,
    lines: Vec<String>,
    first: usize,
}

impl Section {
    fn text(&self) -> String {
        format!("{}\n", self.lines.join("\n"))
    }
}

struct Suite {
    sections: Vec<Section>,
    annotations: Vec<Annotation>,
    clean: bool,
}

enum Marker {
    Clean,
    Query {
        column: u32,
        head: String,
        query: String,
    },
}

enum Observed {
    Hover(Option<Value>),
    Definition(Option<Value>),
    Diagnostics(Vec<Value>),
}

struct Run {
    failures: Vec<String>,
    rewritten: Option<String>,
}

struct Session {
    server: Server,
    requests: i64,
    diagnostics: BTreeMap<String, Vec<Value>>,
}

fn utf16_len(text: &str) -> u32 {
    u32::try_from(text.encode_utf16().count()).expect("a line shorter than 4 GiB")
}

fn file_uri(root: &Path, path: &str) -> String {
    Url::from_file_path(root.join(path))
        .expect("an absolute path")
        .to_string()
}

fn relative(root: &Path, uri: &str) -> String {
    Url::parse(uri)
        .ok()
        .and_then(|url| url.to_file_path().ok())
        .and_then(|path| {
            path.strip_prefix(root)
                .ok()
                .map(|rest| rest.display().to_string())
        })
        .unwrap_or_else(|| uri.to_owned())
}

fn show_position(line: u32, column: u32) -> String {
    format!("{}:{}", line + 1, column + 1)
}

fn show_span(span: [u32; 4]) -> String {
    format!(
        "{}-{}",
        show_position(span[0], span[1]),
        show_position(span[2], span[3])
    )
}

fn position_of(text: &str) -> Result<(u32, u32), String> {
    let malformed = || format!("`{text}` is not a 1-based L:C position");
    let (line, column) = text.trim().split_once(':').ok_or_else(malformed)?;
    let line: u32 = line.trim().parse().map_err(|_| malformed())?;
    let column: u32 = column.trim().parse().map_err(|_| malformed())?;
    if line == 0 || column == 0 {
        return Err(format!("`{text}` is 1-based; line and column start at 1"));
    }
    Ok((line - 1, column - 1))
}

fn span_of(text: &str) -> Result<[u32; 4], String> {
    let (start, end) = text
        .split_once('-')
        .ok_or_else(|| format!("`{text}` is not an L:C-L:C range"))?;
    let (start_line, start_column) = position_of(start)?;
    let (end_line, end_column) = position_of(end)?;
    Ok([start_line, start_column, end_line, end_column])
}

fn expect_of(kind: Kind, text: &str) -> Result<Expect, String> {
    if text == "null" && matches!(kind, Kind::Hover | Kind::Diag | Kind::Def) {
        return Ok(Expect::Null);
    }
    match kind {
        Kind::Hover | Kind::HoverNot | Kind::Diag => Ok(Expect::Text(text.to_owned())),
        Kind::HoverRange => span_of(text).map(Expect::Span),
        Kind::Def => {
            let (file, position) = match text.rsplit_once(' ') {
                Some((file, position)) => (Some(file.trim().to_owned()), position),
                None => (None, text),
            };
            let (line, column) = position_of(position)?;
            Ok(Expect::At { file, line, column })
        }
    }
}

fn parse_query(query: &str) -> Result<(Kind, Option<String>, Option<String>), String> {
    let keyword_len = query
        .find(|c: char| !(c.is_ascii_lowercase() || c == '-'))
        .unwrap_or(query.len());
    let keyword = &query[..keyword_len];
    let kind = Kind::parse(keyword).ok_or_else(|| format!("unknown query `{query}`"))?;
    let after = query[keyword_len..].trim_start();
    let value = if let Some(value) = after.strip_prefix(':') {
        value
    } else if after.is_empty() || after.starts_with("!gap") {
        after
    } else {
        return Err(format!("expected `:` after `{keyword}`"));
    };
    let (text, gap) = match value.find("!gap") {
        Some(at) => {
            let reason = value[at + "!gap".len()..].trim();
            if reason.is_empty() {
                return Err("`!gap` needs a reason".to_owned());
            }
            (&value[..at], Some(reason.to_owned()))
        }
        None => (value, None),
    };
    let text = text.trim();
    Ok((kind, (!text.is_empty()).then(|| text.to_owned()), gap))
}

fn marker(line: &str) -> Result<Option<Marker>, String> {
    let Some(body) = line.trim_start().strip_prefix("--") else {
        return Ok(None);
    };
    let body = body.trim_start();
    if body.trim_end() == "clean" {
        return Ok(Some(Marker::Clean));
    }
    let start = line.len() - body.len();
    let (column, query_start) = if body.starts_with('^') {
        (utf16_len(&line[..start]), start + 1)
    } else if let Some(digits) = body
        .strip_prefix('@')
        .map(|after| after.chars().take_while(char::is_ascii_digit).count())
        .filter(|&digits| digits > 0)
    {
        let number: u32 = body[1..=digits]
            .parse()
            .map_err(|e| format!("bad column: {e}"))?;
        if number == 0 {
            return Err("`@0` is not a column; columns start at `@1`".to_owned());
        }
        (number - 1, start + 1 + digits)
    } else {
        return Ok(None);
    };
    let query = line[query_start..].trim_start();
    let keyword_len = query
        .find(|c: char| !(c.is_ascii_lowercase() || c == '-'))
        .unwrap_or(query.len());
    let keyword_end = line.len() - query.len() + keyword_len;
    Ok(Some(Marker::Query {
        column,
        head: line[..keyword_end].to_owned(),
        query: query.to_owned(),
    }))
}

fn is_annotation(line: &str) -> bool {
    marker(line).map_or(true, |found| found.is_some())
}

fn file_header(line: &str) -> Option<&str> {
    let body = line.trim_start().strip_prefix("--")?.trim_start();
    let path = body.strip_prefix("file:")?.trim();
    (!path.is_empty()).then_some(path)
}

fn split_sections(lines: &[String]) -> Vec<Section> {
    let mut sections = Vec::new();
    let mut current = Section {
        path: MAIN.to_owned(),
        lines: Vec::new(),
        first: 0,
    };
    let mut preamble = true;
    for (index, line) in lines.iter().enumerate() {
        match file_header(line) {
            Some(path) => {
                let next = Section {
                    path: path.to_owned(),
                    lines: Vec::new(),
                    first: index + 1,
                };
                let done = std::mem::replace(&mut current, next);
                if !preamble || done.lines.iter().any(|l| !l.trim().is_empty()) {
                    sections.push(done);
                }
                preamble = false;
            }
            None => current.lines.push(line.clone()),
        }
    }
    if !preamble || current.lines.iter().any(|l| !l.trim().is_empty()) {
        sections.push(current);
    }
    sections
}

fn relative_path(path: &str) -> bool {
    Path::new(path)
        .components()
        .all(|part| matches!(part, Component::Normal(_)))
}

fn parse(lines: &[String], label: &str) -> Result<Suite, String> {
    let sections = split_sections(lines);
    let mut seen = BTreeSet::new();
    for section in &sections {
        if !relative_path(&section.path) {
            return Err(format!(
                "{label}: `{}` is not a relative path inside the test",
                section.path
            ));
        }
        if !seen.insert(section.path.clone()) {
            return Err(format!("{label}: `{}` is declared twice", section.path));
        }
    }
    let mut annotations = Vec::new();
    let mut clean = false;
    for (section_index, section) in sections.iter().enumerate() {
        for (index, line) in section.lines.iter().enumerate() {
            let at = |message: String| format!("{label}:{}: {message}", section.first + index + 1);
            let Some(marked) = marker(line).map_err(&at)? else {
                continue;
            };
            if section.path == PACKAGE {
                return Err(at(format!(
                    "{PACKAGE} is verbatim; it takes no annotations"
                )));
            }
            let (column, head, query) = match marked {
                Marker::Clean => {
                    clean = true;
                    continue;
                }
                Marker::Query {
                    column,
                    head,
                    query,
                } => (column, head, query),
            };
            let (kind, value, gap) = parse_query(&query).map_err(&at)?;
            let expect = value
                .map(|text| expect_of(kind, &text))
                .transpose()
                .map_err(&at)?;
            let target = (0..index)
                .rev()
                .find(|&i| !is_annotation(&section.lines[i]))
                .ok_or_else(|| at("no line above this annotation".to_owned()))?;
            let width = utf16_len(&section.lines[target]);
            if column > width {
                return Err(at(format!(
                    "column {} is past the end of line {}",
                    column + 1,
                    target + 1
                )));
            }
            annotations.push(Annotation {
                section: section_index,
                line: index + 1,
                source: section.first + index,
                target: u32::try_from(target).expect("a line number"),
                column,
                kind,
                head,
                expect,
                gap,
            });
        }
    }
    Ok(Suite {
        sections,
        annotations,
        clean,
    })
}

impl Session {
    fn start(root: &Path, sections: &[Section]) -> Self {
        let mut session = Self {
            server: Server::default(),
            requests: 1,
            diagnostics: BTreeMap::new(),
        };
        let root_uri = Url::from_directory_path(root).expect("an absolute root");
        session.server.handle(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {"processId": null, "rootUri": root_uri, "capabilities": {}}
        }));
        session
            .server
            .handle(&json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}));
        for section in sections.iter().filter(|s| s.path.ends_with(".gin")) {
            let uri = file_uri(root, &section.path);
            session.server.handle(&json!({
                "jsonrpc": "2.0",
                "method": "textDocument/didOpen",
                "params": {"textDocument": {
                    "uri": uri, "languageId": "gin", "version": 1, "text": section.text()
                }}
            }));
        }
        for message in session.server.flush() {
            if message["method"] == "textDocument/publishDiagnostics" {
                let uri = message["params"]["uri"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                let list = message["params"]["diagnostics"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                session.diagnostics.insert(uri, list);
            }
        }
        session
    }

    fn request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.requests += 1;
        let id = self.requests;
        let replies = self.server.handle(&json!({
            "jsonrpc": "2.0", "id": id, "method": method, "params": params
        }));
        let reply = replies
            .into_iter()
            .find(|reply| reply["id"] == json!(id))
            .ok_or_else(|| format!("no reply to {method}"))?;
        match reply.get("error") {
            Some(error) => Err(format!("{method} failed: {error}")),
            None => Ok(reply["result"].clone()),
        }
    }
}

fn non_null(value: Value) -> Option<Value> {
    (!value.is_null()).then_some(value)
}

fn covers(diagnostic: &Value, line: u32) -> bool {
    let start = diagnostic["range"]["start"]["line"]
        .as_u64()
        .unwrap_or(u64::MAX);
    let end = diagnostic["range"]["end"]["line"].as_u64().unwrap_or(0);
    start <= u64::from(line) && u64::from(line) <= end
}

fn observe(
    session: &mut Session,
    kind: Kind,
    uri: &str,
    target: u32,
    column: u32,
) -> Result<Observed, String> {
    let text_document = json!({"uri": uri});
    let position = json!({"line": target, "character": column});
    match kind {
        Kind::Def => {
            let result = session.request(
                "textDocument/definition",
                json!({"textDocument": text_document, "position": position}),
            )?;
            Ok(Observed::Definition(non_null(result)))
        }
        Kind::Diag => Ok(Observed::Diagnostics(
            session
                .diagnostics
                .get(uri)
                .into_iter()
                .flatten()
                .filter(|d| covers(d, target))
                .cloned()
                .collect(),
        )),
        Kind::Hover | Kind::HoverNot | Kind::HoverRange => {
            let result = session.request(
                "textDocument/hover",
                json!({"textDocument": text_document, "position": position}),
            )?;
            Ok(Observed::Hover(non_null(result)))
        }
    }
}

fn markdown(hover: &Value) -> String {
    hover["contents"]["value"]
        .as_str()
        .map_or_else(|| hover["contents"].to_string(), str::to_owned)
}

fn span_of_range(range: &Value) -> Option<[u32; 4]> {
    let number = |v: &Value| v.as_u64().and_then(|n| u32::try_from(n).ok());
    Some([
        number(&range["start"]["line"])?,
        number(&range["start"]["character"])?,
        number(&range["end"]["line"])?,
        number(&range["end"]["character"])?,
    ])
}

fn position_text(location: &Value) -> String {
    let line = location["range"]["start"]["line"].as_u64().unwrap_or(0);
    let column = location["range"]["start"]["character"]
        .as_u64()
        .unwrap_or(0);
    show_position(line as u32, column as u32)
}

fn located(root: &Path, uri: &str, location: &Value) -> String {
    format!("{} {}", relative(root, uri), position_text(location))
}

fn check_hover(kind: Kind, expect: &Expect, hover: Option<&Value>) -> Result<(), String> {
    let markdown = hover.map(markdown);
    let range = hover.and_then(|h| span_of_range(&h["range"]));
    let shown = |markdown: &Option<String>| match markdown {
        Some(md) => format!("{md:?}"),
        None => "no hover".to_owned(),
    };
    match (kind, expect) {
        (Kind::Hover, Expect::Null) => match markdown {
            None => Ok(()),
            Some(md) => Err(format!("expected no hover, got: {md:?}")),
        },
        (Kind::Hover, Expect::Text(text)) => match &markdown {
            Some(md) if md.contains(text.as_str()) => Ok(()),
            _ => Err(format!(
                "expected to contain {text:?}, got: {}",
                shown(&markdown)
            )),
        },
        (Kind::HoverNot, Expect::Text(text)) => match &markdown {
            Some(md) if md.contains(text.as_str()) => {
                Err(format!("expected not to contain {text:?}, got: {md:?}"))
            }
            _ => Ok(()),
        },
        (Kind::HoverRange, Expect::Span(span)) => {
            if range == Some(*span) {
                Ok(())
            } else {
                Err(format!(
                    "expected range {}, got {}",
                    show_span(*span),
                    range.map_or_else(|| "no hover".to_owned(), show_span)
                ))
            }
        }
        _ => Err("internal: a hover expectation of the wrong shape".to_owned()),
    }
}

fn check_definition(
    root: &Path,
    own: &str,
    expect: &Expect,
    location: Option<&Value>,
) -> Result<(), String> {
    let got = location.map_or_else(
        || "no definition".to_owned(),
        |loc| located(root, loc["uri"].as_str().unwrap_or_default(), loc),
    );
    match expect {
        Expect::Null => match location {
            None => Ok(()),
            Some(_) => Err(format!("expected no definition, got {got}")),
        },
        Expect::At { file, line, column } => {
            let uri = match file {
                Some(rel) => file_uri(root, rel),
                None => own.to_owned(),
            };
            let wanted = match file {
                Some(rel) => format!("{rel} {}", show_position(*line, *column)),
                None => show_position(*line, *column),
            };
            let matches = location.is_some_and(|loc| {
                loc["uri"].as_str() == Some(uri.as_str())
                    && loc["range"]["start"]["line"].as_u64() == Some(u64::from(*line))
                    && loc["range"]["start"]["character"].as_u64() == Some(u64::from(*column))
            });
            if matches {
                Ok(())
            } else {
                Err(format!("expected a definition at {wanted}, got {got}"))
            }
        }
        _ => Err("internal: a definition expectation of the wrong shape".to_owned()),
    }
}

fn check_diagnostics(expect: &Expect, list: &[Value]) -> Result<(), String> {
    let messages: Vec<&str> = list.iter().filter_map(|d| d["message"].as_str()).collect();
    let shown = if messages.is_empty() {
        "no diagnostic".to_owned()
    } else {
        messages
            .iter()
            .map(|m| format!("{m:?}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    match expect {
        Expect::Null if messages.is_empty() => Ok(()),
        Expect::Null => Err(format!("expected no diagnostic, got: {shown}")),
        Expect::Text(text) if messages.iter().any(|m| m.contains(text.as_str())) => Ok(()),
        Expect::Text(text) => Err(format!(
            "expected a diagnostic containing {text:?}, got: {shown}"
        )),
        _ => Err("internal: a diagnostic expectation of the wrong shape".to_owned()),
    }
}

fn check(
    root: &Path,
    own: &str,
    kind: Kind,
    expect: &Expect,
    observed: &Observed,
) -> Result<(), String> {
    match observed {
        Observed::Hover(hover) => check_hover(kind, expect, hover.as_ref()),
        Observed::Definition(location) => check_definition(root, own, expect, location.as_ref()),
        Observed::Diagnostics(list) => check_diagnostics(expect, list),
    }
}

fn verdict(result: Result<(), String>, gap: Option<&str>) -> Option<String> {
    match (result, gap) {
        (Ok(()), None) | (Err(_), Some(_)) => None,
        (Err(detail), None) => Some(detail),
        (Ok(()), Some(reason)) => Some(format!("known gap now passes; remove `!gap {reason}`")),
    }
}

fn hover_answer(markdown: &str) -> String {
    let mut inside = false;
    let mut fenced = None;
    for line in markdown.lines().map(str::trim) {
        if line == "```gin" {
            inside = true;
        } else if line == "```" {
            inside = false;
        } else if inside && !line.is_empty() && fenced.is_none() {
            fenced = Some(line);
        }
    }
    fenced
        .or_else(|| markdown.lines().map(str::trim).find(|l| !l.is_empty()))
        .unwrap_or("null")
        .to_owned()
}

fn answer(root: &Path, own: &str, kind: Kind, observed: &Observed) -> String {
    match (kind, observed) {
        (Kind::HoverRange, Observed::Hover(hover)) => hover
            .as_ref()
            .and_then(|h| span_of_range(&h["range"]))
            .map_or_else(|| "null".to_owned(), show_span),
        (_, Observed::Hover(hover)) => hover
            .as_ref()
            .map_or_else(|| "null".to_owned(), |h| hover_answer(&markdown(h))),
        (_, Observed::Definition(location)) => location.as_ref().map_or_else(
            || "null".to_owned(),
            |loc| {
                let uri = loc["uri"].as_str().unwrap_or_default();
                if uri == own {
                    position_text(loc)
                } else {
                    located(root, uri, loc)
                }
            },
        ),
        (_, Observed::Diagnostics(list)) => list
            .first()
            .and_then(|d| d["message"].as_str())
            .and_then(|m| m.lines().next())
            .map_or_else(|| "null".to_owned(), |m| m.trim().to_owned()),
    }
}

fn gap_suffix(gap: Option<&str>) -> String {
    gap.map_or_else(String::new, |reason| format!(" !gap {reason}"))
}

fn check_source(label: &str, source: &str, bless: bool) -> Result<Run, String> {
    let lines: Vec<String> = source.lines().map(str::to_owned).collect();
    let suite = parse(&lines, label)?;
    let dir = tempfile::tempdir().map_err(|e| format!("{label}: {e}"))?;
    let root = dir
        .path()
        .canonicalize()
        .map_err(|e| format!("{label}: {e}"))?;
    for section in &suite.sections {
        let path = root.join(&section.path);
        fs::create_dir_all(path.parent().unwrap_or(&root)).map_err(|e| format!("{label}: {e}"))?;
        fs::write(&path, section.text()).map_err(|e| format!("{label}: {e}"))?;
    }
    let mut session = Session::start(&root, &suite.sections);
    let multi = suite.sections.len() > 1;
    let mut failures = Vec::new();
    let mut rewritten = lines.clone();
    let mut changed = false;
    for a in &suite.annotations {
        let section = &suite.sections[a.section];
        let here = if multi {
            format!("{label}#{}", section.path)
        } else {
            label.to_owned()
        };
        let fail = |detail: &str| {
            format!(
                "{here}:{} {} at {}: {detail}",
                a.line,
                a.kind.name(),
                show_position(a.target, a.column)
            )
        };
        let own = file_uri(&root, &section.path);
        let observed = match observe(&mut session, a.kind, &own, a.target, a.column) {
            Ok(observed) => observed,
            Err(detail) => {
                failures.push(fail(&detail));
                continue;
            }
        };
        match &a.expect {
            None => {
                let actual = answer(&root, &own, a.kind, &observed);
                if bless && a.kind.blessable() {
                    rewritten[a.source] =
                        format!("{}: {actual}{}", a.head, gap_suffix(a.gap.as_deref()));
                    changed = true;
                } else {
                    failures.push(fail(&format!("unanswered; actual: {actual}")));
                }
            }
            Some(expect) => {
                let result = check(&root, &own, a.kind, expect, &observed);
                if let Some(detail) = verdict(result, a.gap.as_deref()) {
                    failures.push(fail(&detail));
                }
            }
        }
    }
    if suite.clean {
        for (uri, list) in &session.diagnostics {
            if let Some(first) = list.first() {
                let message = first["message"].as_str().unwrap_or_default();
                failures.push(format!(
                    "{label}: `-- clean` but {} publishes {} diagnostic(s), first: {message:?}",
                    relative(&root, uri),
                    list.len()
                ));
            }
        }
    }
    let rewritten = changed.then(|| format!("{}\n", rewritten.join("\n")));
    Ok(Run {
        failures,
        rewritten,
    })
}

fn run_file(path: &Path, label: &str, bless: bool) -> Result<Vec<String>, String> {
    let source = fs::read_to_string(path).map_err(|e| format!("{label}: {e}"))?;
    let run = check_source(label, &source, bless)?;
    if let Some(text) = run.rewritten {
        fs::write(path, text).map_err(|e| format!("{label}: {e}"))?;
    }
    Ok(run.failures)
}

#[test]
fn lsp_annotations() {
    let bless = env::var("GIN_BLESS").as_deref() == Ok("1");
    let filter = env::var("GIN_LSP_FILTER").unwrap_or_default();
    let mut files: Vec<PathBuf> = fs::read_dir(SUITE)
        .expect("the suite directory")
        .map(|entry| entry.expect("a directory entry").path())
        .filter(|path| {
            path.extension().is_some_and(|e| e == "gin")
                && path
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().contains(&filter))
        })
        .collect();
    files.sort();
    assert!(
        !files.is_empty(),
        "no test files in {SUITE} match `{filter}`"
    );
    let mut report = Vec::new();
    for file in &files {
        let name = file
            .file_name()
            .expect("a file name")
            .to_string_lossy()
            .into_owned();
        match run_file(file, &format!("lsp/{name}"), bless) {
            Ok(failures) => report.extend(failures),
            Err(error) => report.push(error),
        }
    }
    assert!(
        report.is_empty(),
        "{} LSP annotation failure(s):\n{}",
        report.len(),
        report.join("\n")
    );
}

/// The files alone in their test that are about the text itself: its comments, its literals and
/// the width of its characters.
const ABOUT_TEXT: [&str; 2] = ["keywords_literals.gin", "unicode.gin"];

#[test]
fn a_test_of_one_file_asks_a_built_tree() {
    for entry in fs::read_dir(SUITE).expect("the suite directory") {
        let path = entry.expect("a directory entry").path();
        let name = path.file_name().expect("a file name").to_string_lossy();
        let text = fs::read_to_string(&path).expect("a test file");
        assert!(
            ABOUT_TEXT.contains(&name.as_ref()) || text.lines().any(|l| l.starts_with("-- file:")),
            "{name} is one file with no package around it: build its tree with `ast_build` in \
             tests/hover_trees.rs and ask `hovering(&source).on(name)`"
        );
    }
}

fn scratch(source: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("case.gin");
    fs::write(&path, source).expect("a scratch file");
    (dir, path)
}

fn failures_of(source: &str) -> Vec<String> {
    check_source("case.gin", source, false)
        .expect("the case parses")
        .failures
}

#[test]
fn harness_reports_a_wrong_expectation_and_accepts_a_right_one() {
    let wrong = failures_of("limit := 4\n-- ^ hover: nothing here\n");
    assert_eq!(wrong.len(), 1, "{wrong:?}");
    assert!(
        wrong[0].starts_with("case.gin:2 hover at 1:4: expected to contain \"nothing here\""),
        "{wrong:?}"
    );
    assert!(failures_of("limit := 4\n-- ^ hover: type = 4 to 4\n").is_empty());
}

#[test]
fn harness_fails_a_known_gap_that_passes_and_accepts_one_that_fails() {
    let passing = failures_of("limit := 4\n-- ^ hover: type = 4 to 4 !gap was broken\n");
    assert_eq!(passing.len(), 1, "{passing:?}");
    assert!(passing[0].contains("now passes"), "{passing:?}");
    assert!(failures_of("limit := 4\n-- ^ hover: nothing here !gap not built yet\n").is_empty());
}

#[test]
fn harness_blesses_bare_queries_once_and_keeps_other_lines() {
    let source = "limit := 4\n-- ^ hover: type = 4 to 4\n-- ^ hover\n-- ^ def\n-- ^ diag\nrun() in 0 to 9: limit\n";
    let (_dir, path) = scratch(source);
    let unanswered = run_file(&path, "case.gin", false).expect("the case parses");
    assert_eq!(unanswered.len(), 3, "{unanswered:?}");
    assert!(
        unanswered[0].contains("unanswered; actual:"),
        "{unanswered:?}"
    );

    run_file(&path, "case.gin", true).expect("bless");
    let blessed = fs::read_to_string(&path).expect("the blessed file");
    let lines: Vec<&str> = blessed.lines().collect();
    assert_eq!(lines[1], "-- ^ hover: type = 4 to 4");
    assert!(
        lines[2].starts_with("-- ^ hover: ") && lines[2].len() > "-- ^ hover: ".len(),
        "{blessed}"
    );
    assert_eq!(lines[3], "-- ^ def: 1:1");
    assert!(lines[4].starts_with("-- ^ diag: "), "{blessed}");
    assert!(
        run_file(&path, "case.gin", false)
            .expect("the case parses")
            .is_empty()
    );

    run_file(&path, "case.gin", true).expect("bless again");
    assert_eq!(fs::read_to_string(&path).expect("the file"), blessed);
}

#[test]
fn clean_fails_when_a_file_publishes_a_diagnostic() {
    assert!(failures_of("limit := 4\n-- clean\n").is_empty());
    let failing = failures_of("bump(n in 0 to 9) in 0 to 9: zz\n-- clean\n");
    assert!(
        failing.iter().any(|f| f.contains("`-- clean`")),
        "{failing:?}"
    );
}

#[test]
fn column_zero_is_reached_only_by_the_at_form() {
    assert!(failures_of("limit := 4\n-- @1 hover: type = 4 to 4\n").is_empty());
    let error = check_source(
        "case.gin",
        "limit := 4\n-- @0 hover: type = 4 to 4\n",
        false,
    );
    assert!(error.is_err());
}
