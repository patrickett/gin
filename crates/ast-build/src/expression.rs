use crate::Writer;
use ast::{
    Annotation, Argument, ArrayExpression, ArrayLength, BinaryOperator, BindingOperator,
    ConditionalExpression, DomainBase, Expr, Expression, IsTest, LiteralKind, MatchPattern,
    PrefixedType, Refinement, RefinementPredicate, SelectExpression, SequenceDelimiters,
    SequenceExpression, SpanId, Spanned, TypeDomain, TypePrefixKind, UnaryOperator,
};
use std::ops::{Add, Div, Mul, Rem, Sub};
use std::rc::Rc;

const ATOM: u8 = u8::MAX;
const UNARY: u8 = 10;
const OPEN: u8 = 0;

#[derive(Clone)]
pub struct E {
    write: Rc<dyn Fn(&mut Writer) -> Expr>,
    precedence: u8,
}

impl E {
    pub(crate) fn open(write: impl Fn(&mut Writer) -> Expr + 'static) -> Self {
        Self::new(OPEN, write)
    }

    fn new(precedence: u8, write: impl Fn(&mut Writer) -> Expr + 'static) -> Self {
        Self {
            write: Rc::new(write),
            precedence,
        }
    }

    pub(crate) fn write(&self, writer: &mut Writer) -> Expression {
        writer.node(|writer| (self.write)(writer))
    }

    /// Parenthesized where the operators would otherwise read it as another tree.
    fn binding_at_least(self, precedence: u8) -> Self {
        if self.precedence < precedence {
            group(self)
        } else {
            self
        }
    }

    #[must_use]
    pub fn dot(self, member: &str) -> Self {
        let (base, member) = (self.binding_at_least(ATOM), member.to_owned());
        Self::new(ATOM, move |writer| {
            let base = Box::new(base.write(writer));
            writer.token(".");
            Expr::Member {
                base,
                name: writer.name(&member),
            }
        })
    }

    #[must_use]
    pub fn call(self, arguments: impl Into<Vec<E>>) -> Self {
        self.apply(arguments.into().into_iter().map(|e| (None, e)).collect())
    }

    #[must_use]
    pub fn call_named<const N: usize>(self, arguments: [(&str, E); N]) -> Self {
        self.apply(
            arguments
                .into_iter()
                .map(|(name, value)| (Some(name.to_owned()), value))
                .collect(),
        )
    }

    fn apply(self, arguments: Vec<(Option<String>, E)>) -> Self {
        let callee = self.binding_at_least(ATOM);
        Self::new(ATOM, move |writer| {
            let callee = Box::new(callee.write(writer));
            let arguments = writer.node(|writer| {
                writer.token("(");
                let written = writer.separated(&arguments, |writer, (name, value)| {
                    writer.node(|writer| match name {
                        None => Argument::Positional(value.write(writer)),
                        Some(name) => {
                            let name = writer.name(name);
                            writer.token(":");
                            writer.space();
                            Argument::Named {
                                name,
                                value: value.write(writer),
                            }
                        }
                    })
                });
                writer.token(")");
                written
            });
            Expr::Call { callee, arguments }
        })
    }

    /// `value as target`
    #[must_use]
    pub fn cast(self, target: impl Into<E>) -> Self {
        let (value, target) = (self.binding_at_least(ATOM), target.into());
        Self::open(move |writer| {
            let value = Box::new(value.write(writer));
            writer.space();
            let as_keyword = writer.token("as");
            writer.space();
            Expr::Cast {
                value,
                as_keyword,
                target: Box::new(target.write(writer)),
            }
        })
    }

    /// `value.[index]`
    #[must_use]
    pub fn at(self, index: impl Into<E>) -> Self {
        self.select(index.into(), None)
    }

    /// `value.[start; length]`
    #[must_use]
    pub fn part(self, start: impl Into<E>, length: impl Into<E>) -> Self {
        self.select(start.into(), Some(length.into()))
    }

