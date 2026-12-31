//! Unified diagnostics for the ginc compiler.
//!
//! This module provides a single `Diagnostic` type that encompasses all
//! flaw/help/info types produced by the compiler, with support for:
//! - Source spans (using 0..0 for diagnostics without a location)
//! - Severity levels (Flaw, Hint, Info)
//! - Error codes (`{stage}-{name}` format, e.g. `unexpected-character`)
//!
//! Diagnostics are constructed via the builder pattern, e.g.:
//! ```ignore
//! let fix = Support::Fix("add an import for `Foo`".to_owned());
//! Diagnostic::new(SourceCheckCode::Type, "unknown symbol `Foo`", fix)
//!     .with_arg("name", "Foo")
//!     .at_span_id(span_id, &span_table)
//! ```

#[cfg(test)]
extern crate self as diagnostic;

pub use span::{Span, SpanId, SpanTable, Spanned};
mod card;
mod category;
pub mod code;
mod output;
mod render;
mod support;
pub use category::Category;
pub use code::DiagnosticCode;
pub use output::{CARD_WIDTH, Output, ReportedFile};
use std::path::{Component, Path, PathBuf};
pub use support::{Evidence, Explanation, Support};

/// Extension trait providing diagnostic path utilities on [`Path`].
pub trait DiagnosticPathExt {
    /// Return a stable, absolute form of a path for diagnostic identity.
    ///
    /// Existing paths are canonicalized. Non-existing paths are made absolute against
    /// the process current directory and normalized lexically, so CLI and LSP callers
    /// can use the same keys even before a file has been written to disk.
    #[must_use]
    fn normalize_diagnostic_path(&self) -> PathBuf;

    /// Return the display label used by terminal diagnostics.
    ///
    /// The label is relative to `base` when possible, otherwise it falls back to the
    /// normalized absolute path. This is intentionally shared by tools so path labels
    /// do not drift between diagnostic producers.
    #[must_use]
    fn diagnostic_report_path(&self, base: &Path) -> String;

    /// Return the display label used by terminal diagnostics, relative to the
    /// process current directory when possible.
    #[must_use]
    fn diagnostic_report_path_from_cwd(&self) -> String;

    /// Lexically normalize a path by resolving `.` and `..` components without
    /// touching the filesystem.
    #[must_use]
    fn lexical_normalize(&self) -> PathBuf;
}

impl DiagnosticPathExt for Path {
    fn normalize_diagnostic_path(&self) -> PathBuf {
        if let Ok(canonical) = self.canonicalize() {
            return canonical;
        }

        let absolute = if self.is_absolute() {
            self.to_path_buf()
        } else if let Ok(cwd) = std::env::current_dir() {
            cwd.join(self)
        } else {
            self.to_path_buf()
        };

        absolute.lexical_normalize()
    }

    fn diagnostic_report_path(&self, base: &Path) -> String {
        let path = self.normalize_diagnostic_path();
        let base = base.normalize_diagnostic_path();
        path.strip_prefix(&base)
            .map(|p| {
                let s = p.display().to_string();
                if s.is_empty() { ".".to_string() } else { s }
            })
            .unwrap_or_else(|_| path.display().to_string())
    }

    fn diagnostic_report_path_from_cwd(&self) -> String {
        std::env::current_dir()
            .map(|cwd| self.diagnostic_report_path(&cwd))
            .unwrap_or_else(|_| self.normalize_diagnostic_path().display().to_string())
    }

    fn lexical_normalize(&self) -> PathBuf {
        let mut out = PathBuf::new();
        for component in self.components() {
            match component {
                Component::CurDir => {}
                Component::ParentDir => {
                    out.pop();
                }
                Component::Prefix(_) | Component::RootDir | Component::Normal(_) => {
                    out.push(component.as_os_str());
                }
            }
        }
        out
    }
}

/// A secondary span label attached to a diagnostic.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RelatedSpan {
    pub span: Span,
    pub label: String,
}

/// 1-based line and column (in Unicode scalars) of `byte` in `source`.
///
/// The offset is clamped to the nearest preceding char boundary. This is the
/// CLI/JSON reporting convention; it is NOT the 0-based UTF-16 convention used
/// by LSP position conversions.
#[must_use]
pub fn source_position(source: &str, byte: usize) -> (usize, usize) {
    let mut byte = byte.min(source.len());
    while !source.is_char_boundary(byte) {
        byte -= 1;
    }
    let prefix = &source[..byte];
    let line = memchr::memchr_iter(b'\n', prefix.as_bytes()).count() + 1;
    let column = prefix
        .rsplit('\n')
        .next()
        .unwrap_or_default()
        .chars()
        .count()
        + 1;
    (line, column)
}

