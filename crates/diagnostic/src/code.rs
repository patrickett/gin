mod codegen;
pub use codegen::CodegenCode;
mod lex;
pub use lex::LexCode;
mod parse;
pub use parse::SyntaxCode;
mod source_check;
pub use source_check::SourceCheckCode;

mod traits;
pub use traits::{Code, Entry, Example};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DiagnosticCode {
    Codegen(CodegenCode),
    Lex(LexCode),
    Parse(SyntaxCode),
    SourceCheck(SourceCheckCode),
}

impl From<CodegenCode> for DiagnosticCode {
    fn from(code: CodegenCode) -> Self {
        Self::Codegen(code)
    }
}

impl From<LexCode> for DiagnosticCode {
    fn from(code: LexCode) -> Self {
        Self::Lex(code)
    }
}

impl From<SyntaxCode> for DiagnosticCode {
    fn from(code: SyntaxCode) -> Self {
        Self::Parse(code)
    }
}

impl From<SourceCheckCode> for DiagnosticCode {
    fn from(code: SourceCheckCode) -> Self {
        Self::SourceCheck(code)
    }
}

impl Code for DiagnosticCode {
    fn entry(&self) -> &'static Entry {
        match self {
            Self::Codegen(code) => code.entry(),
            Self::Lex(code) => code.entry(),
            Self::Parse(code) => code.entry(),
            Self::SourceCheck(code) => code.entry(),
        }
    }
}

impl std::fmt::Display for DiagnosticCode {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.name())
    }
}

impl DiagnosticCode {
    #[must_use]
    pub fn slug(self) -> String {
        self.name().to_owned()
    }

    pub fn all() -> impl Iterator<Item = Self> {
        CodegenCode::all()
            .map(Self::Codegen)
            .chain(LexCode::all().map(Self::Lex))
            .chain(SyntaxCode::all().map(Self::Parse))
            .chain(SourceCheckCode::all().map(Self::SourceCheck))
    }

    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Self::all().find(|code| code.name() == name)
    }
}
