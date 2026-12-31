//! Where a report goes decides its layout: a card on a terminal, plain text anywhere else.

use crate::card::Card;
use crate::{Category, Diagnostic, DiagnosticCode, code::Code};
use std::io::IsTerminal;

pub const CARD_WIDTH: usize = 80;
const NARROWEST_CARD: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Output {
    Text,
    Card { width: usize, color: bool },
}

/// The file a report is about. A name that is a path from the current directory becomes a link.
#[derive(Debug, Clone, Copy)]
pub struct ReportedFile<'a> {
    pub name: &'a str,
    pub dependency: bool,
}

impl ReportedFile<'_> {
    fn text(&self) -> String {
        let origin = if self.dependency { " [dependency]" } else { "" };
        format!("{}{origin}", self.name)
    }
}

impl Output {
    #[must_use]
    pub fn for_stderr() -> Self {
        let set = |name| std::env::var(name).ok().filter(|value| !value.is_empty());
        let dumb = set("TERM").is_some_and(|term| term == "dumb");
        let encoding = ["LC_ALL", "LC_CTYPE", "LANG"].into_iter().find_map(set);
        let lines = encoding.is_none_or(|name| {
            let name = name.to_ascii_lowercase();
            name.contains("utf-8") || name.contains("utf8")
        });
        let width = terminal_columns().unwrap_or(CARD_WIDTH).min(CARD_WIDTH);
        if std::io::stderr().is_terminal() && !dumb && lines && width >= NARROWEST_CARD {
            Self::Card {
                width,
                color: set("NO_COLOR").is_none(),
            }
        } else {
            Self::Text
        }
    }

    #[must_use]
    pub fn report(self, diagnostic: &Diagnostic, source: &str, file: ReportedFile<'_>) -> String {
        match self {
            Self::Text => diagnostic.render(source, &file.text()) + "\n",
            Self::Card { width, color } => Card { width, color }.located(diagnostic, source, file),
        }
    }

    /// A failure of a whole file, with no place in it.
    #[must_use]
    pub fn unlocated(self, code: DiagnosticCode, message: &str, file: ReportedFile<'_>) -> String {
        let category = Category::Flaw;
        match self {
            Self::Text => format!(
                "{}: {message}\n --> {} [{}]\n\n",
                category.as_str(),
                file.text(),
                code.slug()
            ),
            Self::Card { width, color } => {
                Card { width, color }.unlocated(category, code.name(), message, file)
            }
        }
    }
}

#[cfg(unix)]
fn terminal_columns() -> Option<usize> {
    let size = rustix::termios::tcgetwinsize(std::io::stderr()).ok()?;
    (size.ws_col > 0).then_some(size.ws_col.into())
}

#[cfg(not(unix))]
fn terminal_columns() -> Option<usize> {
    None
}
