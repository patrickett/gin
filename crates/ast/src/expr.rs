use crate::{
    Annotation, Binding, Name, Parameter, PrefixedType, RefinementPredicate, SpanId, Spanned,
};

/// An expression and the span of the complete source expression.
pub type Expression = Spanned<Expr>;

/// Source expression forms, before name resolution, staging, or desugaring.
///
/// A capitalized name is still a name. Whether a dotted access denotes a
/// module member, record field, or method is determined outside this module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expr {
    Name(String),
    /// Written type-position syntax, not a value borrow or a convention.
    PrefixedType(PrefixedType),
    /// The spelling as written, quotes and escapes included; decoding belongs later.
    Literal(LiteralKind, String),
    Member {
        base: Box<Expression>,
        name: Name,
    },
    /// Only explicit application: `f()` is different from the name `f`.
    Call {
        callee: Box<Expression>,
        /// The list span includes existing parentheses; recovery may lack a closing one.
        arguments: Spanned<Vec<Spanned<Argument>>>,
    },
    Unary {
        operator: Spanned<UnaryOperator>,
        operand: Box<Expression>,
    },
    Binary {
        left: Box<Expression>,
        operator: Spanned<BinaryOperator>,
        right: Box<Expression>,
    },
    /// `#name`, a compile-time query: `#target` by itself, or called, as `#size(x)`. Which
    /// queries exist is the checker's to say.
    Query {
        hash: SpanId,
        name: Name,
    },
    /// `.Name`, a case named against its context: declared by the `or` list it is written in,
    /// or found in the expected type or the subject of a `when`. Never a name in scope.
    /// `name` is the `Name` expression the dot applies to.
    Case {
        dot: SpanId,
        name: Box<Expression>,
    },
    /// `in 0 to 255` as a member of an `or` list: the numbers of that range. `range` is what
    /// follows `in`, a written range or a range type.
    Within {
        in_keyword: SpanId,
        range: Box<Expression>,
    },
    /// `subject is Pattern` in a condition: whether the subject is that member, or that number.
    /// Binders of the pattern are not in scope outside a one-armed case.
    IsTest(Box<IsTest>),
    /// `name in Domain: value` inside parentheses: the value, checked in the domain. The
    /// parentheses are the enclosing `Group`.
    Bind(Box<Binding>),
    /// An explicit written cast, without conversion validity or construction authority.
    Cast {
        value: Box<Expression>,
        as_keyword: SpanId,
        target: Box<Expression>,
    },
    /// `(file Word, length Word) Word`, written as the target of `as`: the type of a function
    /// with these parameters and this result. No result is a function that returns nothing.
    FunctionType {
        parameters: Spanned<Vec<Spanned<Parameter>>>,
        result: Option<Box<Spanned<Annotation>>>,
    },
    /// Parentheses remain present rather than being discarded during parsing.
    Group(Box<Expression>),
    Block(Block),
    Array(Box<crate::ArrayExpression>),
    Sequence(Box<crate::SequenceExpression>),
    Repeat(Box<crate::RepeatExpression>),
    Select(Box<crate::SelectExpression>),
    NumericSelect(Box<crate::NumericSelectExpression>),
    /// Inclusive written range, without constant evaluation.
    Range {
        start: Box<Expression>,
        to_keyword: SpanId,
        end: Box<Expression>,
    },
    Loop(Box<crate::LoopExpression>),
    /// Ordinary consuming case syntax; resolution and exhaustiveness belong later.
    Match(Box<MatchExpression>),
    /// `when condition then value else other`: a branch chosen by a condition, with no
    /// patterns. What the condition may be is decided later.
    Conditional(Box<ConditionalExpression>),
    /// `when` alone on its line, then indented `condition then value` arms and a final
    /// `else value`: guarded arms tried in order.
    Chain(Box<ChainExpression>),
    /// A required expression absent from incomplete source; its span is zero-width.
    Missing,
    /// A written `base.` whose member name has not been supplied yet.
    IncompleteMember {
        base: Box<Expression>,
    },
}

/// The names of `a.b.c`, when the expression is a dotted path of names.
#[must_use]
pub fn dotted_names(expression: &Expression) -> Option<Vec<&str>> {
    match &expression.value {
        Expr::Name(name) => Some(vec![name.as_str()]),
        Expr::Member { base, name } => {
            let mut names = dotted_names(base)?;
            names.push(&name.value);
            Some(names)
        }
        _ => None,
    }
}