    fn select(self, index: E, length: Option<E>) -> Self {
        let base = self.binding_at_least(ATOM);
        Self::new(ATOM, move |writer| {
            let base = base.write(writer);
            Expr::Select(Box::new(SelectExpression {
                base,
                dot: writer.token("."),
                open: writer.token("["),
                index: index.write(writer),
                length: length.as_ref().map(|length| array_length(writer, length)),
                close: writer.token("]"),
            }))
        })
    }

    #[must_use]
    pub fn and(self, right: impl Into<E>) -> Self {
        binary(self, BinaryOperator::And, right.into())
    }

    #[must_use]
    pub fn or(self, right: impl Into<E>) -> Self {
        binary(self, BinaryOperator::Or, right.into())
    }

    #[must_use]
    pub fn equals(self, right: impl Into<E>) -> Self {
        binary(self, BinaryOperator::Equal, right.into())
    }

    #[must_use]
    pub fn less(self, right: impl Into<E>) -> Self {
        binary(self, BinaryOperator::Less, right.into())
    }

    #[must_use]
    pub fn greater(self, right: impl Into<E>) -> Self {
        binary(self, BinaryOperator::Greater, right.into())
    }

    #[must_use]
    pub fn at_most(self, right: impl Into<E>) -> Self {
        binary(self, BinaryOperator::LessOrEqual, right.into())
    }

    #[must_use]
    pub fn at_least(self, right: impl Into<E>) -> Self {
        binary(self, BinaryOperator::GreaterOrEqual, right.into())
    }

    /// `value is number`
    #[must_use]
    pub fn is(self, number: i128) -> Self {
        let (subject, number) = (self.binding_at_least(COMPARISON + 1), int(number));
        Self::new(COMPARISON, move |writer| {
            let subject = subject.write(writer);
            writer.space();
            let is_keyword = writer.token("is");
            writer.space();
            Expr::IsTest(Box::new(IsTest {
                subject,
                is_keyword,
                pattern: writer.node(|writer| MatchPattern::Integer(number.write(writer))),
            }))
        })
    }

    /// `type where condition`
    #[must_use]
    pub fn given(self, condition: impl Into<E>) -> Ty {
        Ty::from(self).given(condition)
    }
}

impl From<&str> for E {
    fn from(spelling: &str) -> Self {
        name(spelling)
    }
}

impl From<i32> for E {
    fn from(value: i32) -> Self {
        int(value.into())
    }
}

macro_rules! arithmetic {
    ($($trait:ident $method:ident $operator:ident)*) => {$(
        impl<R: Into<E>> $trait<R> for E {
            type Output = E;
            fn $method(self, right: R) -> E {
                binary(self, BinaryOperator::$operator, right.into())
            }
        }
    )*};
}
arithmetic! { Add add Add Sub sub Subtract Mul mul Multiply Div div Divide Rem rem Remainder }

#[must_use]
pub fn name(spelling: &str) -> E {
    let spelling = spelling.to_owned();
    E::new(ATOM, move |writer| Expr::Name(writer.name(&spelling).value))
}

#[must_use]
pub fn int(value: i128) -> E {
    let digits = value.unsigned_abs().to_string();
    let literal = E::new(ATOM, move |writer| {
        writer.token(&digits);
        Expr::Literal(LiteralKind::Integer, digits.clone())
    });
    if value >= 0 {
        return literal;
    }
    E::new(UNARY, move |writer| Expr::Unary {
        operator: writer.node(|writer| {
            writer.token("-");
            UnaryOperator::Negate
        }),
        operand: Box::new(literal.write(writer)),
    })
}

#[must_use]
pub fn group(inner: E) -> E {
    E::new(ATOM, move |writer| {
        writer.token("(");
        let inner = inner.write(writer);
        writer.token(")");
        Expr::Group(Box::new(inner))
    })
}

/// `not condition`
#[must_use]
pub fn not(condition: impl Into<E>) -> E {
    let condition = condition.into().binding_at_least(COMPARISON);
    E::new(COMPARISON, move |writer| {
        let operator = writer.node(|writer| {
            writer.token("not");
            UnaryOperator::Not
        });
        writer.space();
        Expr::Unary {
            operator,
            operand: Box::new(condition.write(writer)),
        }
    })
}

