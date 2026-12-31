//! A diagnostic as plain text: the message, the source it is about, then what to do.
//!
//! `^` marks what is wrong, `-` marks why.

use crate::output::{Output, ReportedFile};
use crate::{Diagnostic, source_position};
use span::Span;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

const TAB: &str = "    ";

pub(crate) struct Mark<'a> {
    pub span: Span,
    pub label: &'a str,
    pub primary: bool,
}

pub(crate) struct Row<'a> {
    pub number: usize,
    pub text: &'a str,
    pub marks: Vec<(usize, usize, &'a Mark<'a>)>,
}

impl Diagnostic {
    #[must_use]
    pub fn render(&self, source: &str, filename: &str) -> String {
        let mut out = format!("{}: {}\n", self.category.as_str(), self.message);

        let marks = marks(self, source);
        let rows = rows(source, &marks);
        let width = rows.last().map_or(1, |row| row.number.to_string().len());
        let margin = " ".repeat(width);

        let (line, column) = source_position(source, marks[0].span.start());
        out.push_str(&format!(
            "{margin}--> {filename}:{line}:{column} [{}]\n",
            self.error_code()
        ));
        out.push_str(&format!("{margin} |\n"));
        let mut previous = None;
        for row in &rows {
            if previous.is_some_and(|number| number + 1 < row.number) {
                out.push_str("...\n");
            }
            previous = Some(row.number);
            let text = row.text.replace('\t', TAB);
            out.push_str(format!("{:>width$} | {text}", row.number).trim_end());
            out.push('\n');
            for (start, end, mark) in &row.marks {
                let before = columns(&row.text[..*start]);
                let length = columns(&row.text[*start..*end]).max(1);
                let symbol = if mark.primary { "^" } else { "-" };
                let marked = format!("{} {}", symbol.repeat(length), mark.label);
                out.push_str(&format!(
                    "{margin} | {}{}\n",
                    " ".repeat(before),
                    marked.trim_end()
                ));
            }
        }
        for (title, text) in [("fact", &self.known), ("help", &self.help)] {
            let Some(text) = text.as_deref().map(str::trim).filter(|t| !t.is_empty()) else {
                continue;
            };
            let indent = format!("\n{margin}   {}", " ".repeat(title.len() + 2));
            out.push_str(&format!(
                "{margin} = {title}: {}\n",
                text.replace('\n', &indent)
            ));
        }
        out
    }

    pub fn print(&self, source: &str, file: ReportedFile<'_>) {
        eprint!("{}", Output::for_stderr().report(self, source, file));
    }
}

/// What the diagnostic is about, then what explains it.
pub(crate) fn marks<'a>(diagnostic: &'a Diagnostic, source: &str) -> Vec<Mark<'a>> {
    let mut marks = vec![Mark {
        span: visible(source, diagnostic.span),
        label: diagnostic.help_on_span.as_deref().unwrap_or_default(),
        primary: true,
    }];
    marks.extend(diagnostic.related().iter().map(|related| Mark {
        span: related.span,
        label: &related.label,
        primary: false,
    }));
    marks
}

/// The marked lines in source order. A mark over several lines is drawn on its first.
pub(crate) fn rows<'a>(source: &'a str, marks: &'a [Mark<'a>]) -> Vec<Row<'a>> {
    let mut rows: Vec<Row<'a>> = Vec::new();
    for mark in marks {
        let start = boundary(source, mark.span.start());
        let end = boundary(source, mark.span.end()).max(start);
        let line_start = source[..start].rfind('\n').map_or(0, |at| at + 1);
        let line_end = source[start..]
            .find('\n')
            .map_or(source.len(), |at| start + at);
        let text = source[line_start..line_end].trim_end_matches('\r');
        let from = (start - line_start).min(text.len());
        let to = (end - line_start).clamp(from, text.len());
        let (number, _) = source_position(source, start);
        let row = match rows.iter().position(|row| row.number == number) {
            Some(at) => &mut rows[at],
            None => {
                rows.push(Row {
                    number,
                    text,
                    marks: Vec::new(),
                });
                rows.last_mut().expect("a row was just pushed")
            }
        };
        row.marks.push((from, to, mark));
    }
    rows.sort_by_key(|row| row.number);
    rows
}

/// Where something is missing at the start of a line or the end of the file, the reader looks
/// at what came before it.
fn visible(source: &str, span: Span) -> Span {
    let start = boundary(source, span.start());
    let line_start = source[..start].rfind('\n').map_or(0, |at| at + 1);
    let blank_before = source[line_start..start].trim().is_empty();
    let before = source[..start].trim_end().len();
    if span.is_empty() && blank_before && before > 0 {
        Span::new(before, before)
    } else {
        span
    }
}

fn boundary(source: &str, byte: usize) -> usize {
    let mut byte = byte.min(source.len());
    while !source.is_char_boundary(byte) {
        byte -= 1;
    }
    byte
}

fn columns(text: &str) -> usize {
    text.chars()
        .map(|character| match character {
            '\t' => TAB.width(),
            other => other.width().unwrap_or(0),
        })
        .sum()
}
