use crate::{E, Function, Ty, Writer, declaration::binding, expression::spelled};
use ast::{
    AssignStatement, BinaryOperator, Binding, BindingOperator, BindingValue, Block,
    DestructurePattern, DestructureStatement, ElseBranch, Expr, Expression, Guard, LoopExpression,
    LoopInvariant, MatchArm, MatchExpression, MatchPattern, PatternFields, ReturnStatement, SpanId,
    Spanned, Statement, VariantPattern, WhenStatement,
};
use std::rc::Rc;

#[derive(Clone)]
pub struct S(Rc<dyn Fn(&mut Writer) -> Statement>);

impl S {
    fn new(write: impl Fn(&mut Writer) -> Statement + 'static) -> Self {
        Self(Rc::new(write))
    }

    pub(crate) fn write(&self, writer: &mut Writer) -> Spanned<Statement> {
        writer.node(|writer| (self.0)(writer))
    }
}

impl From<E> for S {
    fn from(expression: E) -> Self {
        Self::new(move |writer| Statement::Expression(expression.write(writer)))
    }
}

impl From<Function> for S {
    fn from(function: Function) -> Self {
        assert!(!function.is_documented(), "a local has no documentation");
        Self::new(move |writer| Statement::Binding(Box::new(function.write(writer))))
    }
}

/// The statements on lines of their own, one level in.
pub(crate) fn block(writer: &mut Writer, statements: &[S]) -> Spanned<Block> {
    assert!(!statements.is_empty(), "a block has a statement");
    writer.indented(|writer| {
        writer.line();
        writer.node(|writer| {
            let mut written = Vec::with_capacity(statements.len());
            for (index, statement) in statements.iter().enumerate() {
                if index > 0 {
                    writer.line();
                }
                written.push(statement.write(writer));
            }
            Block {
                statements: written,
            }
        })
    })
}

#[must_use]
pub fn ret(value: impl Into<E>) -> S {
    let value = value.into();
    S::new(move |writer| {
        writer.token("return");
        writer.space();
        Statement::Return(ReturnStatement {
            value: Some(value.write(writer)),
        })
    })
}

#[must_use]
pub fn ret_nothing() -> S {
    S::new(|writer| {
        writer.token("return");
        Statement::Return(ReturnStatement { value: None })
    })
}

/// `name: value`
#[must_use]
pub fn bind(name: &str, value: impl Into<E>) -> S {
    local(name, None, BindingOperator::Colon, value.into())
}

/// `name type: value`
#[must_use]
pub fn bind_as(name: &str, ty: impl Into<Ty>, value: impl Into<E>) -> S {
    local(name, Some(ty.into()), BindingOperator::Colon, value.into())
}

/// `name := value`
#[must_use]
pub fn fix(name: &str, value: impl Into<E>) -> S {
    local(name, None, BindingOperator::ColonEquals, value.into())
}

/// `name type := value`
#[must_use]
pub fn fix_as(name: &str, ty: impl Into<Ty>, value: impl Into<E>) -> S {
    local(
        name,
        Some(ty.into()),
        BindingOperator::ColonEquals,
        value.into(),
    )
}

fn local(name: &str, ty: Option<Ty>, operator: BindingOperator, value: E) -> S {
    let name = name.to_owned();
    S::new(move |writer| {
        let local = bound_as(writer, &name, ty.as_ref(), operator, &value);
        Statement::Binding(Box::new(local))
    })
}

pub(crate) fn bound_as(
    writer: &mut Writer,
    name: &str,
    ty: Option<&Ty>,
    operator: BindingOperator,
    value: &E,
) -> Binding {
    let mut local = binding(writer.name(name));
    if let Some(ty) = ty {
        writer.space();
        local.annotation = Some(ty.write(writer));
    }
    if operator == BindingOperator::ColonEquals {
        writer.space();
    }
    local.value = Some(bound(writer, operator, value));
    local
}

pub(crate) fn bound(writer: &mut Writer, operator: BindingOperator, value: &E) -> BindingValue {
    let operator = writer.node(|writer| {
        writer.token(match operator {
            BindingOperator::Colon => ":",
            BindingOperator::ColonEquals => ":=",
        });
        operator
    });
    writer.space();
    BindingValue {
        operator,
        expression: value.write(writer),
    }
}

/// `place :: value`
#[must_use]
pub fn assign(place: impl Into<E>, value: impl Into<E>) -> S {
    let (place, value) = (place.into(), value.into());
    S::new(move |writer| {
        let place = place.write(writer);
        writer.space();
        let operator = writer.token("::");
        writer.space();
        Statement::Assign(AssignStatement {
            place,
            compound: None,
            operator,
            value: value.write(writer),
        })
    })
}

