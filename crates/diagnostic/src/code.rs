mod codegen;
pub use codegen::CodegenCode;
mod lex;
pub use lex::LexCode;
mod parse;
pub use parse::SyntaxCode;
mod source_check;
pub use source_check::SourceCheckCode;

mod traits;
use traits::CodeDisplay;
pub use traits::{Code, Prefix};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, thiserror::Error)]
#[error("{}", CodeDisplay(self))]
pub enum DiagnosticCode {
    Codegen(#[from] CodegenCode),
    Lex(#[from] LexCode),
    Parse(#[from] SyntaxCode),
    SourceCheck(#[from] SourceCheckCode),
}

impl Prefix for DiagnosticCode {
    fn prefix(&self) -> &'static str {
        match self {
            Self::Codegen(code) => code.prefix(),
            Self::Lex(code) => code.prefix(),
            Self::Parse(code) => code.prefix(),
            Self::SourceCheck(code) => code.prefix(),
        }
    }
}

impl Code for DiagnosticCode {
    /// A warning only where the code's own stage says so.
    fn category(&self) -> crate::Category {
        match self {
            Self::SourceCheck(code) => code.category(),
            _ => crate::Category::Flaw,
        }
    }

    fn name(&self) -> &'static str {
        match self {
            Self::Codegen(code) => code.name(),
            Self::Lex(code) => code.name(),
            Self::Parse(code) => code.name(),
            Self::SourceCheck(code) => code.name(),
        }
    }
}

impl DiagnosticCode {
    #[must_use]
    pub fn slug(self) -> String {
        self.to_string()
    }

    pub fn all() -> impl Iterator<Item = Self> {
        CodegenCode::all()
            .map(Self::Codegen)
            .chain(LexCode::all().map(Self::Lex))
            .chain(SyntaxCode::all().map(Self::Parse))
            .chain(SourceCheckCode::all().map(Self::SourceCheck))
    }
}
