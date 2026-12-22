//! Tokens with the trivia that belongs to them: the blanks, comments and skipped characters
//! between the tokens of a file, attached so that a token's full written form is its trivia and
//! its spelling, and the file is its tokens' full forms in order.
//!
//! A newline is a token (layout depends on it). Trivia before a newline that ends a line with
//! code on it trails that line's last token; any other trivia leads the token after it, so a
//! comment on a line of its own leads the newline that ends the line.

use std::ops::Range;

use crate::{CommentKind, SourceFile, SourceToken, SourceTokenKind, Span};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriviaKind {
    /// Spaces and tabs.
    Blank,
    Comment(CommentKind),
    /// A character no token accepts: it is kept, and diagnosed elsewhere.
    Skipped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Trivia {
    pub kind: TriviaKind,
    pub span: Span,
}

/// A token and its trivia, as ranges into [`Leaves::trivia`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leaf {
    pub token: SourceToken,
    leading: Range<usize>,
    trailing: Range<usize>,
}

/// The tokens of a file with their trivia, in source order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leaves {
    leaves: Vec<Leaf>,
    trivia: Vec<Trivia>,
    /// Trivia after the last token that trails no code: a file of comments alone, or a comment
    /// after the last newline.
    end: Range<usize>,
}

/// A replacement of one span of the file by text, made from leaves so that it cuts between
/// tokens and trivia, never inside one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub span: Span,
    pub text: String,
}

impl SourceFile {
    /// The file with `edits` applied: `None` when two overlap or one lies outside the file.
    pub fn edited(&self, edits: &[Edit]) -> Option<String> {
        let mut sorted: Vec<&Edit> = edits.iter().collect();
        sorted.sort_by_key(|edit| (edit.span.start(), edit.span.end()));
        let mut out = String::with_capacity(self.text.len());
        let mut at = 0;
        for edit in sorted {
            if edit.span.start() < at || edit.span.end() > self.text.len() {
                return None;
            }
            out.push_str(self.text.get(at..edit.span.start())?);
            out.push_str(&edit.text);
            at = edit.span.end();
        }
        out.push_str(self.text.get(at..)?);
        Some(out)
    }

    /// The tokens with their trivia. `None` when something other than a blank lies between two
    /// tokens, which would mean the token inventory is not the whole file.
    pub fn leaves(&self) -> Option<Leaves> {
        Leaves::of(self)
    }
}

fn comment_kind(kind: SourceTokenKind) -> Option<CommentKind> {
    match kind {
        SourceTokenKind::Comment => Some(CommentKind::Ordinary),
        SourceTokenKind::DocComment => Some(CommentKind::Documentation),
        SourceTokenKind::ModuleDocComment => Some(CommentKind::ModuleDocumentation),
        _ => None,
    }
}

impl Leaves {
    fn of(file: &SourceFile) -> Option<Self> {
        let mut leaves: Vec<Leaf> = Vec::new();
        let mut trivia: Vec<Trivia> = Vec::new();
        let mut pending = 0;
        let mut at = 0;
        for token in &file.tokens {
            let gap = file.text.get(at..token.span.start())?;
            if !gap.bytes().all(|b| b == b' ' || b == b'\t') {
                return None;
            }
            if !gap.is_empty() {
                trivia.push(Trivia {
                    kind: TriviaKind::Blank,
                    span: Span::new(at, token.span.start()),
                });
            }
            at = token.span.end();
            let kind = if let Some(comment) = comment_kind(token.kind) {
                TriviaKind::Comment(comment)
            } else if token.kind == SourceTokenKind::Unknown {
                TriviaKind::Skipped
            } else {
                let here = pending..trivia.len();
                pending = trivia.len();
                let ends_a_line_of_code = token.kind == SourceTokenKind::Newline
                    && leaves
                        .last()
                        .is_some_and(|last| last.token.kind != SourceTokenKind::Newline);
                let leading = if ends_a_line_of_code {
                    leaves.last_mut()?.trailing = here;
                    pending..pending
                } else {
                    here
                };
                leaves.push(Leaf {
                    token: *token,
                    leading,
                    trailing: pending..pending,
                });
                continue;
            };
            trivia.push(Trivia {
                kind,
                span: token.span,
            });
        }
        let tail = file.text.get(at..)?;
        if !tail.bytes().all(|b| b == b' ' || b == b'\t') {
            return None;
        }
        if !tail.is_empty() {
            trivia.push(Trivia {
                kind: TriviaKind::Blank,
                span: Span::new(at, file.text.len()),
            });
        }
        let rest = pending..trivia.len();
        let end = match leaves.last_mut() {
            Some(last) if last.token.kind != SourceTokenKind::Newline => {
                last.trailing = rest;
                trivia.len()..trivia.len()
            }
            _ => rest,
        };
        Some(Self {
            leaves,
            trivia,
            end,
        })
    }

    pub fn len(&self) -> usize {
        self.leaves.len()
    }

    pub fn is_empty(&self) -> bool {
        self.leaves.is_empty()
    }

