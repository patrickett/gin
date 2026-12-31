//! The printer. It re-emits the token stream of the source line by line: layout (indentation,
//! spacing, blank lines, field alignment) is decided here; tokens, comments and line breaks are
//! never invented, dropped or reordered. Spacing is invisible to the parser, which sees only
//! token kinds and the column at which a line starts, so the indentation map below is the one
//! step that can change meaning. It is order preserving, and `verify` checks the result anyway.

use std::collections::HashSet;

use ast::{SourceFile, TypeBody, TypeMember};
use lexer::TokenKind as K;

use crate::wrap::{self, Cell};
use crate::{Align, Options};

/// Columns per nesting level. `modules/` uses 4 throughout.
pub const INDENT: usize = 4;

/// A token of the tree's source file, by byte range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Tok {
    pub kind: K,
    pub start: usize,
    pub end: usize,
    /// A piece of a template ending at its `\(`, or beginning at its `)`.
    pub opens_hole: bool,
    pub closes_hole: bool,
}

impl Tok {
    pub fn text<'a>(&self, source: &'a str) -> &'a str {
        &source[self.start..self.end]
    }

    pub fn is_comment(&self) -> bool {
        is_comment(self.kind)
    }
}

pub(crate) fn is_comment(kind: K) -> bool {
    matches!(kind, K::Comment | K::DocComment | K::ModuleDocComment)
}

pub(crate) struct Line {
    /// Byte offset where the line begins.
    pub start: usize,
    /// Original indentation in columns (a tab counts 4, as in the parser's layout).
    pub column: usize,
    /// Code and comment tokens of this line; no `Newline`.
    pub tokens: Vec<Tok>,
}

impl Line {
    fn is_blank(&self) -> bool {
        self.tokens.is_empty()
    }

    fn is_comment_only(&self) -> bool {
        !self.tokens.is_empty() && self.tokens.iter().all(Tok::is_comment)
    }
}

pub(crate) fn tokens_of(file: &SourceFile) -> Vec<Tok> {
    file.tokens
        .iter()
        .map(|token| Tok {
            kind: token.kind,
            start: token.span.start(),
            end: token.span.end(),
            opens_hole: token.kind == K::String
                && file.text[token.span.to_range()].ends_with("\\("),
            closes_hole: token.kind == K::String
                && file.text[token.span.to_range()].starts_with(')'),
        })
        .collect()
}

pub(crate) fn split_lines(file: &SourceFile, tokens: &[Tok]) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut current: Vec<Tok> = Vec::new();
    let mut line_start = 0;
    for token in tokens {
        if token.kind == K::Newline {
            lines.push(finish(file, line_start, std::mem::take(&mut current)));
            line_start = token.end;
        } else {
            current.push(*token);
        }
    }
    if !current.is_empty() {
        lines.push(finish(file, line_start, current));
    }
    lines
}

/// A line that starts at byte `line_start`: only blanks lie between that and its first token.
fn finish(file: &SourceFile, line_start: usize, tokens: Vec<Tok>) -> Line {
    let column = tokens.first().map_or(0, |first| {
        file.text_of(ast::Span::new(line_start, first.start))
            .bytes()
            .map(|byte| if byte == b'\t' { 4 } else { 1 })
            .sum()
    });
    Line {
        start: line_start,
        column,
        tokens,
    }
}

/// Maps original line columns to canonical ones: a line deeper than the nearest enclosing line
/// is one level in; a line at an enclosing line's column takes that line's place. Equal columns
/// stay equal and deeper stays deeper, which is all the parser's layout compares.
struct Indents {
    stack: Vec<(usize, usize)>,
}

impl Indents {
    fn new() -> Self {
        Self {
            stack: vec![(0, 0)],
        }
    }

    fn place_code(&mut self, column: usize) -> usize {
        while self.stack.len() > 1 && self.stack.last().is_some_and(|top| top.0 > column) {
            self.stack.pop();
        }
        let top = *self.stack.last().expect("root entry");
        if top.0 == column {
            top.1
        } else {
            let new = top.1 + INDENT;
            self.stack.push((column, new));
            new
        }
    }

    /// Comments never open or close a body, so they only look the stack up.
    fn place_comment(&self, column: usize) -> usize {
        let at = self
            .stack
            .iter()
            .rev()
            .find(|entry| entry.0 <= column)
            .copied()
            .expect("root entry");
        if at.0 == column { at.1 } else { at.1 + INDENT }
    }
}

fn operand_end(kind: K) -> bool {
    matches!(
        kind,
        K::Id
            | K::Tag
            | K::Int
            | K::Float
            | K::String
            | K::Template
            | K::ParenClose
            | K::BracketClose
            | K::SelfInstance
            | K::SelfTag
    )
}