/// `place operator: value`
#[must_use]
pub fn update(place: impl Into<E>, operator: BinaryOperator, value: impl Into<E>) -> S {
    let (place, value) = (place.into(), value.into());
    S::new(move |writer| {
        let place = place.write(writer);
        writer.space();
        let compound = writer.node(|writer| {
            writer.token(spelled(operator).0);
            operator
        });
        let operator = writer.token(":");
        writer.space();
        Statement::Assign(AssignStatement {
            place,
            compound: Some(compound),
            operator,
            value: value.write(writer),
        })
    })
}

/// `value is Constructor(binder, ...)`
#[must_use]
pub fn take<const N: usize>(value: impl Into<E>, constructor: &str, binders: [&str; N]) -> S {
    let pattern = binders
        .into_iter()
        .fold(on(constructor), |pattern, name| pattern.with(name));
    take_as(value, pattern)
}

/// `value is Constructor(binder: field, ...)`, the constructor written without its dot
#[must_use]
pub fn take_as(value: impl Into<E>, taken: Pattern) -> S {
    let value = value.into();
    S::new(move |writer| {
        let value = value.write(writer);
        writer.space();
        let keyword = writer.token("is");
        writer.space();
        let pattern = writer.node(|writer| {
            DestructurePattern::Case(VariantPattern {
                qualifier: None,
                dot: None,
                constructor: writer.name(&taken.constructor),
                fields: Some(fields(writer, &taken.binders, taken.passes)),
            })
        });
        Statement::Destructure(DestructureStatement {
            value,
            keyword,
            pattern,
        })
    })
}

/// What stands for one field of a pattern, and the field it names.
#[derive(Clone)]
struct Binder {
    taken: Taken,
    field: Option<String>,
}

/// A name for the field, or a pattern it must match.
#[derive(Clone)]
pub enum Taken {
    Name(String),
    Pattern(Pattern),
}

impl From<&str> for Taken {
    fn from(name: &str) -> Self {
        Self::Name(name.to_owned())
    }
}

impl From<Pattern> for Taken {
    fn from(pattern: Pattern) -> Self {
        Self::Pattern(pattern)
    }
}

/// The fields a pattern takes, and whether `...` passes over the others.
fn fields(writer: &mut Writer, written: &[Binder], passes: bool) -> PatternFields {
    let mut selectors = Vec::with_capacity(written.len());
    let mut nested = Vec::with_capacity(written.len());
    let mut delimiters = None;
    let mut rest = None;
    let binders = writer.node(|writer| {
        let open = writer.token("(");
        let binders = writer.separated(written, |writer, binder| {
            let name = match &binder.taken {
                Taken::Name(name) => {
                    nested.push(None);
                    writer.name(name)
                }
                Taken::Pattern(pattern) => {
                    let pattern = writer.node(|writer| pattern.write(writer));
                    let name = pattern.value.constructor.clone();
                    nested.push(Some(Box::new(pattern)));
                    name
                }
            };
            selectors.push(binder.field.as_ref().map(|field| {
                writer.token(":");
                writer.space();
                writer.name(field)
            }));
            name
        });
        if passes {
            if !written.is_empty() {
                writer.token(",");
                writer.space();
            }
            rest = Some(writer.token("..."));
        }
        delimiters = Some((open, writer.token(")")));
        binders
    });
    let (open, close) = delimiters.expect("written above");
    PatternFields {
        open,
        binders,
        selectors,
        nested,
        rest,
        close,
    }
}

/// `when condition` and an indented block
#[must_use]
pub fn when(condition: impl Into<E>, then: impl Into<Vec<S>>) -> S {
    choose(condition.into(), then.into(), None)
}

/// `when condition`, an indented block, and an `else` block
#[must_use]
pub fn when_else(
    condition: impl Into<E>,
    then: impl Into<Vec<S>>,
    otherwise: impl Into<Vec<S>>,
) -> S {
    choose(condition.into(), then.into(), Some(otherwise.into()))
}

fn choose(condition: E, then: Vec<S>, otherwise: Option<Vec<S>>) -> S {
    S::new(move |writer| {
        let when_keyword = writer.token("when");
        writer.space();
        let condition = condition.write(writer);
        let then_block = block(writer, &then);
        let else_branch = otherwise.as_ref().map(|otherwise| {
            writer.line();
            ElseBranch {
                else_keyword: writer.token("else"),
                block: block(writer, otherwise),
            }
        });
        Statement::When(Box::new(WhenStatement {
            when_keyword,
            condition,
            then_block,
            else_branch,
        }))
    })
}

