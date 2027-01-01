use crate::statement::{block_value, bound};
use crate::{E, S, Ty, Writer, case};
use ast::{
    Argument, BinaryOperator, Binding, BindingOperator, BindingValue, ClauseItem, Contract,
    Convention, Expr, Expression, FieldAttribute, Item, Name, Parameter, ParameterConvention,
    RefinementPredicate, ResultAlternative, SourceFile, Spanned, Transition, TypeBody,
    TypeDeclaration, TypeMember,
};

pub(crate) fn binding(name: Name) -> Binding {
    Binding {
        attributes: Vec::new(),
        name,
        parameters: None,
        convention: None,
        result_binder: None,
        annotation: None,
        contract: None,
        alternatives: Vec::new(),
        extra_results: Vec::new(),
        value: None,
    }
}

#[derive(Clone)]
struct Param {
    name: String,
    convention: Option<Convention>,
    ty: Option<Ty>,
}

impl Param {
    fn new(name: &str, convention: Option<Convention>, ty: Option<Ty>) -> Self {
        Self {
            name: name.to_owned(),
            convention,
            ty,
        }
    }
}

#[derive(Clone)]
pub struct Function {
    name: String,
    documentation: String,
    parameters: Vec<Param>,
    result: Option<Ty>,
    infix: Option<String>,
    cases: Vec<(Ty, Vec<Promise>)>,
    promises: Vec<Promise>,
    body: Option<Body>,
}

#[derive(Clone)]
enum Body {
    Block(Vec<S>),
    Value(E),
}

/// `name():` with a body of `return` until one is given
#[must_use]
pub fn function(name: &str) -> Function {
    Function {
        name: name.to_owned(),
        documentation: String::new(),
        parameters: Vec::new(),
        result: None,
        infix: None,
        cases: Vec::new(),
        promises: Vec::new(),
        body: Some(Body::Block(vec![crate::ret_nothing()])),
    }
}

impl Function {
    #[must_use]
    pub fn param(self, name: &str, ty: impl Into<Ty>) -> Self {
        self.parameter(name, None, Some(ty.into()))
    }

    /// A parameter with no written type: a type parameter, or `self`.
    #[must_use]
    pub fn bare(self, name: &str) -> Self {
        self.parameter(name, None, None)
    }

    #[must_use]
    pub fn passed(self, name: &str, convention: Convention) -> Self {
        self.parameter(name, Some(convention), None)
    }

    #[must_use]
    pub fn passed_as(self, name: &str, convention: Convention, ty: impl Into<Ty>) -> Self {
        self.parameter(name, Some(convention), Some(ty.into()))
    }

    fn parameter(mut self, name: &str, convention: Option<Convention>, ty: Option<Ty>) -> Self {
        self.parameters.push(Param::new(name, convention, ty));
        self
    }

    #[must_use]
    pub fn gives(mut self, ty: impl Into<Ty>) -> Self {
        self.result = Some(ty.into());
        self
    }

    /// `.Case(type, ...) where (promise, ...)`, and `or` before each one after the first
    #[must_use]
    pub fn gives_case(mut self, case: E, promises: impl Into<Vec<Promise>>) -> Self {
        self.cases.push((case.into(), promises.into()));
        self
    }

    #[must_use]
    pub fn body(mut self, statements: impl Into<Vec<S>>) -> Self {
        self.body = Some(Body::Block(statements.into()));
        self
    }

    /// `name(): value` on one line
    #[must_use]
    pub fn value(mut self, value: impl Into<E>) -> Self {
        self.body = Some(Body::Value(value.into()));
        self
    }

    /// No body, as a trait's required method is written.
    #[must_use]
    pub fn required(mut self) -> Self {
        self.body = None;
        self
    }

    /// `--- text` on the lines above
    #[must_use]
    pub fn documented(mut self, text: &str) -> Self {
        self.documentation = text.to_owned();
        self
    }

    pub(crate) fn is_documented(&self) -> bool {
        !self.documentation.is_empty()
    }

    /// `#infix('operator')` on the line above
    #[must_use]
    pub fn infix(mut self, operator: &str) -> Self {
        self.infix = Some(format!("'{operator}'"));
        self
    }