/// Structured secondary data attached to a [`Diagnostic`].
///
/// Kept behind a box on [`Diagnostic`] so the diagnostic stays below clippy's
/// `result_large_err` threshold while retaining its rich error/code payload.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct DiagnosticDetails {
    /// Structured key-value args for IDE quickfix data extraction (e.g. symbol name).
    /// Only populated when a quickfix is applicable.
    pub args: Vec<(String, String)>,
    pub related: Vec<RelatedSpan>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Diagnostic {
    pub code: DiagnosticCode,
    pub message: String,
    /// What is wrong with the span, in a few words: shown beside it in terminal reports.
    pub help_on_span: Option<String>,
    /// What to change.
    pub help: Option<String>,
    /// What the compiler had proved where it failed.
    pub known: Option<String>,
    /// Byte range in the source file this diagnostic applies to.
    pub span: Span,
    pub category: Category,
    details: Option<Box<DiagnosticDetails>>,
}

impl Diagnostic {
    /// Create a new diagnostic with the given code, human-readable message, and the fix or
    /// evidence that supports it.
    ///
    /// The message should be a self-contained description. Use [`with_arg`](Self::with_arg)
    /// to attach structured data for IDE quickfix extraction.
    pub fn new(
        code: impl Into<DiagnosticCode>,
        message: impl Into<String>,
        support: Support,
    ) -> Self {
        let code = code.into();
        let diagnostic = Self {
            category: code::Code::category(&code),
            code,
            message: message.into(),
            help_on_span: None,
            help: None,
            known: None,
            span: Span::new(0, 0),
            details: None,
        };
        match support {
            Support::Fix(fix) => diagnostic.with_help(fix),
            Support::Evidence(evidence) => diagnostic.with_evidence(evidence),
            Support::Missing => diagnostic,
        }
    }

    #[must_use]
    pub fn explained(code: impl Into<DiagnosticCode>, explanation: Explanation) -> Self {
        let diagnostic = Self::new(code, explanation.message, explanation.support);
        let evidence = explanation.evidence.into_iter();
        evidence.fold(diagnostic, Self::with_evidence)
    }

    #[must_use]
    pub fn with_evidence(mut self, evidence: Evidence) -> Self {
        match evidence {
            Evidence::Here(label) => self.help_on_span = Some(label),
            Evidence::There(place) => self.related_mut().push(place),
            Evidence::Known(facts) => self.known = Some(facts),
        }
        self
    }

    /// Whether it offers a fix or shows evidence.
    #[must_use]
    pub fn is_supported(&self) -> bool {
        let texts = [&self.help, &self.help_on_span, &self.known];
        !self.related().is_empty() || texts.into_iter().flatten().any(|text| !text.is_empty())
    }

    fn details_mut(&mut self) -> &mut DiagnosticDetails {
        self.details
            .get_or_insert_with(|| Box::new(DiagnosticDetails::default()))
    }

    /// Structured key-value args for IDE quickfix extraction.
    #[must_use]
    pub fn args(&self) -> &[(String, String)] {
        match &self.details {
            Some(details) => &details.args,
            None => &[],
        }
    }

    /// Secondary spans attached to this diagnostic.
    #[must_use]
    pub fn related(&self) -> &[RelatedSpan] {
        match &self.details {
            Some(details) => &details.related,
            None => &[],
        }
    }

    pub fn related_mut(&mut self) -> &mut Vec<RelatedSpan> {
        &mut self.details_mut().related
    }

    /// Attach a structured key-value pair for IDE quickfix extraction.
    ///
    /// Example: `Diagnostic::new(SourceCheckCode::Type, …, …).with_arg("name", "Foo")`
    /// allows the LSP handler to do `diag.arg("name") → Some("Foo")` in O(1).
    pub fn with_arg(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.details_mut().args.push((key.into(), value.into()));
        self
    }

    pub fn with_help(mut self, help: impl Into<String>) -> Self {
        self.help = Some(help.into());
        self
    }

    /// Set the source byte range this diagnostic applies to.
    pub fn at_span(mut self, span: Span) -> Self {
        self.span = span;
        self
    }

    /// Resolve a [`SpanId`] through a table and set the source span.
    pub fn at_span_id(self, span_id: SpanId, table: &SpanTable) -> Self {
        self.at_span(table.get(span_id))
    }

    pub fn with_category(mut self, category: Category) -> Self {
        self.category = category;
        self
    }

    /// Retrieve a structured arg by key (used by IDE quickfix code).
    #[must_use]
    pub fn arg(&self, key: &str) -> Option<&str> {
        self.args()
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    #[must_use]
    pub fn error_code(&self) -> String {
        self.code.slug()
    }
}

#[cfg(test)]
#[path = "../tests/lib_tests.rs"]
mod tests;
