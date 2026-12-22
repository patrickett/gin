//! What the syntax tree says is at a position: a name (and the dotted path it is part of), a
//! marker, a `when`, the doc comment above a declaration. Everything here reads `ast` nodes by
//! their spans; nothing reads the source text to find its way.

use ast::{
    CommentKind, Expr, Expression, FieldAttribute, Item, SourceFile, SyntaxNode, SyntaxNodeKind,
};

use crate::position::LineIndex;

/// The name node at a position, and what surrounds it in the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    pub start: usize,
    pub end: usize,
    pub name: String,
    /// The name written before this one's dot (`Union` in `Union.Variant`), when it is a name.
    pub qualifier: Option<String>,
    /// The dotted names of a path of names it is part of, and which of them this is.
    pub path: Option<Path>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Path {
    pub names: Vec<(usize, usize, String)>,
    pub at: usize,
}

impl Path {
    /// The names up to and including the one under the cursor.
    pub fn written(&self) -> Vec<&str> {
        self.names[..=self.at]
            .iter()
            .map(|(_, _, name)| name.as_str())
            .collect()
    }
}

/// A written marker: the `#name` lines and field attributes the checker does not resolve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Marker {
    pub name: &'static str,
    pub start: usize,
    pub end: usize,
}

fn span_of(file: &SourceFile, id: ast::SpanId) -> (usize, usize) {
    let span = file.span_table.get(id);
    (span.start(), span.end())
}

fn expression<'a>(node: &SyntaxNode<'a>) -> Option<&'a Expression> {
    match node.kind {
        SyntaxNodeKind::Expression(expression) => Some(expression),
        _ => None,
    }
}

fn is_name(kind: &SyntaxNodeKind<'_>) -> bool {
    matches!(
        kind,
        SyntaxNodeKind::Name(_)
            | SyntaxNodeKind::PatternBinder(_)
            | SyntaxNodeKind::PatternSelector(_)
            | SyntaxNodeKind::ResultBinder(_)
            | SyntaxNodeKind::LoopBinder(_)
    )
}

/// The name under (or ending at) `offset`. A position at the edge of a name may land on the
/// empty delimiter beside it, so the neighbouring offsets are asked too.
pub fn named_at(file: &SourceFile, offset: usize) -> Option<Named> {
    let candidates = [Some(offset), offset.checked_sub(1), offset.checked_add(1)];
    let found = candidates.into_iter().flatten().find_map(|candidate| {
        let found = file
            .text
            .is_char_boundary(candidate)
            .then(|| file.node_at_offset(candidate))??;
        let touches = found.node.span.start() <= offset && offset <= found.node.span.end();
        (is_name(&found.node.kind) && touches).then_some(found)
    })?;
    let name: &str = match found.node.kind {
        SyntaxNodeKind::Name(name) => name,
        SyntaxNodeKind::PatternBinder(name)
        | SyntaxNodeKind::PatternSelector(name)
        | SyntaxNodeKind::ResultBinder(name)
        | SyntaxNodeKind::LoopBinder(name) => &name.value,
        _ => return None,
    };
    let (start, end) = (found.node.span.start(), found.node.span.end());
    let parent = found.ancestors.last().and_then(expression);
    let qualifier = parent.and_then(|parent| match parent.value() {
        Expr::Member { base, name } if span_of(file, name.span_id).0 == start => {
            match base.value() {
                Expr::Name(qualifier) => Some(qualifier.clone()),
                _ => None,
            }
        }
        _ => None,
    });
    let path = parent.and_then(|parent| path_of(file, parent, &found.ancestors, start));
    Some(Named {
        start,
        end,
        name: name.to_owned(),
        qualifier,
        path,
    })
}