/// A loop's header; [`Loop::run`] gives it a body.
#[derive(Clone)]
pub struct Loop {
    head: Head,
    invariant: Option<E>,
}

#[derive(Clone)]
enum Head {
    While(E),
    For(String, E),
}

/// `while condition do`
#[must_use]
pub fn while_true(condition: impl Into<E>) -> Loop {
    Loop {
        head: Head::While(condition.into()),
        invariant: None,
    }
}

/// `for binder in iterable do`
#[must_use]
pub fn for_each(binder: &str, iterable: impl Into<E>) -> Loop {
    Loop {
        head: Head::For(binder.to_owned(), iterable.into()),
        invariant: None,
    }
}

/// `for binder in lower to upper do`
#[must_use]
pub fn for_range(binder: &str, lower: impl Into<E>, upper: impl Into<E>) -> Loop {
    let (lower, upper) = (lower.into(), upper.into());
    for_each(
        binder,
        E::open(move |writer| {
            let start = Box::new(lower.write(writer));
            writer.space();
            let to_keyword = writer.token("to");
            writer.space();
            Expr::Range {
                start,
                to_keyword,
                end: Box::new(upper.write(writer)),
            }
        }),
    )
}

impl Loop {
    /// `where condition` before the `do`
    #[must_use]
    pub fn holding(mut self, invariant: impl Into<Option<E>>) -> Self {
        self.invariant = invariant.into();
        self
    }

    #[must_use]
    pub fn run(self, body: impl Into<Vec<S>>) -> S {
        let body = body.into();
        S::new(move |writer| {
            Statement::Expression(
                writer.node(|writer| Expr::Loop(Box::new(self.write(writer, &body)))),
            )
        })
    }

    fn write(&self, writer: &mut Writer, body: &[S]) -> LoopExpression {
        match &self.head {
            Head::While(condition) => {
                let while_keyword = writer.token("while");
                writer.space();
                let condition = condition.write(writer);
                let (invariant, do_keyword, body) = self.rest(writer, body);
                LoopExpression::While {
                    while_keyword,
                    condition,
                    invariant,
                    do_keyword,
                    body,
                }
            }
            Head::For(binder, iterable) => {
                let for_keyword = writer.token("for");
                writer.space();
                let binder = writer.name(binder);
                writer.space();
                let in_keyword = writer.token("in");
                writer.space();
                let iterable = iterable.write(writer);
                let (invariant, do_keyword, body) = self.rest(writer, body);
                LoopExpression::For {
                    for_keyword,
                    binder,
                    in_keyword,
                    iterable,
                    invariant,
                    do_keyword,
                    body,
                }
            }
        }
    }

    fn rest(&self, writer: &mut Writer, body: &[S]) -> (Option<LoopInvariant>, SpanId, Expression) {
        writer.space();
        let invariant = self.invariant.as_ref().map(|condition| {
            let where_keyword = writer.token("where");
            writer.space();
            let condition = condition.write(writer);
            writer.space();
            LoopInvariant {
                where_keyword,
                condition,
            }
        });
        let do_keyword = writer.token("do");
        (invariant, do_keyword, block_value(writer, body))
    }
}

pub(crate) fn block_value(writer: &mut Writer, statements: &[S]) -> Expression {
    let block = block(writer, statements);
    Spanned::new(Expr::Block(block.value), block.span_id)
}

/// The case a value must be; what an arm does with it makes it an [`Arm`].
#[derive(Clone)]
pub struct Pattern {
    constructor: String,
    binders: Vec<Binder>,
    passes: bool,
}

#[derive(Clone)]
pub struct Arm {
    choice: Choice,
    outcome: Outcome,
}

/// What an arm is chosen by: a pattern with an optional `and condition`, or `else`.
#[derive(Clone)]
pub struct Choice {
    pattern: Option<Pattern>,
    guard: Option<E>,
}

#[derive(Clone)]
enum Outcome {
    Gives(E),
    Leaves(S),
    Runs(Vec<S>),
}

/// `.Constructor`
#[must_use]
pub fn on(constructor: &str) -> Pattern {
    Pattern {
        constructor: constructor.to_owned(),
        binders: Vec::new(),
        passes: false,
    }
}

/// `else`
#[must_use]
pub fn otherwise() -> Choice {
    Choice {
        pattern: None,
        guard: None,
    }
}

impl Pattern {
    /// One more field, in order: a name for it, or the pattern it must match.
    #[must_use]
    pub fn with(self, taken: impl Into<Taken>) -> Self {
        self.binder(taken.into(), None)
    }

