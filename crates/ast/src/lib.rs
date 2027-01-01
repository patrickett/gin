//! Source syntax for Gin, without resolution, evaluation, or staging state.
//!
//! Its compiler dependency is `span`; the parser constructs these source occurrences
//! and semantic consumers interpret them without adding inferred facts to the tree.
//!
//! # Representation rules
//!
//! - Lists retain source order and duplicate occurrences.
//! - [`Spanned<T>`] locates syntax in this file's [`SpanTable`]. A [`SpanId`] is
//!   source provenance, not node identity or a key for semantic facts.
//! - Names, explicit calls, and named arguments have different representations.
//! - Annotations retain written header roles, never resolved types.
//! - Literal values are not decoded or evaluated; a literal holds its spelling.
//! - Grouping and explicit returns survive; there is no desugaring here.
//! - Recovery is explicit: missing expressions have zero-width spans; rejected
//!   source uses error items/statements, never a semantic placeholder.
//!
//! The structs are deliberately ordinary owned Rust data. Producers (including
//! the `parser` crate) are responsible for valid, UTF-8-aligned
//! spans, enclosing child spans, and source order. Construction does not
//! currently validate those invariants.

mod annotation;
mod collection;
mod domain;
mod expr;
mod item;
mod shape;
mod symbols;
mod template;
mod trivia;
mod type_prefix;
mod visit;

use std::sync::Arc;

pub use annotation::Annotation;
pub use collection::{
    ArrayExpression, ArrayLength, LoopExpression, LoopInvariant, NumericSelectExpression,
    RepeatExpression, SelectExpression, SequenceDelimiters, SequenceExpression,
};
pub use domain::{DomainBase, Refinement, RefinementPredicate, TypeDomain};
pub use expr::{
    Argument, AssignStatement, BinaryOperator, Block, ChainArm, ChainExpression, ClauseItem,
    ConditionalExpression, Contract, DestructurePattern, DestructureStatement, ElseBranch, Expr,
    Expression, Guard, IsTest, LiteralKind, MatchArm, MatchExpression, MatchPattern, PatternFields,
    ReturnStatement, Statement, TemplatePart, TemplateStatement, Transition, UnaryOperator,
    VariantPattern, WhenIsStatement, WhenStatement, dotted_names,
};
pub use item::{
    Binding, BindingConvention, BindingOperator, BindingValue, Convention, ExtraResult,
    FieldAttribute, Item, Parameter, ResultAlternative, TypeBody, TypeDeclaration, TypeMember,
};
pub use lexer::{Token as SourceToken, TokenKind as SourceTokenKind};
pub use shape::same_contract;
pub use span::{Span, SpanId, SpanTable, Spanned};
pub use symbols::{FileSymbols, FileSymbolsBuilder, Symbol};
pub use trivia::{Edit, Leaf, Leaves, Trivia, TriviaKind};
pub use type_prefix::{GroupPath, ParameterConvention, PrefixedType, TypePrefixKind};
pub use visit::{SyntaxNode, SyntaxNodeKind};

/// An identifier's spelling and its own source location, without a resolved target.
pub type Name = Spanned<String>;

/// A source snapshot and the syntax occurrences represented in it.
///
/// `items` is not a symbol table. Repeated declarations, overloads, and type
/// extensions remain separate occurrences. `private` remains a source marker.
///
/// `tokens` is every token the source lexes to, in order: comments, newlines and
/// characters no token accepts included, a string as the one token it is. Only blanks
/// (spaces and tabs) lie between them, so the tokens and the gaps between them are the
/// text: [`SourceFile::text_of`] is any span's written form and [`SourceFile::print`] the
/// whole. There is no tree of tokens or edit operation yet. Syntax spans and the comment
/// inventory refer to this exact, unmodified snapshot.
///
/// Cloning shares the text, but clones the tree and span table. There is no
/// copy-on-write tree or stable identity across snapshots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceFile {
    pub text: Arc<str>,
    pub tokens: Vec<SourceToken>,
    pub span_table: SpanTable,
    pub items: Vec<Spanned<Item>>,
    /// All comments, including docs, in source order; no attachment heuristics.
    pub comments: Vec<Spanned<CommentKind>>,
    /// Every identifier's spelling, interned, reachable from its token's span.
    pub symbols: FileSymbols,
    /// The file's name in its module's directory, without `.gin`: `pointer` for
    /// `core/memory/pointer.gin`, which another file of the module names as `core.memory.pointer`.
    /// `None` for text that was not read from a module's directory.
    pub name: Option<String>,
}

impl SourceFile {
    /// Whether the tree was read from text. A tree built directly has none: its spans order and
    /// nest its nodes, and there is nothing written to hold them against.
    #[must_use]
    pub fn is_written(&self) -> bool {
        !self.text.is_empty()
    }

    /// Where the file ends: the end of its text, or of its last item when it has none.
    #[must_use]
    pub fn end_offset(&self) -> usize {
        if self.is_written() {
            return self.text.len();
        }
        self.items
            .last()
            .map_or(0, |item| self.span_table.get(item.span_id).end())
    }
}

/// Comment spelling comes from its span, including the comment introducer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommentKind {
    Ordinary,
    /// `---`
    Documentation,
    /// `--|`
    ModuleDocumentation,
}

impl SourceFile {
    /// The written form of `span`: the one place a span turns back into text.
    pub fn text_of(&self, span: Span) -> &str {
        self.text.get(span.to_range()).unwrap_or_default()
    }

    /// The written form of the span `id` names.
    pub fn text_of_id(&self, id: SpanId) -> &str {
        self.text_of(self.span_table.get(id))
    }

    /// The source rebuilt from its tokens and their trivia; `None` when they are not the whole
    /// file (see [`SourceFile::leaves`]).
    pub fn print(&self) -> Option<String> {
        self.leaves().map(|leaves| leaves.print(self))
    }
}
