//! A declaration's tree as interface nodes, and back. Places are not kept: a tree read back is
//! put in the reader's own file, its nodes nested and ordered as they were written.
//!
//! The nodes are one flat run in reading order: an enum gives its case's number and then its
//! fields, a list its length and then its elements, an option whether it is there. The numbers
//! are stable: never reuse or renumber one.
use ast::*;
use interface_codec::Node;
use std::sync::Arc;

/// The deepest syntax a reader follows; a parsed tree is far shallower.
const DEPTH_MAX: u32 = 1024;
/// The most places one tree may have, well inside what a file's table holds.
const PLACES_MAX: usize = SpanId::SPANS_PER_FILE as usize / 2;

/// The nodes of `declaration`. `resolve` respells a name that stands on its own, not after a dot.
pub(super) fn write(
    declaration: &TypeDeclaration,
    resolve: &mut dyn FnMut(&str) -> Option<String>,
) -> Vec<Node> {
    let mut writer = Writer {
        nodes: Vec::new(),
        resolve,
        after_dot: false,
    };
    declaration.write(&mut writer);
    writer.nodes
}

/// A file holding only the declaration `nodes` say, as file `slot`; `None` when they say none.
pub(super) fn read(nodes: &[Node], slot: u32) -> Option<SourceFile> {
    let mut reader = Reader {
        nodes: nodes.iter(),
        places: SpanTable::for_file(slot),
        count: 0,
        offset: 0,
        depth: 0,
    };
    let declaration = Spanned::<TypeDeclaration>::read(&mut reader)?;
    if reader.nodes.next().is_some() {
        return None;
    }
    Some(SourceFile {
        text: Arc::from(""),
        tokens: Vec::new(),
        span_table: reader.places,
        items: vec![declaration.map(|declaration| Item::Type(Box::new(declaration)))],
        comments: Vec::new(),
        symbols: FileSymbols::default(),
        name: None,
    })
}

struct Writer<'r> {
    nodes: Vec<Node>,
    resolve: &'r mut dyn FnMut(&str) -> Option<String>,
    /// The next expression is the name after the dot of `.Name`.
    after_dot: bool,
}

struct Reader<'n> {
    nodes: std::slice::Iter<'n, Node>,
    places: SpanTable,
    count: usize,
    offset: usize,
    depth: u32,
}

impl Reader<'_> {
    fn number(&mut self) -> Option<u64> {
        match self.nodes.next()? {
            Node::Uint(number) => Some(*number),
            _ => None,
        }
    }

    fn step(&mut self) -> usize {
        self.offset += 1;
        self.offset
    }

    fn place(&mut self, start: usize) -> Option<SpanId> {
        self.count += 1;
        let end = self.step();
        (self.count <= PLACES_MAX).then(|| self.places.insert_range(start..end))
    }
}

