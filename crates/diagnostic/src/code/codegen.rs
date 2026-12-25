use crate::code::traits::CodeDisplay;
use crate::code::{Code, Prefix};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, thiserror::Error)]
#[error("{}", CodeDisplay(self))]
pub enum CodegenCode {
    Internal,
    InvalidStackStorage,
}

impl Prefix for CodegenCode {
    fn prefix(&self) -> &'static str {
        match self {
            _ => "codegen",
        }
    }
}

impl Code for CodegenCode {
    fn name(&self) -> &'static str {
        match self {
            Self::Internal => "internal",
            Self::InvalidStackStorage => "invalid-stack-storage",
        }
    }
}

impl CodegenCode {
    #[must_use]
    pub fn slug(self) -> String {
        self.to_string()
    }

    pub fn all() -> impl Iterator<Item = Self> {
        [Self::Internal, Self::InvalidStackStorage].into_iter()
    }
}