/// Tokens whose spacing is not decided here: it stays as written, one space or none.
fn as_written(kind: K) -> bool {
    matches!(
        kind,
        K::CurlyOpen | K::CurlyClose | K::Infer | K::Question | K::SlashOr | K::Unknown
    )
}

fn is_prefix(tokens: &[Tok], index: usize) -> bool {
    match tokens[index].kind {
        K::Pound => true,
        K::Minus => index == 0 || !operand_end(tokens[index - 1].kind),
        _ => false,
    }
}

/// Whether a space separates `tokens[index - 1]` from `tokens[index]`.
fn space_before(tokens: &[Tok], index: usize) -> bool {
    debug_assert!(index > 0);
    let (prev, next) = (tokens[index - 1], tokens[index]);
    let adjacent = prev.end == next.start;
    if next.is_comment() {
        return true;
    }
    if prev.opens_hole || next.closes_hole {
        return false;
    }
    if is_prefix(tokens, index - 1) && next.kind != K::Minus {
        return false;
    }
    // `.Name`, a case: spaced like an operand where one starts (`return .Empty`, `or .Empty`).
    // After an operand it is spaced as written: `f(x) .Empty` starts a result, `f(x).field`
    // reads a member.
    if next.kind == K::Dot
        && tokens
            .get(index + 1)
            .is_some_and(|name| name.kind == K::Tag)
    {
        if matches!(prev.kind, K::ParenOpen | K::BracketOpen) {
            return false;
        }
        return !operand_end(prev.kind) || !adjacent;
    }
    if matches!(
        next.kind,
        K::Comma | K::ColonSemi | K::Colon | K::ParenClose | K::BracketClose | K::Dot
    ) {
        return false;
    }
    if matches!(prev.kind, K::ParenOpen | K::BracketOpen | K::Dot) {
        return false;
    }
    if prev.kind == K::Comma && next.kind == K::Infer {
        return true;
    }
    if as_written(prev.kind) || as_written(next.kind) {
        return !adjacent;
    }
    if matches!(next.kind, K::ParenOpen | K::BracketOpen)
        && (operand_end(prev.kind) || prev.kind.keyword().is_some())
    {
        return !adjacent;
    }
    true
}

/// The start offset of each `(` closed up to the name before it: the parameters of a
/// declaration, where a space would say what is given back, and of a parameter written with a
/// function type, `f(value Int) Int`.
fn closed_up_parentheses(file: &SourceFile) -> HashSet<usize> {
    use ast::{Annotation, Expr, SyntaxNodeKind};
    let mut found = HashSet::new();
    for (node, _) in file.syntax_nodes() {
        let parameters = match node.kind {
            SyntaxNodeKind::Binding(binding) => {
                if let Some(written) = &binding.parameters {
                    let span = written.resolve_span(&file.span_table);
                    if span.start() < span.end() {
                        found.insert(span.start());
                    }
                }
                binding.parameters.as_ref()
            }
            SyntaxNodeKind::Expression(expression) => match &expression.value {
                Expr::FunctionType { parameters, .. } => Some(parameters),
                _ => None,
            },
            _ => None,
        };
        for parameter in parameters.into_iter().flat_map(|list| &list.value) {
            let parameter = &parameter.value;
            let Some(annotation) = &parameter.annotation else {
                continue;
            };
            if parameter.convention.is_none()
                && matches!(&annotation.value, Annotation::Expression(written)
                    if matches!(written.value, Expr::FunctionType { .. }))
            {
                found.insert(annotation.resolve_span(&file.span_table).start());
            }
        }
    }
    found
}

struct FieldLines {
    /// Start offsets of the name token of each field, one per line of a `has` body.
    names: HashSet<usize>,
}

fn field_lines(file: &SourceFile) -> FieldLines {
    let mut names = HashSet::new();
    let text: &str = &file.text;
    for item in &file.items {
        let ast::Item::Type(declaration) = &item.value else {
            continue;
        };
        let TypeBody::Has(members) = &declaration.body.value else {
            continue;
        };
        for member in members {
            let TypeMember::Binding(binding) = &member.value else {
                continue;
            };
            let name = binding.name.resolve_span(&file.span_table);
            let end = member.resolve_span(&file.span_table).end();
            let single_line = !text[name.start()..end.max(name.start())].contains('\n');
            if single_line
                && binding.parameters.is_none()
                && binding.value.is_none()
                && binding.contract.is_none()
                && binding.annotation.is_some()
            {
                names.insert(name.start());
            }
        }
    }
    FieldLines { names }
}

