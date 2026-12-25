use crate::{Convention, Expression, Name, SpanId, Spanned};

/// A written type-prefix keyword or punctuation, without effective ownership facts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypePrefixKind {
    Ref,
    Mut,
}

/// A written type prefix, without inferred groups, authority, or initialization facts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrefixedType {
    pub keyword: Spanned<TypePrefixKind>,
    pub group: Option<Spanned<GroupPath>>,
    pub target: Box<Expression>,
}

/// A written group path. Its enclosing span retains braces, dots, and spacing.
///
/// Recovery may retain no components or omit the closing brace. Names are never
/// fabricated or resolved into semantic group identities.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupPath {
    pub open: SpanId,
    pub components: Vec<Name>,
    pub close: Option<SpanId>,
}

/// A parameter keyword and its attached written group, if any.
///
/// The enclosing span covers both; the keyword span covers only `ref`, `mut` or
/// `end`. This does not synthesize a borrowed type or an implicit group.
/// The parser permits groups on `ref`/`mut`, not on `end`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParameterConvention {
    pub keyword: Spanned<Convention>,
    pub group: Option<Spanned<GroupPath>>,
}
