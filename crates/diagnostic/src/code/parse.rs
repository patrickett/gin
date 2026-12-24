use crate::code::traits::CodeDisplay;
use crate::code::{Code, Prefix};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, thiserror::Error)]
#[error("{}", CodeDisplay(self))]
pub enum SyntaxCode {
    UnexpectedToken,
    UnexpectedTokenInFormatString,
    UnknownCompilerQuery,
}

impl Prefix for SyntaxCode {
    fn prefix(&self) -> &'static str {
        "parse"
    }
}

impl Code for SyntaxCode {
    fn name(&self) -> &'static str {
        match self {
            Self::UnexpectedToken => "unexpected-token",
            Self::UnexpectedTokenInFormatString => "unexpected-token-in-format-string",
            Self::UnknownCompilerQuery => "unknown-compiler-query",
        }
    }
}

impl SyntaxCode {
    #[must_use]
    pub fn slug(self) -> String {
        self.to_string()
    }

    pub fn all() -> impl Iterator<Item = Self> {
        [
            Self::UnexpectedToken,
            Self::UnexpectedTokenInFormatString,
            Self::UnknownCompilerQuery,
        ]
        .into_iter()
    }
}