/// The `=` of each discriminant (`Name = literal` in the `or` list of an `is` declaration), by
/// the start offset of the operator, with the index of its declaration.
fn discriminant_operators(file: &SourceFile) -> Vec<(usize, usize)> {
    use ast::{BinaryOperator, Expr};
    let mut found = Vec::new();
    for (index, item) in file.items.iter().enumerate() {
        let ast::Item::Type(declaration) = &item.value else {
            continue;
        };
        let TypeBody::Is(root) = &declaration.body.value else {
            continue;
        };
        let mut pending = vec![root];
        while let Some(expression) = pending.pop() {
            if let Expr::Binary {
                left,
                operator,
                right,
            } = &expression.value
            {
                match operator.value {
                    BinaryOperator::Or => {
                        pending.push(left);
                        pending.push(right);
                    }
                    BinaryOperator::Equal
                        if matches!(left.value, Expr::Name(_) | Expr::Case { .. }) =>
                    {
                        found.push((operator.resolve_span(&file.span_table).start(), index));
                    }
                    _ => {}
                }
            }
        }
    }
    found
}

/// Pad the `=` of discriminants on adjacent lines of one declaration to one column, as fields are.
fn align_discriminants(
    lines: &[Line],
    placed: &[usize],
    built: &mut [Option<Vec<Cell>>],
    operators: &[(usize, usize)],
) {
    let position = |at: usize| -> Option<(usize, usize)> {
        let index = lines[at]
            .tokens
            .iter()
            .position(|t| operators.iter().any(|(start, _)| *start == t.start))?;
        let declaration = operators
            .iter()
            .find(|(start, _)| *start == lines[at].tokens[index].start)?
            .1;
        Some((index, declaration))
    };
    let column = |cells: &[Cell], indent: usize, index: usize| -> usize {
        indent
            + cells[..index]
                .iter()
                .enumerate()
                .map(|(n, c)| if n == 0 { 0 } else { c.gap } + c.text.chars().count())
                .sum::<usize>()
    };
    let mut at = 0;
    while at < lines.len() {
        let Some((_, declaration)) = position(at) else {
            at += 1;
            continue;
        };
        let mut end = at;
        while end + 1 < lines.len() && position(end + 1).is_some_and(|(_, d)| d == declaration) {
            end += 1;
        }
        if end > at {
            let widest = (at..=end)
                .map(|line| {
                    let (index, _) = position(line).expect("in the run");
                    column(
                        built[line].as_ref().expect("code line"),
                        placed[line],
                        index,
                    )
                })
                .max()
                .unwrap_or(0);
            for line in at..=end {
                let (index, _) = position(line).expect("in the run");
                let cells = built[line].as_mut().expect("code line");
                let before = column(cells, placed[line], index);
                cells[index].gap = widest - before + 1;
            }
        }
        at = end + 1;
    }
}

/// Columns from the start of `cells` to the start of `cells[index]`.
fn offset_of(cells: &[Cell], index: usize) -> usize {
    cells[..index]
        .iter()
        .enumerate()
        .map(|(n, c)| if n == 0 { 0 } else { c.gap } + c.text.chars().count())
        .sum::<usize>()
        + if index == 0 { 0 } else { cells[index].gap }
}

/// The cell indexes outside brackets.
fn outside_brackets(cells: &[Cell]) -> Vec<usize> {
    let mut depth = 0usize;
    let mut found = Vec::new();
    for (at, cell) in cells.iter().enumerate() {
        match cell.kind {
            K::ParenOpen | K::BracketOpen => depth += 1,
            K::ParenClose | K::BracketClose => depth = depth.saturating_sub(1),
            _ if depth == 0 => found.push(at),
            _ => {}
        }
    }
    found
}

/// Line up continuation lines that begin with `then` or `else` with what they answer, judged
/// from the nearest line above that is less indented as written:
///
/// * under a branch line `else when ...` (or `then when ...`), under that `when`;
/// * an `else` under a chain arm `condition then value`, under the arm's `then`.
///
/// The lines stay deeper than the line they continue, and lines that were level stay level, so
/// the parser's layout reads them the same.
fn align_branches(lines: &[Line], placed: &mut [usize], built: &[Option<Vec<Cell>>]) {
    for at in 0..lines.len() {
        let Some(cells) = &built[at] else { continue };
        if lines[at].is_comment_only() || !matches!(cells[0].kind, K::Then | K::Else) {
            continue;
        }
        let anchor = (0..at).rev().find(|&above| {
            built[above].is_some()
                && !lines[above].is_comment_only()
                && lines[above].column < lines[at].column
        });
        let Some(anchor) = anchor else { continue };
        let above = built[anchor].as_ref().expect("code line");
        let top = outside_brackets(above);
        let kinds: Vec<K> = top.iter().map(|&i| above[i].kind).collect();
        if matches!(kinds.first(), Some(K::Then | K::Else))
            && kinds.get(1) == Some(&K::When)
            && !kinds[2..].contains(&K::Then)
        {
            placed[at] = placed[anchor] + offset_of(above, top[1]);
        } else if cells[0].kind == K::Else && !kinds.contains(&K::When) && !kinds.contains(&K::Else)
        {
            if let Some(then) = top
                .iter()
                .copied()
                .find(|&i| i > 0 && above[i].kind == K::Then && i + 1 < above.len())
            {
                placed[at] = placed[anchor] + offset_of(above, then);
            }
        }
    }
}