/// `(name type: value)`
#[must_use]
pub fn inline(name: &str, ty: impl Into<Ty>, value: impl Into<E>) -> E {
    let (name, ty, value) = (name.to_owned(), ty.into(), value.into());
    group(E::open(move |writer| {
        Expr::Bind(Box::new(crate::statement::bound_as(
            writer,
            &name,
            Some(&ty),
            BindingOperator::Colon,
            &value,
        )))
    }))
}

/// `ref type`
#[must_use]
pub fn borrowed(ty: impl Into<E>) -> E {
    lent(ty.into(), "ref", TypePrefixKind::Ref)
}

/// `mut type`
#[must_use]
pub fn borrowed_mut(ty: impl Into<E>) -> E {
    lent(ty.into(), "mut", TypePrefixKind::Mut)
}

fn lent(ty: E, keyword: &'static str, kind: TypePrefixKind) -> E {
    let ty = ty.binding_at_least(UNARY);
    E::new(UNARY, move |writer| {
        let keyword = writer.node(|writer| {
            writer.token(keyword);
            kind
        });
        writer.space();
        Expr::PrefixedType(PrefixedType {
            keyword,
            group: None,
            target: Box::new(ty.write(writer)),
        })
    })
}

fn array_length(writer: &mut Writer, length: &E) -> ArrayLength {
    let separator = writer.token(";");
    writer.space();
    ArrayLength {
        separator,
        value: length.write(writer),
    }
}

/// The elements, and the commas between them.
fn listed(writer: &mut Writer, elements: &[E]) -> (Vec<Expression>, Vec<SpanId>) {
    let mut written = Vec::with_capacity(elements.len());
    let mut separators = Vec::with_capacity(elements.len());
    for (index, element) in elements.iter().enumerate() {
        if index > 0 {
            separators.push(writer.token(","));
            writer.space();
        }
        written.push(element.write(writer));
    }
    (written, separators)
}

/// `[element, ...]`
#[must_use]
pub fn array(elements: impl Into<Vec<E>>) -> E {
    let elements = elements.into();
    E::new(ATOM, move |writer| {
        let open = writer.token("[");
        let (written, separators) = listed(writer, &elements);
        Expr::Array(Box::new(ArrayExpression {
            open,
            labels: vec![None; written.len()],
            elements: written,
            separators,
            length: None,
            close: writer.token("]"),
        }))
    })
}

/// `[element; length]`
#[must_use]
pub fn array_of(element: impl Into<E>, length: impl Into<E>) -> E {
    let (element, length) = (element.into(), length.into());
    E::new(ATOM, move |writer| {
        let open = writer.token("[");
        let elements = vec![element.write(writer)];
        let length = Some(array_length(writer, &length));
        Expr::Array(Box::new(ArrayExpression {
            open,
            elements,
            labels: vec![None],
            separators: Vec::new(),
            length,
            close: writer.token("]"),
        }))
    })
}

/// `()`
#[must_use]
pub fn unit() -> E {
    tuple([])
}

/// `(element, ...)`, with the comma one element needs
#[must_use]
pub fn tuple(elements: impl Into<Vec<E>>) -> E {
    let elements = elements.into();
    E::new(ATOM, move |writer| {
        let open = writer.token("(");
        let (written, mut separators) = listed(writer, &elements);
        if elements.len() == 1 {
            separators.push(writer.token(","));
        }
        Expr::Sequence(Box::new(SequenceExpression {
            delimiters: SequenceDelimiters::Parenthesized {
                open,
                close: writer.token(")"),
            },
            elements: written,
            separators,
        }))
    })
}

/// `.Name`
#[must_use]
pub fn case(spelling: &str) -> E {
    let spelling = spelling.to_owned();
    E::new(ATOM, move |writer| Expr::Case {
        dot: writer.token("."),
        name: Box::new(writer.node(|writer| Expr::Name(writer.name(&spelling).value))),
    })
}