    /// `#unchecked` on the line above
    #[must_use]
    pub fn unchecked(self) -> Declaration {
        Declaration::Marked(Marker::Unchecked, Box::new(self.into()))
    }

    /// `where place :: value`, and `, place :: value` for each one after the first
    #[must_use]
    pub fn leaves(mut self, place: impl Into<E>, value: impl Into<E>) -> Self {
        self.promises.push(leaves(place, value));
        self
    }

    pub(crate) fn write(&self, writer: &mut Writer) -> Binding {
        let attribute = self.infix.as_ref().map(|operator| {
            let attribute = writer.node(|writer| FieldAttribute::Infix {
                hash: writer.token("#"),
                keyword: writer.token("infix"),
                open: writer.token("("),
                operator: writer.node(|writer| {
                    writer.token(operator);
                    operator.clone()
                }),
                close: writer.token(")"),
            });
            writer.line();
            attribute
        });
        let mut function = binding(writer.name(&self.name));
        function.attributes.extend(attribute);
        function.parameters = Some(parameters(writer, &self.parameters));
        if let Some(result) = &self.result {
            writer.space();
            function.annotation = Some(result.write(writer));
        }
        function.contract = contract(writer, &self.promises, false);
        for (index, (case, promises)) in self.cases.iter().enumerate() {
            writer.space();
            if index == 0 {
                function.annotation = Some(case.write(writer));
                function.contract = contract(writer, promises, true);
                continue;
            }
            function.alternatives.push(writer.node(|writer| {
                let or_keyword = writer.token("or");
                writer.space();
                ResultAlternative {
                    or_keyword,
                    annotation: case.write(writer),
                    contract: contract(writer, promises, true),
                }
            }));
        }
        function.value = self.body.as_ref().map(|body| match body {
            Body::Value(value) => bound(writer, BindingOperator::Colon, value),
            Body::Block(statements) => BindingValue {
                operator: writer.node(|writer| {
                    writer.token(":");
                    BindingOperator::Colon
                }),
                expression: block_value(writer, statements),
            },
        });
        function
    }
}

/// What a function's `where` says of the state it leaves.
#[derive(Clone)]
pub enum Promise {
    Leaves(E, E),
    Holds(E),
}

/// `place :: value`
#[must_use]
pub fn leaves(place: impl Into<E>, value: impl Into<E>) -> Promise {
    Promise::Leaves(place.into(), value.into())
}

/// `condition`
#[must_use]
pub fn holds(condition: impl Into<E>) -> Promise {
    Promise::Holds(condition.into())
}

/// ` where ...`, in the parentheses a result's case needs
fn contract(
    writer: &mut Writer,
    promises: &[Promise],
    parenthesized: bool,
) -> Option<Spanned<Contract>> {
    if promises.is_empty() {
        return None;
    }
    writer.space();
    Some(writer.node(|writer| {
        let where_keyword = writer.token("where");
        writer.space();
        let open = parenthesized.then(|| writer.token("("));
        let mut items = Vec::with_capacity(promises.len());
        let mut joiners = Vec::with_capacity(promises.len() - 1);
        for (index, promise) in promises.iter().enumerate() {
            if index > 0 {
                joiners.push(writer.token(","));
                writer.space();
            }
            items.push(writer.node(|writer| match promise {
                Promise::Leaves(place, value) => {
                    let place = place.write(writer);
                    writer.space();
                    let operator = writer.token("::");
                    writer.space();
                    ClauseItem::Transition(Transition {
                        place,
                        operator,
                        value: value.write(writer),
                    })
                }
                Promise::Holds(condition) => {
                    ClauseItem::Claim(RefinementPredicate::Expression(condition.write(writer)))
                }
            }));
        }
        Contract {
            where_keyword,
            open,
            items,
            joiners,
            close: parenthesized.then(|| writer.token(")")),
        }
    }))
}