/// Print `source`, which must use `\n` line endings and parse to `file`.
pub fn print(source: &str, file: &SourceFile, options: Options) -> String {
    let tokens = tokens_of(file);
    let lines = split_lines(file, &tokens);
    let fields = field_lines(file);
    let closed_up = closed_up_parentheses(file);
    let mut indents = Indents::new();
    // New indentation of every line, decided in order because it depends on the lines above.
    let mut placed: Vec<usize> = lines
        .iter()
        .map(|line| {
            if line.is_blank() {
                0
            } else if line.is_comment_only() {
                indents.place_comment(line.column)
            } else {
                indents.place_code(line.column)
            }
        })
        .collect();
    // Alignment width of each field line: the longest name in its run of adjacent fields. An
    // attribute line (`#inline`) between fields does not end a run; blank lines, comments and
    // anything else do.
    let mut name_width = vec![0usize; lines.len()];
    if options.align != Align::Off {
        let is_field = |at: usize| {
            let tokens = &lines[at].tokens;
            tokens.len() > 1
                && !tokens[0].is_comment()
                && !tokens[1].is_comment()
                && fields.names.contains(&tokens[0].start)
        };
        let is_attribute = |at: usize| lines[at].tokens.first().is_some_and(|t| t.kind == K::Pound);
        let mut run: Vec<usize> = Vec::new();
        let mut flush = |run: &mut Vec<usize>| {
            let width = run
                .iter()
                .map(|&at| lines[at].tokens[0].end - lines[at].tokens[0].start)
                .max()
                .unwrap_or(0);
            for &at in run.iter() {
                name_width[at] = width;
            }
            run.clear();
        };
        for at in 0..lines.len() {
            if is_field(at) && run.last().is_none_or(|&last| placed[last] == placed[at]) {
                run.push(at);
            } else if options.align == Align::ThroughAttributes
                && is_attribute(at)
                && !run.is_empty()
            {
                // Transparent: keeps the run open.
            } else {
                flush(&mut run);
                if is_field(at) {
                    run.push(at);
                }
            }
        }
        flush(&mut run);
    }
    // Cells of every line first: discriminant alignment looks across lines.
    let mut built: Vec<Option<Vec<Cell>>> = Vec::with_capacity(lines.len());
    for (at, line) in lines.iter().enumerate() {
        if line.is_blank() {
            built.push(None);
            continue;
        }
        let mut cells: Vec<Cell> = Vec::with_capacity(line.tokens.len());
        for (index, token) in line.tokens.iter().enumerate() {
            let gap = if index == 0 {
                0
            } else if index == 1 && name_width[at] > 0 {
                let first = line.tokens[0];
                name_width[at] - (first.end - first.start) + 1
            } else if closed_up.contains(&token.start) {
                0
            } else {
                usize::from(space_before(&line.tokens, index))
            };
            let text = token.text(source);
            cells.push(Cell {
                kind: token.kind,
                text: if token.is_comment() {
                    text.trim_end().to_owned()
                } else {
                    text.to_owned()
                },
                gap,
                prefix: is_prefix(&line.tokens, index),
            });
        }
        built.push(Some(cells));
    }
    if options.align != Align::Off {
        align_discriminants(&lines, &placed, &mut built, &discriminant_operators(file));
    }
    align_branches(&lines, &mut placed, &built);
    let mut out = String::with_capacity(source.len());
    let mut pending_blank = false;
    let mut wrote_any = false;
    for (at, cells) in built.into_iter().enumerate() {
        let Some(cells) = cells else {
            pending_blank = wrote_any;
            continue;
        };
        if pending_blank {
            out.push('\n');
            pending_blank = false;
        }
        wrote_any = true;
        for (indent, cells) in wrap::wrap(placed[at], cells, options.width) {
            for _ in 0..indent {
                out.push(' ');
            }
            for cell in &cells {
                for _ in 0..cell.gap {
                    out.push(' ');
                }
                out.push_str(&cell.text);
            }
            out.push('\n');
        }
    }
    out
}