/// `when condition then value else other`
#[must_use]
pub fn pick(condition: impl Into<E>, then: impl Into<E>, otherwise: impl Into<E>) -> E {
    let (condition, then, otherwise) = (condition.into(), then.into(), otherwise.into());
    E::open(move |writer| {
        let when_keyword = writer.token("when");
        writer.space();
        let condition = condition.write(writer);
        writer.space();
        let then_keyword = writer.token("then");
        writer.space();
        let then_branch = then.write(writer);
        writer.space();
        let else_keyword = writer.token("else");
        writer.space();
        Expr::Conditional(Box::new(ConditionalExpression {
            when_keyword,
            condition,
            then_keyword,
            then_branch,
            else_keyword,
            else_branch: otherwise.write(writer),
        }))
    })
}

#[must_use]
pub fn binary(left: E, operator: BinaryOperator, right: E) -> E {
    let (spelling, precedence) = spelled(operator);
    let left = left.binding_at_least(if precedence == COMPARISON {
        precedence + 1
    } else {
        precedence
    });
    let right = right.binding_at_least(precedence + 1);
    E::new(precedence, move |writer| {
        let left = Box::new(left.write(writer));
        writer.space();
        let operator = writer.node(|writer| {
            writer.token(spelling);
            operator
        });
        writer.space();
        Expr::Binary {
            left,
            operator,
            right: Box::new(right.write(writer)),
        }
    })
}

const COMPARISON: u8 = 3;

pub(crate) fn spelled(operator: BinaryOperator) -> (&'static str, u8) {
    match operator {
        BinaryOperator::Multiply => ("*", 9),
        BinaryOperator::Divide => ("/", 9),
        BinaryOperator::Remainder => ("%", 9),
        BinaryOperator::Add => ("+", 8),
        BinaryOperator::Subtract => ("-", 8),
        BinaryOperator::ShiftLeft => ("<<", 7),
        BinaryOperator::ShiftRight => (">>", 7),
        BinaryOperator::BitAnd => ("&", 6),
        BinaryOperator::BitXor => ("^", 5),
        BinaryOperator::BitOr => ("|", 4),
        BinaryOperator::Equal => ("=", COMPARISON),
        BinaryOperator::Less => ("<", COMPARISON),
        BinaryOperator::LessOrEqual => ("<=", COMPARISON),
        BinaryOperator::Greater => (">", COMPARISON),
        BinaryOperator::GreaterOrEqual => (">=", COMPARISON),
        BinaryOperator::And => ("and", 2),
        BinaryOperator::Or => ("or", 1),
    }
}

/// What a parameter, field, result or local is declared as.
#[derive(Clone)]
pub struct Ty {
    base: Base,
    conditions: Vec<Condition>,
}

#[derive(Clone)]
enum Condition {
    Holds(E),
    Compares(BinaryOperator, E),
    Lies(Ty),
}

#[derive(Clone)]
enum Base {
    Unwritten,
    Is(E),
    Within(E, E),
    DomainOf(E),
    Providing(E),
}

/// `in lower to upper`
#[must_use]
pub fn within(lower: impl Into<E>, upper: impl Into<E>) -> Ty {
    Base::Within(lower.into(), upper.into()).into()
}

/// `in domain of type`
#[must_use]
pub fn domain_of(ty: impl Into<E>) -> Ty {
    Base::DomainOf(ty.into().binding_at_least(ATOM)).into()
}

/// `has trait`
#[must_use]
pub fn providing(trait_name: &str) -> Ty {
    Base::Providing(name(trait_name)).into()
}

/// `where condition` with no type before it
#[must_use]
pub fn given(condition: impl Into<E>) -> Ty {
    Ty::from(Base::Unwritten).given(condition)
}

impl From<Base> for Ty {
    fn from(base: Base) -> Self {
        Self {
            base,
            conditions: Vec::new(),
        }
    }
}

impl<T: Into<E>> From<T> for Ty {
    fn from(expression: T) -> Self {
        Base::Is(expression.into()).into()
    }
}