fn parameters(writer: &mut Writer, parameters: &[Param]) -> Spanned<Vec<Spanned<Parameter>>> {
    writer.node(|writer| {
        writer.token("(");
        let written = writer.separated(parameters, |writer, parameter| {
            writer.node(|writer| {
                let name = writer.name(&parameter.name);
                let convention = parameter.convention.map(|convention| {
                    writer.space();
                    writer.node(|writer| ParameterConvention {
                        keyword: writer.node(|writer| {
                            writer.token(match convention {
                                Convention::Ref => "ref",
                                Convention::Mut => "mut",
                                Convention::End => "end",
                            });
                            convention
                        }),
                        group: None,
                    })
                });
                let annotation = parameter.ty.as_ref().map(|ty| {
                    writer.space();
                    ty.write(writer)
                });
                Parameter {
                    name,
                    convention,
                    annotation,
                    default: None,
                }
            })
        });
        writer.token(")");
        written
    })
}

#[derive(Clone)]
enum Member {
    Field(String, Ty),
    Method(Function),
}

#[derive(Clone)]
pub struct Record {
    name: String,
    parameters: Vec<Param>,
    provisions: Vec<String>,
    members: Vec<Member>,
}

/// `name has ...`: a trait when it has only methods
#[must_use]
pub fn record(name: &str) -> Record {
    Record {
        name: name.to_owned(),
        parameters: Vec::new(),
        provisions: Vec::new(),
        members: Vec::new(),
    }
}

impl Record {
    #[must_use]
    pub fn over(mut self, parameter: &str) -> Self {
        self.parameters.push(Param::new(parameter, None, None));
        self
    }

    /// A parameter with what is written after its name.
    #[must_use]
    pub fn over_type(mut self, parameter: &str, ty: impl Into<Ty>) -> Self {
        self.parameters
            .push(Param::new(parameter, None, Some(ty.into())));
        self
    }

    #[must_use]
    pub fn field(mut self, name: &str, ty: impl Into<Ty>) -> Self {
        self.members.push(Member::Field(name.to_owned(), ty.into()));
        self
    }

    #[must_use]
    pub fn method(mut self, method: Function) -> Self {
        self.members.push(Member::Method(method));
        self
    }

    /// `name has trait`, and `and trait` for each one after the first
    #[must_use]
    pub fn provides(mut self, trait_name: &str) -> Self {
        self.provisions.push(trait_name.to_owned());
        self
    }

    #[must_use]
    pub fn unrestricted(self) -> Declaration {
        Declaration::from(self).unrestricted()
    }

    fn write(&self, writer: &mut Writer) -> TypeDeclaration {
        let name = writer.name(&self.name);
        let parameters =
            (!self.parameters.is_empty()).then(|| parameters(writer, &self.parameters));
        writer.space();
        let body = writer.node(|writer| {
            writer.token("has");
            let mut written = Vec::with_capacity(self.provisions.len() + self.members.len());
            for (index, provision) in self.provisions.iter().enumerate() {
                if index > 0 {
                    writer.space();
                    writer.token("and");
                }
                writer.space();
                written.push(writer.node(|writer| TypeMember::Provision(writer.name(provision))));
            }
            writer.indented(|writer| {
                let members = self.members.iter().map(|member| {
                    writer.line();
                    if let Member::Method(method) = member {
                        writer.documentation(&method.documentation);
                    }
                    writer.node(|writer| {
                        TypeMember::Binding(Box::new(match member {
                            Member::Field(name, ty) => {
                                let mut field = binding(writer.name(name));
                                writer.space();
                                field.annotation = Some(ty.write(writer));
                                field
                            }
                            Member::Method(method) => method.write(writer),
                        }))
                    })
                });
                written.extend(members);
            });
            TypeBody::Has(written)
        });
        TypeDeclaration {
            name,
            parameters,
            body,
        }
    }
}

#[derive(Clone)]
pub enum Declaration {
    Function(Function),
    Record(Record),
    Domain(String, Ty),
    Union(Union),
    Constant(String, E),
    Alias(String, E),
    Documented(String, Box<Declaration>),
    Marked(Marker, Box<Declaration>),
}

#[derive(Clone, Copy)]
pub enum Marker {
    Unchecked,
    Unrestricted,
    Wrap,
}

#[derive(Clone)]
pub struct Union {
    name: String,
    parameters: Vec<Param>,
    cases: Vec<UnionCase>,
}

#[derive(Clone)]
struct UnionCase {
    name: String,
    carries: Vec<Carried>,
}

