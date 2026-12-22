//! Token scanning over source text with no tree. A `"` format string is one token, ended by
//! `lexer::FormatString`; every other token is the lexer's own.

use lexer::{FormatString, Lexer, TokenKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tok {
    pub kind: TokenKind,
    pub start: usize,
    pub end: usize,
}

impl Tok {
    pub fn text<'a>(&self, source: &'a str) -> &'a str {
        &source[self.start..self.end]
    }

    pub fn is_comment(&self) -> bool {
        matches!(
            self.kind,
            TokenKind::Comment | TokenKind::DocComment | TokenKind::ModuleDocComment
        )
    }
}

/// A format string is returned as one token of kind `FormatStringDelim`.
pub fn scan(source: &str) -> Vec<Tok> {
    let mut lexer = Lexer::new(source);
    let mut tokens = Vec::new();
    while let Some(token) = lexer.next_raw() {
        let (start, end) = (token.span.start(), token.span.end());
        if token.kind == TokenKind::FormatStringDelim {
            let end = FormatString::scan(source, start).end;
            lexer.skip_to(end);
            tokens.push(Tok {
                kind: token.kind,
                start,
                end,
            });
        } else {
            tokens.push(Tok {
                kind: token.kind,
                start,
                end,
            });
        }
    }
    tokens
}
