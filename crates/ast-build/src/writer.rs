use ast::{CommentKind, FileSymbolsBuilder, Name, SourceFile, Span, SpanId, SpanTable, Spanned};
use std::sync::Arc;

const INDENT: &str = "    ";

/// Writes a tree's text and records where each node of it stands.
#[derive(Default)]
pub struct Writer {
    text: String,
    spans: SpanTable,
    symbols: FileSymbolsBuilder,
    comments: Vec<Spanned<CommentKind>>,
    depth: usize,
}

impl Writer {
    pub(crate) fn token(&mut self, spelling: &str) -> SpanId {
        let start = self.text.len();
        self.text.push_str(spelling);
        self.spans.insert(Span::new(start, self.text.len()))
    }

    pub(crate) fn name(&mut self, spelling: &str) -> Name {
        let span = self.token(spelling);
        self.symbols.add(span, spelling);
        Spanned::new(spelling.to_owned(), span)
    }

    /// `--- text`, a line for each of its own, above what is written next
    pub(crate) fn documentation(&mut self, text: &str) {
        for line in text.lines() {
            let span = self.token(&format!("--- {line}"));
            self.comments
                .push(Spanned::new(CommentKind::Documentation, span));
            self.line();
        }
    }

    pub(crate) fn space(&mut self) {
        self.text.push(' ');
    }

    pub(crate) fn line(&mut self) {
        self.text.push('\n');
        for _ in 0..self.depth {
            self.text.push_str(INDENT);
        }
    }

    pub(crate) fn indented<T>(&mut self, write: impl FnOnce(&mut Self) -> T) -> T {
        self.depth += 1;
        let written = write(self);
        self.depth -= 1;
        written
    }

    pub(crate) fn node<T>(&mut self, write: impl FnOnce(&mut Self) -> T) -> Spanned<T> {
        let start = self.text.len();
        let value = write(self);
        let span = self.spans.insert(Span::new(start, self.text.len()));
        Spanned::new(value, span)
    }

    pub(crate) fn separated<T, U>(
        &mut self,
        parts: &[T],
        mut write: impl FnMut(&mut Self, &T) -> U,
    ) -> Vec<U> {
        let mut written = Vec::with_capacity(parts.len());
        for (index, part) in parts.iter().enumerate() {
            if index > 0 {
                self.token(",");
                self.space();
            }
            written.push(write(self, part));
        }
        written
    }

    pub(crate) fn finish(mut self, items: Vec<Spanned<ast::Item>>) -> SourceFile {
        self.text.push('\n');
        let text: Arc<str> = self.text.into();
        SourceFile {
            symbols: self.symbols.finish(&text),
            tokens: lexer::Lexer::new(&text).collect(),
            text,
            span_table: self.spans,
            items,
            comments: self.comments,
            name: None,
        }
    }
}