/// The path of names containing the name at `start`, when the whole chain is names only.
fn path_of(
    file: &SourceFile,
    parent: &Expression,
    ancestors: &[SyntaxNode<'_>],
    start: usize,
) -> Option<Path> {
    let is_ours = match parent.value() {
        Expr::Name(_) => true,
        Expr::Member { name, .. } => span_of(file, name.span_id).0 == start,
        _ => false,
    };
    if !is_ours {
        return None;
    }
    let mut top = parent;
    for ancestor in ancestors.iter().rev().skip(1) {
        let Some(outer) = expression(ancestor) else {
            break;
        };
        match outer.value() {
            Expr::Member { base, .. }
                if span_of(file, base.span_id) == span_of(file, top.span_id) =>
            {
                top = outer;
            }
            _ => break,
        }
    }
    let mut names = Vec::new();
    chain(file, top, &mut names)?;
    let at = names.iter().position(|(s, _, _)| *s == start)?;
    (names.len() >= 2).then_some(Path { names, at })
}

fn chain(
    file: &SourceFile,
    expression: &Expression,
    names: &mut Vec<(usize, usize, String)>,
) -> Option<()> {
    match expression.value() {
        Expr::Name(name) => {
            let (start, end) = span_of(file, expression.span_id);
            names.push((start, end, name.clone()));
            Some(())
        }
        Expr::Member { base, name } => {
            chain(file, base, names)?;
            let (start, end) = span_of(file, name.span_id);
            names.push((start, end, name.value.clone()));
            Some(())
        }
        _ => None,
    }
}

/// The start of the `when` keyword under `offset`.
pub fn when_at(file: &SourceFile, offset: usize) -> Option<(usize, usize)> {
    let found = file.node_at_offset(offset)?;
    matches!(found.node.kind, SyntaxNodeKind::WhenKeyword)
        .then(|| (found.node.span.start(), found.node.span.end()))
}

/// The marker (`#entry`, `#wrap`, `#infix('+')`, ...) written at `offset`.
pub fn marker_at(file: &SourceFile, offset: usize) -> Option<Marker> {
    let found = file.node_at_offset(offset)?;
    std::iter::once(&found.node)
        .chain(found.ancestors.iter().rev())
        .find_map(|node| {
            let name = match node.kind {
                SyntaxNodeKind::Item(item) => match item.value() {
                    Item::Private => "private",
                    Item::Entry => "entry",
                    Item::Unchecked => "unchecked",
                    Item::Wrap => "wrap",
                    Item::Unrestricted => "unrestricted",
                    _ => return None,
                },
                SyntaxNodeKind::FieldAttribute(attribute) => match attribute.value() {
                    FieldAttribute::Private { .. } => "private",
                    FieldAttribute::Infix { .. } => "infix",
                    FieldAttribute::Inline { .. } => "inline",
                    FieldAttribute::Unchecked { .. } => "unchecked",
                },
                _ => return None,
            };
            Some(Marker {
                name,
                start: node.span.start(),
                end: node.span.end(),
            })
        })
}

/// The text a node's span covers: the one place a span is turned back into written text.
pub fn written(file: &SourceFile, start: usize, end: usize) -> &str {
    file.text_of(ast::Span::new(start, end))
}

/// The `---` doc comment directly above the declaration that starts at byte `start`: the run of
/// documentation comments, one per line, whose last line is the line before it.
pub fn doc_comment(file: &SourceFile, start: usize) -> Option<String> {
    let index = LineIndex::new(&file.text);
    let line = |byte: usize| index.position(&file.text, byte).line;
    let mut next_line = line(start);
    let mut lines: Vec<&str> = Vec::new();
    for comment in file.comments.iter().rev() {
        let (comment_start, comment_end) = span_of(file, comment.span_id);
        if comment_end > start {
            continue;
        }
        let documentation = matches!(comment.value(), CommentKind::Documentation);
        if !documentation || line(comment_start) + 1 != next_line {
            break;
        }
        let body = written(file, comment_start, comment_end).trim_end();
        let body = body.strip_prefix("---").unwrap_or(body);
        lines.push(body.strip_prefix(' ').unwrap_or(body));
        next_line = line(comment_start);
    }
    lines.reverse();
    (!lines.is_empty()).then(|| lines.join("\n"))
}