    /// `taken: field`
    #[must_use]
    pub fn with_field(self, taken: impl Into<Taken>, field: &str) -> Self {
        self.binder(taken.into(), Some(field.to_owned()))
    }

    fn binder(mut self, taken: Taken, field: Option<String>) -> Self {
        self.binders.push(Binder { taken, field });
        self
    }

    /// `...`, for the fields no binder takes
    #[must_use]
    pub fn passing_the_rest(mut self) -> Self {
        self.passes = true;
        self
    }

    /// `pattern and condition`
    #[must_use]
    pub fn and(self, condition: impl Into<E>) -> Choice {
        Choice {
            pattern: Some(self),
            guard: Some(condition.into()),
        }
    }

    #[must_use]
    pub fn then(self, value: impl Into<E>) -> Arm {
        Choice::from(self).then(value)
    }

    #[must_use]
    pub fn ret(self, value: impl Into<E>) -> Arm {
        Choice::from(self).ret(value)
    }

    #[must_use]
    pub fn ret_nothing(self) -> Arm {
        Choice::from(self).ret_nothing()
    }

    #[must_use]
    pub fn run(self, statements: impl Into<Vec<S>>) -> Arm {
        Choice::from(self).run(statements)
    }

    fn write(&self, writer: &mut Writer) -> VariantPattern {
        VariantPattern {
            qualifier: None,
            dot: Some(writer.token(".")),
            constructor: writer.name(&self.constructor),
            fields: (self.passes || !self.binders.is_empty())
                .then(|| fields(writer, &self.binders, self.passes)),
        }
    }
}

impl From<Pattern> for Choice {
    fn from(pattern: Pattern) -> Self {
        Self {
            pattern: Some(pattern),
            guard: None,
        }
    }
}

impl Choice {
    /// `then value`, or `else value`
    #[must_use]
    pub fn then(self, value: impl Into<E>) -> Arm {
        self.arm(Outcome::Gives(value.into()))
    }

    #[must_use]
    pub fn ret(self, value: impl Into<E>) -> Arm {
        self.arm(Outcome::Leaves(ret(value)))
    }

    #[must_use]
    pub fn ret_nothing(self) -> Arm {
        self.arm(Outcome::Leaves(ret_nothing()))
    }

    /// The statements on lines of their own.
    #[must_use]
    pub fn run(self, statements: impl Into<Vec<S>>) -> Arm {
        self.arm(Outcome::Runs(statements.into()))
    }

    fn arm(self, outcome: Outcome) -> Arm {
        Arm {
            choice: self,
            outcome,
        }
    }
}

impl Arm {
    fn write(&self, writer: &mut Writer) -> MatchArm {
        let pattern = writer.node(|writer| match &self.choice.pattern {
            Some(pattern) => MatchPattern::Variant(pattern.write(writer)),
            None => MatchPattern::Else {
                else_keyword: writer.token("else"),
            },
        });
        let guard = self.choice.guard.as_ref().map(|condition| {
            writer.space();
            let and_keyword = writer.token("and");
            writer.space();
            Guard {
                and_keyword,
                condition: condition.write(writer),
            }
        });
        let mut then_keyword = None;
        let body = match &self.outcome {
            Outcome::Gives(value) => {
                writer.space();
                if self.choice.pattern.is_some() {
                    then_keyword = Some(writer.token("then"));
                    writer.space();
                }
                value.write(writer)
            }
            Outcome::Leaves(statement) => {
                writer.space();
                writer.node(|writer| {
                    Expr::Block(Block {
                        statements: vec![statement.write(writer)],
                    })
                })
            }
            Outcome::Runs(statements) => block_value(writer, statements),
        };
        MatchArm {
            pattern,
            guard,
            then_keyword,
            body,
        }
    }
}

/// `when subject is` and an arm on each line
#[must_use]
pub fn when_is(subject: impl Into<E>, arms: impl Into<Vec<Arm>>) -> E {
    let (subject, arms) = (subject.into(), arms.into());
    assert!(!arms.is_empty(), "a case has an arm");
    E::open(move |writer| {
        let when_keyword = writer.token("when");
        writer.space();
        let subject = subject.write(writer);
        writer.space();
        let is_keyword = writer.token("is");
        let arms = writer.indented(|writer| {
            writer.line();
            writer.node(|writer| {
                let mut written = Vec::with_capacity(arms.len());
                for (index, arm) in arms.iter().enumerate() {
                    if index > 0 {
                        writer.line();
                    }
                    written.push(writer.node(|writer| arm.write(writer)));
                }
                written
            })
        });
        Expr::Match(Box::new(MatchExpression {
            when_keyword,
            subject,
            is_keyword,
            arms,
        }))
    })
}
