//! What the syntax tree says is at a position: a name (and the dotted path it is part of), a
//! marker, a `when`, the doc comment above a declaration. Everything here reads `ast` nodes by
//! their spans; nothing reads the source text to find its way.

use ast::{Expr, Expression, SourceFile, SyntaxNode, SyntaxNodeKind};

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
    /// The span of the binding this name is the name of.
    pub binding: Option<(usize, usize)>,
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

/// The name under (or ending at) `offset`. A position at the edge of a name may land on the
/// empty delimiter beside it, so the neighbouring offsets are asked too.
pub fn named_at(file: &SourceFile, offset: usize) -> Option<Named> {
    let candidates = [Some(offset), offset.checked_sub(1), offset.checked_add(1)];
    let (mut ancestors, found, name) = candidates.into_iter().flatten().find_map(|candidate| {
        let mut path = file.nodes_at(candidate);
        let found = path.pop()?;
        let SyntaxNodeKind::Name(name) = found.kind else {
            return None;
        };
        let touches = found.span.start() <= offset && offset <= found.span.end();
        touches.then_some((path, found, name))
    })?;
    let (start, end) = (found.span.start(), found.span.end());
    let parent = ancestors.last().and_then(expression);
    let qualifier = parent.and_then(|parent| match parent.value() {
        Expr::Member { base, name } if span_of(file, name.span_id).0 == start => {
            match base.value() {
                Expr::Name(qualifier) => Some(qualifier.clone()),
                _ => None,
            }
        }
        _ => None,
    });
    let path = parent.and_then(|parent| path_of(file, parent, &ancestors, start));
    let binding = ancestors.pop().and_then(|owner| match owner.kind {
        SyntaxNodeKind::Binding(binding) if span_of(file, binding.name.span_id).0 == start => {
            Some((owner.span.start(), owner.span.end()))
        }
        _ => None,
    });
    Some(Named {
        start,
        end,
        name: name.to_owned(),
        qualifier,
        path,
        binding,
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
    let found = file.nodes_at(offset).pop()?;
    matches!(found.kind, SyntaxNodeKind::WhenKeyword)
        .then(|| (found.span.start(), found.span.end()))
}

/// The marker (`#entry`, `#wrap`, `#infix('+')`, ...) written at `offset`.
pub fn marker_at(file: &SourceFile, offset: usize) -> Option<Marker> {
    file.nodes_at(offset).iter().rev().find_map(|node| {
        let SyntaxNodeKind::Marker(name) = node.kind else {
            return None;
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

/// The `---` doc comment directly above the declaration that starts at byte `start`: the
/// documentation comments on the lines before it, with no blank line between.
pub fn doc_comment(file: &SourceFile, start: usize) -> Option<String> {
    let leaves = file.leaves()?;
    let index = leaves.leaf_at(start)?;
    let comments = leaves.documentation_above(index);
    // A rule, `----`, is no documentation, and what stands above it is not of this declaration.
    let below_rule = comments
        .iter()
        .rposition(|span| file.text_of(*span).starts_with("----"))
        .map_or(0, |rule| rule + 1);
    let lines: Vec<&str> = comments[below_rule..]
        .iter()
        .map(|span| {
            let comment = file.text_of(*span).trim_end();
            let body = comment.strip_prefix("---").unwrap_or(comment);
            body.strip_prefix(' ').unwrap_or(body)
        })
        .collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}