trait Tree: Sized {
    fn write(&self, out: &mut Writer<'_>);
    fn read(from: &mut Reader<'_>) -> Option<Self>;
}

/// The parts of a node, each written after the other.
trait Parts: Sized {
    fn write_parts(&self, out: &mut Writer<'_>);
    fn read_parts(from: &mut Reader<'_>) -> Option<Self>;
}

impl Tree for SpanId {
    fn write(&self, _: &mut Writer<'_>) {}
    fn read(from: &mut Reader<'_>) -> Option<Self> {
        let start = from.step();
        from.place(start)
    }
}

impl<T: Tree> Tree for Spanned<T> {
    fn write(&self, out: &mut Writer<'_>) {
        self.value.write(out);
    }
    fn read(from: &mut Reader<'_>) -> Option<Self> {
        if from.depth >= DEPTH_MAX {
            return None;
        }
        from.depth += 1;
        let start = from.step();
        let value = T::read(from)?;
        from.depth -= 1;
        Some(Self::new(value, from.place(start)?))
    }
}

impl Tree for String {
    fn write(&self, out: &mut Writer<'_>) {
        out.nodes.push(Node::text(self));
    }
    fn read(from: &mut Reader<'_>) -> Option<Self> {
        match from.nodes.next()? {
            Node::Text(text) => Some(text.clone()),
            _ => None,
        }
    }
}

impl<T: Tree> Tree for Box<T> {
    fn write(&self, out: &mut Writer<'_>) {
        (**self).write(out);
    }
    fn read(from: &mut Reader<'_>) -> Option<Self> {
        T::read(from).map(Self::new)
    }
}

impl<T: Tree> Tree for Option<T> {
    fn write(&self, out: &mut Writer<'_>) {
        out.nodes.push(Node::Bool(self.is_some()));
        if let Some(value) = self {
            value.write(out);
        }
    }
    fn read(from: &mut Reader<'_>) -> Option<Self> {
        match from.nodes.next()? {
            Node::Bool(true) => T::read(from).map(Some),
            Node::Bool(false) => Some(None),
            _ => None,
        }
    }
}

impl<T: Tree> Tree for Vec<T> {
    fn write(&self, out: &mut Writer<'_>) {
        out.nodes.push(Node::Uint(self.len() as u64));
        for value in self {
            value.write(out);
        }
    }
    fn read(from: &mut Reader<'_>) -> Option<Self> {
        let count = from.number()?;
        let mut values = Vec::new();
        for _ in 0..count {
            values.push(T::read(from)?);
        }
        Some(values)
    }
}

impl Tree for Expr {
    fn write(&self, out: &mut Writer<'_>) {
        let after_dot = std::mem::replace(&mut out.after_dot, matches!(self, Self::Case { .. }));
        if let Self::Name(name) = self
            && !after_dot
            && let Some(name) = (out.resolve)(name)
        {
            return Self::Name(name).write_parts(out);
        }
        self.write_parts(out);
    }
    fn read(from: &mut Reader<'_>) -> Option<Self> {
        Self::read_parts(from)
    }
}

impl Tree for VariantPattern {
    fn write(&self, out: &mut Writer<'_>) {
        let mut pattern = self.clone();
        let mut resolve = |pattern: &VariantPattern, name: &mut Name| {
            if pattern.dot.is_none()
                && let Some(resolved) = (out.resolve)(&name.value)
            {
                name.value = resolved;
            }
        };
        resolve(self, &mut pattern.constructor);
        // The binder of a pattern written in its place has that pattern's name.
        if let Some(fields) = &mut pattern.fields {
            for (binder, inner) in fields.binders.value.iter_mut().zip(&fields.nested) {
                if let Some(inner) = inner {
                    resolve(&inner.value, binder);
                }
            }
        }
        pattern.write_parts(out);
    }
    fn read(from: &mut Reader<'_>) -> Option<Self> {
        Self::read_parts(from)
    }
}

impl Tree for PatternFields {
    fn write(&self, out: &mut Writer<'_>) {
        self.write_parts(out);
    }
    /// The binders' place is the whole list's, from its opening parenthesis to its closing one.
    fn read(from: &mut Reader<'_>) -> Option<Self> {
        let start = from.step();
        let mut fields = Self::read_parts(from)?;
        fields.binders.span_id = from.place(start)?;
        Some(fields)
    }
}

macro_rules! structs {
    ($($name:ident { $($field:ident),+ $(,)? })+) => {$(
        impl Parts for $name {
            fn write_parts(&self, out: &mut Writer<'_>) {
                let Self { $($field),+ } = self;
                $($field.write(out);)+
            }
            fn read_parts(from: &mut Reader<'_>) -> Option<Self> {
                $(let $field = Tree::read(from)?;)+
                Some(Self { $($field),+ })
            }
        }
    )+};
}

macro_rules! enums {
    ($($name:ident { $(
        $number:literal $case:ident $(($($item:ident),+))? $({ $($field:ident),+ })?
    ),+ $(,)? })+) => {$(
        impl Parts for $name {
            fn write_parts(&self, out: &mut Writer<'_>) {
                match self {$(
                    Self::$case $(($($item),+))? $({ $($field),+ })? => {
                        out.nodes.push(Node::Uint($number));
                        $($($item.write(out);)+)?
                        $($($field.write(out);)+)?
                    }
                )+}
            }
            #[deny(unreachable_patterns)]
            fn read_parts(from: &mut Reader<'_>) -> Option<Self> {
                Some(match from.number()? {
                    $($number => {
                        $($(let $item = Tree::read(from)?;)+)?
                        $($(let $field = Tree::read(from)?;)+)?
                        Self::$case $(($($item),+))? $({ $($field),+ })?
                    })+
                    _ => return None,
                })
            }
        }
    )+};
}

macro_rules! trees {
    ($($name:ident)+) => {$(
        impl Tree for $name {
            fn write(&self, out: &mut Writer<'_>) {
                self.write_parts(out);
            }
            fn read(from: &mut Reader<'_>) -> Option<Self> {
                Self::read_parts(from)
            }
        }
    )+};
}

structs! {
    TypeDeclaration { name, parameters, body }
    Parameter { name, convention, annotation, default }
    ParameterConvention { keyword, group }
    GroupPath { open, components, close }
    PrefixedType { keyword, group, target }
    Binding {
        attributes, name, parameters, convention, result_binder, annotation, contract,
        alternatives, extra_results, value,
    }
    BindingValue { operator, expression }
    ExtraResult { comma, name, annotation }
    ResultAlternative { or_keyword, annotation, contract }
    TypeDomain { in_keyword, base, refinements }
    Refinement { joiner, predicate }
    Contract { where_keyword, open, items, joiners, close }
    Transition { place, operator, value }
    Block { statements }
    ReturnStatement { value }
    TemplateStatement { call, parts }
    AssignStatement { place, compound, operator, value }
    DestructureStatement { value, keyword, pattern }
    WhenStatement { when_keyword, condition, then_block, else_branch }
    WhenIsStatement { when_keyword, subject, is_keyword, pattern, then_block, else_branch }
    ElseBranch { else_keyword, block }
    IsTest { subject, is_keyword, pattern }
    ConditionalExpression {
        when_keyword, condition, then_keyword, then_branch, else_keyword, else_branch,
    }
    ChainExpression { when_keyword, arms, else_keyword, otherwise }
    ChainArm { condition, then_keyword, value }
    MatchExpression { when_keyword, subject, is_keyword, arms }
    MatchArm { pattern, guard, then_keyword, body }
    Guard { and_keyword, condition }
    VariantPattern { qualifier, dot, constructor, fields }
    PatternFields { open, binders, selectors, nested, rest, close }
    ArrayExpression { open, elements, labels, separators, length, close }
    ArrayLength { separator, value }
    SequenceExpression { delimiters, elements, separators }
    RepeatExpression { open, value, separator, length, close }
    SelectExpression { base, dot, open, index, length, close }
    NumericSelectExpression { base, dot, index }
    LoopInvariant { where_keyword, condition }
}

enums! {
    TypeBody { 1 Is(root), 2 Domain(domain), 3 Has(members) }
    TemplatePart { 1 Text(value), 2 Hole(value) }
    TypeMember { 1 Binding(binding), 2 Provision(name), 3 ProvisionApplied(applied), 4 Error }
    FieldAttribute {
        1 Infix { hash, keyword, open, operator, close },
        2 Inline { hash, keyword },
        3 Unchecked { hash, keyword },
    }
    BindingConvention { 1 End }
    Convention { 1 Ref, 2 Mut, 3 End }
    TypePrefixKind { 1 Ref, 2 Mut }
    BindingOperator { 1 Colon, 2 ColonEquals }
    Annotation {
        1 Expression(root),
        2 Domain { is_keyword, domain },
        3 Refined { base, refinements },
        4 Bound { has_keyword, bound },
        5 Predicate { is_keyword, predicate, refinements },
    }
    DomainBase { 1 Expression(root), 2 Range { lower, to_keyword, upper } }
    RefinementPredicate {
        1 Expression(root), 2 ImplicitComparison { operator, right }, 3 ImplicitDomain(domain),
    }
    ClauseItem { 1 Transition(transition), 2 Claim(claim) }
    Argument { 1 Positional(value), 2 Named { name, value }, 3 Typed { name, annotation } }
    LiteralKind { 1 Integer, 2 Float, 3 String }
    UnaryOperator { 1 Negate, 2 Not, 3 Deref, 4 DomainOf }
    BinaryOperator {
        1 Add, 2 Subtract, 3 Multiply, 4 Divide, 5 Remainder, 6 Equal, 7 Less, 8 LessOrEqual,
        9 Greater, 10 GreaterOrEqual, 11 BitAnd, 12 BitOr, 13 BitXor, 14 ShiftLeft,
        15 ShiftRight, 16 And, 17 Or,
    }
    SequenceDelimiters { 1 Parenthesized { open, close }, 2 Bare }
    LoopExpression {
        1 For { for_keyword, binder, in_keyword, iterable, invariant, do_keyword, body },
        2 While { while_keyword, condition, invariant, do_keyword, body },
    }
    MatchPattern {
        1 Variant(pattern), 2 Integer(value), 3 Text(value), 4 Else { else_keyword },
        5 Domain { binder, in_keyword, domain },
    }
    DestructurePattern { 1 Case(pattern), 2 Fields(fields), 3 Ends(fields) }
    Statement {
        1 Binding(binding), 2 Assign(assign), 3 Destructure(destructure), 4 Expression(value),
        5 Return(returned), 6 When(when), 7 WhenIs(when), 8 Error, 9 Template(template),
    }
    Expr {
        1 Name(name), 2 PrefixedType(prefixed), 3 Literal(kind, spelling), 4 Member { base, name },
        5 Call { callee, arguments }, 6 Unary { operator, operand },
        7 Binary { left, operator, right }, 8 Query { hash, name }, 9 Case { dot, name },
        10 Within { in_keyword, range }, 11 IsTest(test), 12 Bind(binding),
        13 Cast { value, as_keyword, target }, 14 FunctionType { parameters, result },
        15 Group(inner), 16 Block(block), 17 Array(array), 18 Sequence(sequence),
        19 Repeat(repeat), 20 Select(select), 21 NumericSelect(select),
        22 Range { start, to_keyword, end }, 23 Loop(repeated), 24 Match(case),
        25 Conditional(case), 26 Chain(chain), 27 Hole, 28 Missing, 29 IncompleteMember { base },
    }
}

trees! {
    TypeDeclaration Parameter ParameterConvention GroupPath PrefixedType Binding BindingValue
    ExtraResult ResultAlternative TypeDomain Refinement Contract Transition Block ReturnStatement
    AssignStatement DestructureStatement WhenStatement WhenIsStatement ElseBranch IsTest
    ConditionalExpression ChainExpression ChainArm MatchExpression MatchArm Guard
    ArrayExpression ArrayLength SequenceExpression RepeatExpression SelectExpression
    NumericSelectExpression LoopInvariant TypeBody TypeMember FieldAttribute BindingConvention
    Convention TypePrefixKind BindingOperator Annotation DomainBase RefinementPredicate ClauseItem
    Argument LiteralKind UnaryOperator BinaryOperator SequenceDelimiters LoopExpression
    MatchPattern DestructurePattern Statement TemplateStatement TemplatePart
}

/// What `method` promises, apart from a body it gives by default.
pub(super) fn write_header(method: &Binding) -> Vec<Node> {
    let header = Binding {
        value: None,
        ..method.clone()
    };
    let mut writer = Writer {
        nodes: Vec::new(),
        resolve: &mut |_| None,
        after_dot: false,
    };
    header.write(&mut writer);
    writer.nodes
}

#[cfg(test)]
mod tests;