    pub fn get(&self, index: usize) -> Option<&Leaf> {
        self.leaves.get(index)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Leaf> {
        self.leaves.iter()
    }

    pub fn leading(&self, leaf: &Leaf) -> &[Trivia] {
        &self.trivia[leaf.leading.clone()]
    }

    pub fn trailing(&self, leaf: &Leaf) -> &[Trivia] {
        &self.trivia[leaf.trailing.clone()]
    }

    /// The trivia after the last token that trails no code.
    pub fn end(&self) -> &[Trivia] {
        &self.trivia[self.end.clone()]
    }

    /// The leaf whose token begins at byte `offset`.
    pub fn leaf_at(&self, offset: usize) -> Option<usize> {
        let index = self
            .leaves
            .partition_point(|leaf| leaf.token.span.start() < offset);
        (self.leaves.get(index)?.token.span.start() == offset).then_some(index)
    }

    /// An edit replacing the tokens of `range`, and the trivia between them, by `text`; the
    /// trivia around them stays.
    pub fn replace(&self, range: Range<usize>, text: impl Into<String>) -> Option<Edit> {
        let first = self.leaves.get(range.start)?;
        let last = self.leaves.get(range.end.checked_sub(1)?)?;
        Some(Edit {
            span: Span::new(first.token.span.start(), last.token.span.end()),
            text: text.into(),
        })
    }

    /// An edit deleting the token of leaf `index` and the blanks after it, so the next token
    /// moves up to where it stood. `None` when no blank follows it, or anything else does.
    pub fn remove_token(&self, index: usize) -> Option<Edit> {
        let leaf = self.leaves.get(index)?;
        let next = self.leaves.get(index + 1)?;
        let blanks = self.leading(next);
        let only_blanks = !blanks.is_empty()
            && blanks.iter().all(|t| t.kind == TriviaKind::Blank)
            && self.trailing(leaf).is_empty();
        only_blanks.then(|| Edit {
            span: Span::new(leaf.token.span.start(), next.token.span.start()),
            text: String::new(),
        })
    }

    /// The indentation of the line leaf `index` is on: the blanks leading the first token of
    /// that line, or an empty span at the start of the token when none do.
    pub fn indentation(&self, index: usize) -> Option<Span> {
        let mut first = index.min(self.leaves.len().checked_sub(1)?);
        while first > 0 && self.leaves[first - 1].token.kind != SourceTokenKind::Newline {
            first -= 1;
        }
        let leaf = &self.leaves[first];
        let start = leaf.token.span.start();
        let blanks = self.leading(leaf);
        Some(match blanks {
            [only] if only.kind == TriviaKind::Blank => only.span,
            _ => Span::new(start, start),
        })
    }

    /// The documentation comments on the lines directly above leaf `index`, in source order: each
    /// on a line of its own, with no blank line between them or before the leaf.
    pub fn documentation_above(&self, index: usize) -> Vec<Span> {
        let mut found = Vec::new();
        let mut at = index;
        while at > 0 && self.leaves[at - 1].token.kind == SourceTokenKind::Newline {
            at -= 1;
            let comments: Vec<Span> = self
                .leading(&self.leaves[at])
                .iter()
                .filter(|t| t.kind == TriviaKind::Comment(CommentKind::Documentation))
                .map(|t| t.span)
                .collect();
            if comments.is_empty() {
                break;
            }
            found.extend(comments.into_iter().rev());
        }
        found.reverse();
        found
    }

    /// Whether any trivia lies between the tokens of `range` (not around them) and is a comment.
    pub fn has_comment_within(&self, range: Range<usize>) -> bool {
        let is_comment = |t: &Trivia| matches!(t.kind, TriviaKind::Comment(_));
        range.clone().any(|i| {
            let leaf = &self.leaves[i];
            let inner_leading = i > range.start && self.leading(leaf).iter().any(is_comment);
            let inner_trailing = i + 1 < range.end && self.trailing(leaf).iter().any(is_comment);
            inner_leading || inner_trailing
        })
    }

    /// Whether a newline token lies within `range`.
    pub fn has_newline_within(&self, range: Range<usize>) -> bool {
        self.leaves[range]
            .iter()
            .any(|leaf| leaf.token.kind == SourceTokenKind::Newline)
    }

    /// The leaves whose tokens lie within `span`: the tokens of a node.
    pub fn within(&self, span: Span) -> Range<usize> {
        let first = self
            .leaves
            .partition_point(|leaf| leaf.token.span.start() < span.start());
        let last = self
            .leaves
            .partition_point(|leaf| leaf.token.span.end() <= span.end());
        first..last.max(first)
    }

    /// The extent of the leaves `range` names, trivia included: from the start of the first
    /// leaf's leading trivia to the end of the last leaf's trailing trivia.
    pub fn full_span(&self, range: Range<usize>) -> Option<Span> {
        let first = self.leaves.get(range.start)?;
        let last = self.leaves.get(range.end.checked_sub(1)?)?;
        let start = self
            .leading(first)
            .first()
            .map_or(first.token.span.start(), |t| t.span.start());
        let end = self
            .trailing(last)
            .last()
            .map_or(last.token.span.end(), |t| t.span.end());
        Some(Span::new(start, end))
    }

    /// The text rebuilt from the leaves: each one's leading trivia, spelling and trailing trivia,
    /// then the trivia at the end.
    pub fn print(&self, file: &SourceFile) -> String {
        let mut out = String::with_capacity(file.text.len());
        let mut piece = |span: Span| out.push_str(file.text_of(span));
        for leaf in &self.leaves {
            self.leading(leaf).iter().for_each(|t| piece(t.span));
            piece(leaf.token.span);
            self.trailing(leaf).iter().for_each(|t| piece(t.span));
        }
        self.end().iter().for_each(|t| piece(t.span));
        out
    }
}
