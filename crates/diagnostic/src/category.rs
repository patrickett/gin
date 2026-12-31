#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Category {
    Flaw,
    Warn,
    Help,
}

impl Category {
    /// The terminal code of its color.
    pub fn color(&self) -> &'static str {
        match self {
            Self::Flaw => "1;31",
            Self::Warn => "1;33",
            Self::Help => "1;34",
        }
    }

    /// The terminal code of source text it marks.
    pub fn highlight(&self) -> &'static str {
        match self {
            Self::Flaw => "1;97;41",
            Self::Warn => "30;43",
            Self::Help => "30;44",
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::Flaw => "flaw",
            Self::Warn => "warn",
            Self::Help => "help",
        }
    }
}