/// The test form of `is`: the pattern is a variant (with binders) or an integer literal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IsTest {
    pub subject: Expression,
    pub is_keyword: SpanId,
    pub pattern: Spanned<MatchPattern>,
}

/// A call argument is not a declaration or a local binding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Argument {
    Positional(Expression),
    Named {
        name: Name,
        value: Expression,
    },
    /// `name Type`, a payload field declared in place: `Reserved(storage Vacant(x))` in an `or`
    /// list or an inline result header. Not a value; the checker reads it in type position only.
    Typed {
        name: Name,
        annotation: Expression,
    },
}

/// Literal token categories, not runtime types or decoded constant values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiteralKind {
    Integer,
    Float,
    String,
}

/// Written prefix signs, without constant folding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOperator {
    Negate,
    /// `not condition`: it covers the comparison or test that follows it, up to `and`/`or`.
    Not,
    /// `deref value`: the value a `ref` or `mut` borrow refers to, handed over; only an
    /// `#unchecked` function may write it.
    Deref,
    /// `domain of T`: the declared range of a type. Its span covers both words.
    DomainOf,
}

/// Written binary operators. Dispatch and type-dependent meaning belong later.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOperator {
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
    Equal,
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
    BitAnd,
    BitOr,
    BitXor,
    ShiftLeft,
    ShiftRight,
    And,
    Or,
}

impl BinaryOperator {
    /// The source spelling.
    pub const fn symbol(self) -> &'static str {
        match self {
            Self::Add => "+",
            Self::Subtract => "-",
            Self::Multiply => "*",
            Self::Divide => "/",
            Self::Remainder => "%",
            Self::Equal => "=",
            Self::Less => "<",
            Self::LessOrEqual => "<=",
            Self::Greater => ">",
            Self::GreaterOrEqual => ">=",
            Self::BitAnd => "&",
            Self::BitOr => "|",
            Self::BitXor => "^",
            Self::ShiftLeft => "<<",
            Self::ShiftRight => ">>",
            Self::And => "and",
            Self::Or => "or",
        }
    }
}

/// A source-ordered body, without a synthesized result or separate return slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub statements: Vec<Spanned<Statement>>,
}

/// `where item, item ...` after a result: what a call guarantees. A claim relates values in
/// the state the call returns in; a transition says what a place lent `mut` holds then, in
/// terms of entry. Each transition `value` reads the state at entry, so those are
/// simultaneous. This retains source syntax only; which claims and places are allowed is
/// decided later.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Contract {
    pub where_keyword: SpanId,
    /// The `(` and `)` around the items, as a result variant's claims are written.
    pub open: Option<SpanId>,
    pub items: Vec<Spanned<ClauseItem>>,
    /// The `and` or `,` written between items: one fewer than the items.
    pub joiners: Vec<SpanId>,
    pub close: Option<SpanId>,
}

/// One item of a [`Contract`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClauseItem {
    /// `place :: value`
    Transition(Transition),
    /// A proposition over the result, the parameters and their entry values, without Boolean
    /// or proof requirements here. An unnamed result is compared with the leading-operator
    /// form (`>= 10`), as in a refinement.
    Claim(RefinementPredicate),
}

/// One `place :: value` clause of a [`Contract`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transition {
    /// A parameter or a field path of one, as in an assignment.
    pub place: Expression,
    /// The `::` token.
    pub operator: SpanId,
    pub value: Expression,
}

/// A written return, retaining an absent clause versus explicit recovery syntax.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReturnStatement {
    /// One written value; comma-separated returns use the ordinary sequence expression.
    pub value: Option<Expression>,
}

/// The inline conditional form of `when`, written on one line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConditionalExpression {
    pub when_keyword: SpanId,
    pub condition: Expression,
    pub then_keyword: SpanId,
    pub then_branch: Expression,
    pub else_keyword: SpanId,
    pub else_branch: Expression,
}

/// A subjectless `when` with indented guarded arms, ending in a required `else`.
///
/// A condition is any condition the inline conditional accepts, including an `x is Pattern`
/// test (an [`Expr::IsTest`]). Its `then` may follow on the next line. When `else` is absent
/// from the source, a diagnostic is reported, `else_keyword` is zero-width and `otherwise` is
/// [`Expr::Missing`]. Arms are tried in order; which condition holds is decided later.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainExpression {
    pub when_keyword: SpanId,
    pub arms: Vec<Spanned<ChainArm>>,
    pub else_keyword: SpanId,
    pub otherwise: Expression,
}

