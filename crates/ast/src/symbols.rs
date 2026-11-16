//! Interned identifiers: each distinct spelling in a file is numbered once, in order of first
//! appearance, and every identifier occurrence is reachable from its span. Comparing two names
//! is then comparing two numbers, whatever their length.

use std::collections::HashMap;
use std::sync::Arc;

use span::SpanId;

/// A distinct identifier spelling of one file. Meaningful only with the [`FileSymbols`] that
/// issued it; a checker of several files maps each file's symbols into its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Symbol(u32);

impl Symbol {
    #[must_use]
    pub const fn index(self) -> usize {
        self.0 as usize
    }
}

const NONE: u32 = u32::MAX;

/// The identifier spellings of one file and the symbol at each identifier's span.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileSymbols {
    /// Distinct spellings, by symbol.
    names: Vec<Box<str>>,
    /// By span index within the file: the symbol of the identifier at that span, or `NONE`.
    at: Vec<u32>,
    /// The text the symbols were read from. A file whose text was replaced since is not
    /// described by them.
    text: Option<Arc<str>>,
}

impl FileSymbols {
    /// Whether these are the symbols of `text`, the very text they were read from.
    #[must_use]
    pub fn describe(&self, text: &Arc<str>) -> bool {
        self.text.as_ref().is_some_and(|own| Arc::ptr_eq(own, text))
    }

    /// The spellings, by symbol, in order of first appearance.
    #[must_use]
    pub fn names(&self) -> &[Box<str>] {
        &self.names
    }

    /// The symbol of the identifier whose token is `span`, if one is.
    #[must_use]
    pub fn at(&self, span: SpanId) -> Option<Symbol> {
        if !span.is_valid() {
            return None;
        }
        let index = (span.into_inner() % SpanId::SPANS_PER_FILE) as usize;
        match self.at.get(index) {
            Some(&symbol) if symbol != NONE => Some(Symbol(symbol)),
            _ => None,
        }
    }

    /// The spelling of `symbol`.
    #[must_use]
    pub fn name(&self, symbol: Symbol) -> &str {
        &self.names[symbol.index()]
    }
}

/// Builds a file's [`FileSymbols`] from its identifier tokens, in source order.
#[derive(Debug, Default)]
pub struct FileSymbolsBuilder {
    symbols: FileSymbols,
    index: HashMap<Box<str>, u32>,
}

impl FileSymbolsBuilder {
    /// Record the identifier `spelling` at `span`.
    pub fn add(&mut self, span: SpanId, spelling: &str) {
        let symbol = match self.index.get(spelling) {
            Some(&symbol) => symbol,
            None => {
                let symbol =
                    u32::try_from(self.symbols.names.len()).expect("fewer symbols than spans");
                self.symbols.names.push(spelling.into());
                self.index.insert(spelling.into(), symbol);
                symbol
            }
        };
        let at = (span.into_inner() % SpanId::SPANS_PER_FILE) as usize;
        if self.symbols.at.len() <= at {
            self.symbols.at.resize(at + 1, NONE);
        }
        self.symbols.at[at] = symbol;
    }

    /// The symbols of `text`, the text every recorded spelling was read from.
    #[must_use]
    pub fn finish(mut self, text: &Arc<str>) -> FileSymbols {
        self.symbols.text = Some(Arc::clone(text));
        self.symbols
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spelling_seen_twice_is_one_symbol() {
        let mut builder = FileSymbolsBuilder::default();
        builder.add(SpanId::new(0), "UnsignedTinyInt");
        builder.add(SpanId::new(3), "add");
        builder.add(SpanId::new(7), "UnsignedTinyInt");
        let text: Arc<str> = "UnsignedTinyInt add UnsignedTinyInt".into();
        let symbols = builder.finish(&text);
        assert!(symbols.describe(&text));
        assert!(!symbols.describe(&Arc::from("UnsignedTinyInt add UnsignedTinyInt")));
        assert_eq!(symbols.at(SpanId::new(0)), symbols.at(SpanId::new(7)));
        assert_ne!(symbols.at(SpanId::new(0)), symbols.at(SpanId::new(3)));
        assert_eq!(symbols.at(SpanId::new(1)), None);
        assert_eq!(symbols.at(SpanId::new(99)), None);
        assert_eq!(symbols.at(SpanId::INVALID), None);
        assert_eq!(symbols.name(symbols.at(SpanId::new(3)).unwrap()), "add");
        assert_eq!(symbols.names().len(), 2);
    }

    #[test]
    fn a_span_of_another_file_is_read_by_its_index_within_the_file() {
        let mut builder = FileSymbolsBuilder::default();
        let second_file = SpanId::SPANS_PER_FILE;
        builder.add(SpanId::new(second_file + 2), "x");
        let symbols = builder.finish(&Arc::from("x"));
        assert_eq!(
            symbols
                .at(SpanId::new(second_file + 2))
                .map(|s| symbols.name(s).to_owned()),
            Some("x".into())
        );
    }
}
