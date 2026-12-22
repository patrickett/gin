//! Formats Gin source and verifies syntax, spelling, comments and idempotence.
//!
//! Only `lexer`, `parser` and `ast` are used. A file is formatted only
//! when it parses without flaws, and the result is checked before it is returned: it must
//! parse, to the same tree and the same spelling (imports apart, which are put in order, and redundant `()`, which are dropped), keep every comment where it was among the
//! code, and format to itself.

mod imports;
mod parens;
pub(crate) mod print;
mod scan;
mod wrap;
pub use wrap::{Cell, breakable_lines};
pub mod cli;
pub mod verify;

use diagnostic::Diagnostic;

pub use print::INDENT;

/// How the types of fields in a `has` body are lined up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    /// One space after the name.
    Off,
    /// Pad the types of single-line fields on adjacent lines to one column.
    Adjacent,
    /// As `Adjacent`, but a line of attributes (`#inline`) between two fields does not end the run.
    ThroughAttributes,
}

/// Style choices the library exposes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    pub align: Align,
    /// Columns of code after which lines are broken where the grammar allows; `None` never breaks.
    pub width: Option<usize>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            align: Align::Adjacent,
            width: Some(100),
        }
    }
}

#[derive(Debug)]
pub enum FormatError {
    /// The parser reported flaws, or could not finish; the source is not formatted.
    Flaws(Vec<Diagnostic>),
    /// The printer produced something that breaks a guarantee. A bug in this tool; the source
    /// is left as it was.
    Unverified(String),
}

impl std::fmt::Display for FormatError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Flaws(diagnostics) => write!(f, "{} syntax flaw(s)", diagnostics.len()),
            Self::Unverified(why) => write!(f, "formatter bug, file left untouched: {why}"),
        }
    }
}

fn parse(source: &str) -> Result<ast::SourceFile, FormatError> {
    parser::parse_strict(source).map_err(FormatError::Flaws)
}

/// Print without verifying. Exposed for tests of the guarantees.
pub fn print_unverified(source: &str, options: Options) -> Result<String, FormatError> {
    let (source, file) = rewritten(source)?;
    Ok(print::print(&source, &file, options))
}

pub fn format(source: &str) -> Result<String, FormatError> {
    format_with(source, Options::default())
}

pub fn format_with(source: &str, options: Options) -> Result<String, FormatError> {
    format_detailed(source, options).map(|(text, _)| text)
}

/// The formatted text, and whether wrapping had to be given up for this file because the wrapped
/// text broke a guarantee (the unwrapped text is returned then). The tests require `false`.
pub fn format_detailed(source: &str, options: Options) -> Result<(String, bool), FormatError> {
    match verified(source, options) {
        Ok(text) => Ok((text, false)),
        Err(FormatError::Unverified(_)) if options.width.is_some() => verified(
            source,
            Options {
                width: None,
                ..options
            },
        )
        .map(|text| (text, true)),
        Err(error) => Err(error),
    }
}

/// The source as the printer takes it: imports in order and redundant `()` gone, parsed.
/// These are the only changes made to the tokens.
fn rewritten(source: &str) -> Result<(String, ast::SourceFile), FormatError> {
    let (source, file) = ordered(source)?;
    Ok(parens::strip(&source, &file).unwrap_or((source, file)))
}

/// The source with its imports in order, parsed: the same names must be imported from the
/// same places, and nothing else may differ.
fn ordered(source: &str) -> Result<(String, ast::SourceFile), FormatError> {
    let file = parse(source)?;
    let sorted = imports::sort(source, &file);
    if sorted == source {
        return Ok((sorted, file));
    }
    let unverified = |why: &str| FormatError::Unverified(why.to_owned());
    let after = verify::parse_clean(&sorted)
        .map_err(|why| FormatError::Unverified(format!("ordered imports do not parse: {why}")))?;
    if imports::imported(source, &file) != imports::imported(&sorted, &after) {
        return Err(unverified("ordering the imports changed what is imported"));
    }
    if verify::fingerprint_besides_imports(source, &file)
        != verify::fingerprint_besides_imports(&sorted, &after)
    {
        return Err(unverified("ordering the imports changed other code"));
    }
    Ok((sorted, after))
}

/// `source` with the changes `format` makes to its tokens, for comparing with its output.
pub fn with_token_rewrites(source: &str) -> Result<String, FormatError> {
    rewritten(source).map(|(text, _)| text)
}

fn verified(source: &str, options: Options) -> Result<String, FormatError> {
    let (source, first) = rewritten(source)?;
    let source = source.as_str();
    let output = print::print(source, &first, options);
    if output == source {
        return Ok(output);
    }
    let unverified = |why: String| FormatError::Unverified(why);
    let second = verify::parse_clean(&output)
        .map_err(|why| unverified(format!("output does not parse: {why}")))?;
    verify::check_parsed_semantics(source, &first, &output, &second).map_err(unverified)?;
    verify::check_comments(source, &output).map_err(unverified)?;
    let again = print::print(&output, &second, options);
    if again != output {
        return Err(FormatError::Unverified(
            "output is not stable under a second pass".to_owned(),
        ));
    }
    Ok(output)
}