/// The field's name and whether `in` follows it, then its type.
type Carried = (Option<(String, bool)>, E);

/// `name is .Case or ...`
#[must_use]
pub fn union(name: &str) -> Union {
    Union {
        name: name.to_owned(),
        parameters: Vec::new(),
        cases: Vec::new(),
    }
}

impl Union {
    #[must_use]
    pub fn over(mut self, parameter: &str) -> Self {
        self.parameters.push(Param::new(parameter, None, None));
        self
    }

    /// `.Name(type, ...)`, without the parentheses when it carries nothing
    #[must_use]
    pub fn case<const N: usize>(self, name: &str, carries: [&str; N]) -> Self {
        self.carrying(name, carries.map(|ty| (None, ty.into())).to_vec())
    }

    /// `.Name(field type, ...)`
    #[must_use]
    pub fn case_named<const N: usize>(self, name: &str, carries: [(&str, &str); N]) -> Self {
        let carries = carries.map(|(field, ty)| (Some((field.to_owned(), false)), ty.into()));
        self.carrying(name, carries.to_vec())
    }

    /// `.Name(field in lower to upper, ...)`
    #[must_use]
    pub fn case_within<const N: usize>(self, name: &str, carries: [(&str, i32, i32); N]) -> Self {
        let carries = carries.map(|(field, lower, upper)| {
            let range = E::open(move |writer| Expr::Range {
                start: Box::new(E::from(lower).write(writer)),
                to_keyword: {
                    writer.space();
                    let to = writer.token("to");
                    writer.space();
                    to
                },
                end: Box::new(E::from(upper).write(writer)),
            });
            (Some((field.to_owned(), true)), range)
        });
        self.carrying(name, carries.to_vec())
    }

    fn carrying(mut self, name: &str, carries: Vec<Carried>) -> Self {
        self.cases.push(UnionCase {
            name: name.to_owned(),
            carries,
        });
        self
    }

    #[must_use]
    pub fn unrestricted(self) -> Declaration {
        Declaration::from(self).unrestricted()
    }
}

/// The cases joined by `or`, which reads as nested to the left.
fn cases(writer: &mut Writer, written: &[UnionCase]) -> Expression {
    let (last, before) = written.split_last().expect("a union has a case");
    if before.is_empty() {
        return last.write(writer);
    }
    writer.node(|writer| {
        let left = Box::new(cases(writer, before));
        writer.space();
        let operator = writer.node(|writer| {
            writer.token("or");
            BinaryOperator::Or
        });
        writer.space();
        Expr::Binary {
            left,
            operator,
            right: Box::new(last.write(writer)),
        }
    })
}

impl UnionCase {
    fn write(&self, writer: &mut Writer) -> Expression {
        let name = case(&self.name);
        if self.carries.is_empty() {
            return name.write(writer);
        }
        writer.node(|writer| Expr::Call {
            callee: Box::new(name.write(writer)),
            arguments: writer.node(|writer| {
                writer.token("(");
                let arguments = writer.separated(&self.carries, |writer, (field, ty)| {
                    writer.node(|writer| match field {
                        None => Argument::Positional(ty.write(writer)),
                        Some((field, ranged)) => {
                            let name = writer.name(field);
                            writer.space();
                            if *ranged {
                                writer.token("in");
                                writer.space();
                            }
                            Argument::Typed {
                                name,
                                annotation: ty.write(writer),
                            }
                        }
                    })
                });
                writer.token(")");
                arguments
            }),
        })
    }
}

/// `name is in lower to upper`
#[must_use]
pub fn numbers(name: &str, lower: impl Into<E>, upper: impl Into<E>) -> Declaration {
    Declaration::Domain(name.to_owned(), crate::within(lower, upper))
}

/// `name is type`
#[must_use]
pub fn alias(name: &str, ty: impl Into<E>) -> Declaration {
    Declaration::Alias(name.to_owned(), ty.into())
}

/// `name := value`
#[must_use]
pub fn constant(name: &str, value: impl Into<E>) -> Declaration {
    Declaration::Constant(name.to_owned(), value.into())
}