impl Ty {
    /// `type where condition`, and `and condition` for each one after the first
    #[must_use]
    pub fn given(mut self, condition: impl Into<E>) -> Self {
        self.conditions.push(Condition::Holds(
            condition.into().binding_at_least(COMPARISON),
        ));
        self
    }

    /// `type and operator value`, comparing what the type is of
    #[must_use]
    pub fn that_is(mut self, operator: BinaryOperator, value: impl Into<E>) -> Self {
        let value = value.into().binding_at_least(COMPARISON + 1);
        self.conditions.push(Condition::Compares(operator, value));
        self
    }

    /// `type and in lower to upper`
    #[must_use]
    pub fn also_within(mut self, lower: impl Into<E>, upper: impl Into<E>) -> Self {
        self.conditions.push(Condition::Lies(within(lower, upper)));
        self
    }

    pub(crate) fn write(&self, writer: &mut Writer) -> Spanned<Annotation> {
        writer.node(|writer| {
            let base = match &self.base {
                Base::Within(..) | Base::DomainOf(_) => {
                    return Annotation::Domain {
                        is_keyword: None,
                        domain: self.domain(writer),
                    };
                }
                Base::Providing(bound) => {
                    let has_keyword = writer.token("has");
                    writer.space();
                    return Annotation::Bound {
                        has_keyword,
                        bound: bound.write(writer),
                    };
                }
                Base::Unwritten => None,
                Base::Is(expression) => Some(expression.write(writer)),
            };
            match base {
                Some(expression) if self.conditions.is_empty() => {
                    Annotation::Expression(expression)
                }
                base => Annotation::Refined {
                    refinements: self.refinements(writer, base.is_some()),
                    base,
                },
            }
        })
    }

    pub(crate) fn domain(&self, writer: &mut Writer) -> Spanned<TypeDomain> {
        writer.node(|writer| {
            let in_keyword = Some(writer.token("in"));
            writer.space();
            let base = writer.node(|writer| match &self.base {
                Base::Within(lower, upper) => {
                    let lower = lower.write(writer);
                    writer.space();
                    let to_keyword = writer.token("to");
                    writer.space();
                    DomainBase::Range {
                        lower,
                        to_keyword,
                        upper: upper.write(writer),
                    }
                }
                Base::DomainOf(ty) => DomainBase::Expression(writer.node(|writer| {
                    let operator = writer.node(|writer| {
                        writer.token("domain of");
                        UnaryOperator::DomainOf
                    });
                    writer.space();
                    Expr::Unary {
                        operator,
                        operand: Box::new(ty.write(writer)),
                    }
                })),
                Base::Unwritten | Base::Is(_) | Base::Providing(_) => {
                    panic!("a domain has a range")
                }
            });
            TypeDomain {
                in_keyword,
                base,
                refinements: self.refinements(writer, true),
            }
        })
    }

    fn refinements(&self, writer: &mut Writer, after_type: bool) -> Vec<Spanned<Refinement>> {
        let mut written = Vec::with_capacity(self.conditions.len());
        for (index, condition) in self.conditions.iter().enumerate() {
            if after_type || index > 0 {
                writer.space();
            }
            written.push(writer.node(|writer| {
                let opens = index == 0 && matches!(condition, Condition::Holds(_));
                let joiner = writer.token(if opens { "where" } else { "and" });
                writer.space();
                let predicate = writer.node(|writer| match condition {
                    Condition::Holds(condition) => {
                        RefinementPredicate::Expression(condition.write(writer))
                    }
                    Condition::Compares(operator, value) => {
                        let operator = writer.node(|writer| {
                            writer.token(spelled(*operator).0);
                            *operator
                        });
                        writer.space();
                        RefinementPredicate::ImplicitComparison {
                            operator,
                            right: value.write(writer),
                        }
                    }
                    Condition::Lies(ty) => RefinementPredicate::ImplicitDomain(ty.domain(writer)),
                });
                Refinement { joiner, predicate }
            }));
        }
        written
    }
}
