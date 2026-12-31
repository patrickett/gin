/// What a code stands for, as `ginc explain` tells it.
#[derive(Debug)]
pub struct Entry {
    /// The mistake itself in a few plain words, joined by `-`. It is told apart from every other
    /// code's by name alone, and never given to another mistake.
    pub name: &'static str,
    pub category: crate::Category,
    /// The mistake in one line, which is also the message where nothing more exact is known.
    pub summary: &'static str,
    /// Why it is refused and what to do.
    pub advice: &'static str,
    pub example: Option<Example>,
}

/// A program with the mistake, and the same program without it.
#[derive(Debug)]
pub struct Example {
    pub wrong: &'static str,
    pub right: &'static str,
}

pub trait Code {
    fn entry(&self) -> &'static Entry;

    fn name(&self) -> &'static str {
        self.entry().name
    }

    /// How serious this code is by default. A producer may override it per diagnostic with
    /// [`crate::Diagnostic::with_category`], but the code decides unless it says otherwise.
    fn category(&self) -> crate::Category {
        self.entry().category
    }
}

/// Declares the codes of one stage. A code is its table entry, so none is without an explanation.
macro_rules! codes {
    (
        $(#[$meta:meta])*
        $codes:ident {
            $($category:ident $code:ident $name:literal $summary:literal $advice:literal
                $(wrong $wrong:literal right $right:literal)?;)*
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum $codes {
            $($code,)*
        }

        impl $codes {
            pub fn all() -> impl Iterator<Item = Self> {
                [$(Self::$code,)*].into_iter()
            }
        }

        impl $crate::code::Code for $codes {
            fn entry(&self) -> &'static $crate::code::Entry {
                match self {
                    $(Self::$code => const { &$crate::code::Entry {
                        name: $name,
                        category: $crate::Category::$category,
                        summary: $summary,
                        advice: $advice,
                        example: codes!(@example $($wrong $right)?),
                    } },)*
                }
            }
        }

        impl std::fmt::Display for $codes {
            fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str($crate::code::Code::name(self))
            }
        }
    };
    (@example) => { None };
    (@example $wrong:literal $right:literal) => {
        Some($crate::code::Example { wrong: $wrong, right: $right })
    };
}
pub(super) use codes;