impl From<Function> for Declaration {
    fn from(function: Function) -> Self {
        Self::Function(function)
    }
}

impl From<Record> for Declaration {
    fn from(record: Record) -> Self {
        Self::Record(record)
    }
}

impl From<Union> for Declaration {
    fn from(union: Union) -> Self {
        Self::Union(union)
    }
}

impl Declaration {
    /// `--- text` on the lines above
    #[must_use]
    pub fn documented(self, text: &str) -> Self {
        Self::Documented(text.to_owned(), Box::new(self))
    }

    /// `#unrestricted` on the line above
    #[must_use]
    pub fn unrestricted(self) -> Self {
        Self::Marked(Marker::Unrestricted, Box::new(self))
    }

    /// `#wrap` on the line above
    #[must_use]
    pub fn wrap(self) -> Self {
        Self::Marked(Marker::Wrap, Box::new(self))
    }

    fn items(&self, writer: &mut Writer, items: &mut Vec<Spanned<Item>>) {
        if let Self::Marked(marker, declaration) = self {
            items.push(writer.node(|writer| match marker {
                Marker::Unchecked => {
                    writer.token("#unchecked");
                    Item::Unchecked
                }
                Marker::Unrestricted => {
                    writer.token("#unrestricted");
                    Item::Unrestricted
                }
                Marker::Wrap => {
                    writer.token("#wrap");
                    Item::Wrap
                }
            }));
            writer.line();
            return declaration.items(writer, items);
        }
        if let Self::Documented(text, declaration) = self {
            writer.documentation(text);
            return declaration.items(writer, items);
        }
        if let Self::Function(function) = self {
            writer.documentation(&function.documentation);
        }
        items.push(writer.node(|writer| self.write(writer)));
    }

    fn write(&self, writer: &mut Writer) -> Item {
        match self {
            Self::Function(function) => Item::Binding(Box::new(function.write(writer))),
            Self::Record(record) => Item::Type(Box::new(record.write(writer))),
            Self::Domain(name, ty) => is(writer, name, &[], |writer| {
                TypeBody::Domain(ty.domain(writer))
            }),
            Self::Union(union) => is(writer, &union.name, &union.parameters, |writer| {
                TypeBody::Is(cases(writer, &union.cases))
            }),
            Self::Alias(name, ty) => is(writer, name, &[], |writer| TypeBody::Is(ty.write(writer))),
            Self::Marked(..) | Self::Documented(..) => unreachable!("written by `items`"),
            Self::Constant(name, value) => {
                let mut constant = binding(writer.name(name));
                writer.space();
                constant.value = Some(bound(writer, BindingOperator::ColonEquals, value));
                Item::Binding(Box::new(constant))
            }
        }
    }
}

fn is(
    writer: &mut Writer,
    name: &str,
    over: &[Param],
    body: impl FnOnce(&mut Writer) -> TypeBody,
) -> Item {
    let name = writer.name(name);
    let parameters = (!over.is_empty()).then(|| parameters(writer, over));
    writer.space();
    let body = writer.node(|writer| {
        writer.token("is");
        writer.space();
        body(writer)
    });
    Item::Type(Box::new(TypeDeclaration {
        name,
        parameters,
        body,
    }))
}

/// The declarations of one file.
#[derive(Clone, Default)]
pub struct Source(Vec<Declaration>);

#[must_use]
pub fn source() -> Source {
    Source::default()
}

impl Source {
    #[must_use]
    pub fn with(mut self, declaration: impl Into<Declaration>) -> Self {
        self.0.push(declaration.into());
        self
    }

    /// The tree beside the text it would have been parsed from.
    #[must_use]
    pub fn written(&self) -> SourceFile {
        let mut writer = Writer::default();
        let mut items = Vec::with_capacity(self.0.len());
        for declaration in &self.0 {
            if !items.is_empty() {
                writer.line();
            }
            declaration.items(&mut writer, &mut items);
        }
        writer.finish(items)
    }

    /// The tree alone, with no text behind it.
    #[must_use]
    pub fn tree(&self) -> SourceFile {
        SourceFile {
            text: "".into(),
            tokens: Vec::new(),
            symbols: ast::FileSymbols::default(),
            ..self.written()
        }
    }
}