/// `condition then value`: one guarded arm of a [`ChainExpression`]. An arm that is a `return`
/// or an indented block has no `then`. Anything else without one is reported and its value is
/// [`Expr::Missing`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainArm {
    pub condition: Expression,
    pub then_keyword: Option<SpanId>,
    pub value: Expression,
}

/// `when condition` followed by `return` or an indented block: a statement.
///
/// The statement form differs from [`ConditionalExpression`]: it takes no `then`, its branches
/// are blocks, and they may `return`. Only an indented block takes an `else`. Whether the
/// statement is the body's value is decided later, by its position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhenStatement {
    pub when_keyword: SpanId,
    pub condition: Expression,
    pub then_block: Spanned<Block>,
    pub else_branch: Option<ElseBranch>,
}

/// `when subject is Pattern` followed by `return` or an indented block: one pattern,
/// where a [`MatchExpression`] has an arm for every member. The block runs when the subject is
/// that member; otherwise the statement is passed over. A `_` binder in the pattern discards
/// its field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhenIsStatement {
    pub when_keyword: SpanId,
    pub subject: Expression,
    pub is_keyword: SpanId,
    pub pattern: Spanned<MatchPattern>,
    pub then_block: Spanned<Block>,
    pub else_branch: Option<ElseBranch>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElseBranch {
    pub else_keyword: SpanId,
    pub block: Spanned<Block>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchExpression {
    pub when_keyword: SpanId,
    pub subject: Expression,
    pub is_keyword: SpanId,
    pub arms: Spanned<Vec<Spanned<MatchArm>>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchArm {
    pub pattern: Spanned<MatchPattern>,
    /// `and condition`, evaluated with the pattern's binders in scope.
    pub guard: Option<Guard>,
    pub then_keyword: Option<SpanId>,
    pub body: Expression,
}

/// The guard of a case arm: `pattern and condition then value`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Guard {
    pub and_keyword: SpanId,
    pub condition: Expression,
}

/// Written case patterns, without resolution, constant decoding, or coverage facts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MatchPattern {
    Variant(VariantPattern),
    /// An integer literal or its written unary negation, retaining exact source spans.
    Integer(Expression),
    /// A text literal: an arm of a case over an array of numbers.
    Text(Expression),
    /// `else value`: the arm taken when no other is. The only arm with no `then`.
    Else {
        else_keyword: SpanId,
    },
    /// `in Domain`: whether the subject lies in the domain's declared range. As a case arm over
    /// a union that holds numbers, `n in Domain` takes the number, bound to `n`.
    Domain {
        binder: Option<Name>,
        in_keyword: SpanId,
        domain: Expression,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VariantPattern {
    /// `Maybe(Point)` of `Maybe(Point).None`: the instance of a union whose case is named.
    pub qualifier: Option<Box<Expression>>,
    /// The `.` of `.Name`: the case is looked up in the subject's type, never in scope.
    pub dot: Option<SpanId>,
    /// Unresolved constructor spelling, not a call or a resolved type.
    pub constructor: Name,
    /// `None` retains bare nullary syntax, distinct from explicit `Empty()`.
    pub fields: Option<PatternFields>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatternFields {
    /// Zero-width, as `close` is, when the names are written without parentheses:
    /// `core.memory use Region, carve`.
    pub open: SpanId,
    /// Includes parentheses; empty and duplicate binders remain written syntax.
    pub binders: Spanned<Vec<Name>>,
    /// Beside each binder, the field it names when written `binder: field`; `None` for a
    /// bare binder. Same length as `binders`.
    pub selectors: Vec<Option<Name>>,
    /// Beside each binder, the pattern written in its place (`Flaw(OutOfMemory)`: the binder is
    /// the inner constructor's name, kept so spans and text agree). Only a case arm's pattern
    /// has any; same length as `binders`.
    pub nested: Vec<Option<Box<Spanned<VariantPattern>>>>,
    /// `...`: the fields no binder takes end here. The binders then name their fields.
    pub rest: Option<SpanId>,
    pub close: SpanId,
}

impl PatternFields {
    /// Each binder beside the field it takes: the field named after its colon, or its own name.
    pub fn named(&self) -> impl Iterator<Item = (&Name, &Name)> {
        self.binders
            .value
            .iter()
            .zip(&self.selectors)
            .map(|(binder, selector)| (binder, selector.as_ref().unwrap_or(binder)))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DestructureStatement {
    pub value: Expression,
    /// `use` after a module, `core.memory use Region`; `is` after a value, `region is
    /// Region(address, length)`.
    pub keyword: SpanId,
    pub pattern: Spanned<DestructurePattern>,
}

impl DestructureStatement {
    /// The value taken apart, inside any parentheses written around it:
    /// `domain of Byte` in `domain of Byte is lower to upper`.
    #[must_use]
    pub fn subject(&self) -> &Expression {
        let mut value = &self.value;
        while let Expr::Group(inner) = &value.value {
            value = inner;
        }
        value
    }

    /// [`Self::path`] spelled with its dots: `core.memory`.
    #[must_use]
    pub fn dotted(&self) -> Option<String> {
        let path = self.path()?;
        let names: Vec<&str> = path.iter().map(|name| name.value.as_str()).collect();
        Some(names.join("."))
    }

    /// `domain of Byte is lower to upper`: the two ends of a range.
    #[must_use]
    pub fn ends(&self) -> Option<(&Name, &Name)> {
        let DestructurePattern::Ends(fields) = &self.pattern.value else {
            return None;
        };
        let [lower, upper] = fields.binders.value.as_slice() else {
            return None;
        };
        Some((lower, upper))
    }

    /// The components of a value written as a dotted path of names, `core.memory` or `self`;
    /// `None` for any other value.
    #[must_use]
    pub fn path(&self) -> Option<Vec<Name>> {
        fn walk(expression: &Expression, path: &mut Vec<Name>) -> bool {
            match &expression.value {
                Expr::Name(name) => {
                    path.push(Spanned::new(name.clone(), expression.span_id));
                    true
                }
                Expr::Member { base, name } => {
                    let found = walk(base, path);
                    path.push(name.clone());
                    found
                }
                _ => false,
            }
        }
        let mut path = Vec::new();
        walk(&self.value, &mut path).then_some(path)
    }
}

/// What a destructure takes: the fields with the case or record they belong to written first,
/// the fields alone, taken from the value's own type, or the two ends of a range, `lower to
/// upper`, held as two plain binders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DestructurePattern {
    Case(VariantPattern),
    Fields(PatternFields),
    Ends(PatternFields),
}

impl DestructurePattern {
    /// The case or record named before the fields, when one is.
    #[must_use]
    pub fn case(&self) -> Option<&VariantPattern> {
        match self {
            Self::Case(pattern) => Some(pattern),
            Self::Fields(_) | Self::Ends(_) => None,
        }
    }

    #[must_use]
    pub fn fields(&self) -> Option<&PatternFields> {
        match self {
            Self::Case(pattern) => pattern.fields.as_ref(),
            Self::Fields(fields) | Self::Ends(fields) => Some(fields),
        }
    }
}

/// `place :: value`: the place holds the value afterwards. The place is a local or a field
/// path `a.b.c`; whether it may be reassigned is decided later.
///
/// `place +: value` is the compound form: the place holds `place + value` afterwards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssignStatement {
    pub place: Expression,
    /// The operator before the colon of a compound assignment.
    pub compound: Option<Spanned<BinaryOperator>>,
    /// The `::` token, or the `:` token of a compound assignment.
    pub operator: SpanId,
    pub value: Expression,
}

/// `receiver.method("a \(b) c")`. It stands for `receiver.method("a ")`,
/// `b.method(receiver)` and `receiver.method(" c")`, which
/// [`SourceFile::lower_templates`](crate::SourceFile::lower_templates) writes out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateStatement {
    /// The call as written: a method of a name or a field, given the whole template.
    pub call: Expression,
    /// Text and holes by turns, beginning and ending with text. A piece of text keeps its
    /// delimiters in its span (`"a \(`, `) c"`).
    pub parts: Vec<TemplatePart>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TemplatePart {
    Text(Expression),
    Hole(Expression),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Statement {
    Binding(Box<Binding>),
    /// Reassignment of a place; not a declaration.
    Assign(AssignStatement),
    /// Flat consuming-pattern syntax, without inferred ownership transfers.
    Destructure(DestructureStatement),
    Expression(Expression),
    /// The statement span includes `return`; no value is a bare return.
    Return(ReturnStatement),
    /// A conditional whose branches are statement blocks; `else` is optional.
    When(Box<WhenStatement>),
    /// A one-armed case: `when subject is Pattern then ...`.
    WhenIs(Box<WhenIsStatement>),
    /// A method call given a template, on a line of its own.
    Template(Box<TemplateStatement>),
    /// Rejected or unsupported statement retained by its span, with diagnostics.
    Error,
}
