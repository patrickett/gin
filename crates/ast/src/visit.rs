//! The one walk over a file's syntax, for reading it and for rewriting its expressions.

use std::fmt;

use crate::{
    Annotation, Argument, ArrayExpression, ArrayLength, AssignStatement, Binding, BindingValue,
    Block, ChainArm, ChainExpression, ClauseItem, ConditionalExpression, Contract,
    DestructurePattern, DestructureStatement, DomainBase, ElseBranch, Expr, Expression,
    ExtraResult, FieldAttribute, GroupPath, Guard, IsTest, Item, LoopExpression, LoopInvariant,
    MatchArm, MatchExpression, MatchPattern, Name, NumericSelectExpression, Parameter,
    ParameterConvention, PatternFields, PrefixedType, Refinement, RefinementPredicate,
    RepeatExpression, ResultAlternative, ReturnStatement, SelectExpression, SequenceExpression,
    SourceFile, Span, SpanId, SpanTable, Spanned, Statement, TemplatePart, TemplateStatement,
    Transition, TypeBody, TypeDeclaration, TypeDomain, TypeMember, VariantPattern, WhenIsStatement,
    WhenStatement,
};

/// A borrowed syntax node and its resolved range in the file.
#[derive(Debug, Clone, Copy)]
pub struct SyntaxNode<'syntax> {
    pub kind: SyntaxNodeKind<'syntax>,
    pub span: Span,
}

/// The nodes that hold scopes and names. Everything else is reached through their fields.
#[derive(Clone, Copy)]
pub enum SyntaxNodeKind<'syntax> {
    Expression(&'syntax Expression),
    Binding(&'syntax Binding),
    TypeDeclaration(&'syntax TypeDeclaration),
    Statement(&'syntax Spanned<Statement>),
    MatchArm(&'syntax Spanned<MatchArm>),
    /// A name as written: of a declaration, binder, member, label or group.
    Name(&'syntax str),
    WhenKeyword,
    /// `#entry`, `#wrap`, `#infix(..)` and the like, by the word after the `#`.
    Marker(&'static str),
}

/// Names the kind alone: printing a node must not dump every body under it.
impl fmt::Debug for SyntaxNodeKind<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Expression(_) => "Expression",
            Self::Binding(_) => "Binding",
            Self::TypeDeclaration(_) => "TypeDeclaration",
            Self::Statement(_) => "Statement",
            Self::MatchArm(_) => "MatchArm",
            Self::Name(_) => "Name",
            Self::WhenKeyword => "WhenKeyword",
            Self::Marker(_) => "Marker",
        })
    }
}

// Every struct and struct variant is taken apart without `..`, so that a field added to the
// tree does not compile until the walk says what becomes of it.
macro_rules! walk {
    ($($m:tt)?) => {
        fn file(&mut self, items: &'a $($m)? [Spanned<Item>]) {
            for Spanned { value, span_id } in items {
                match value {
                    Item::Destructure(destructure) => self.destructure_statement(destructure),
                    Item::Binding(binding) => self.binding(binding, *span_id),
                    Item::Type(declaration) => self.type_declaration(declaration, *span_id),
                    Item::Expression(root) => self.expression(root),
                    Item::Entry => self.leaf_marker("entry", *span_id),
                    Item::Unchecked => self.leaf_marker("unchecked", *span_id),
                    Item::Wrap => self.leaf_marker("wrap", *span_id),
                    Item::Unrestricted => self.leaf_marker("unrestricted", *span_id),
                    Item::Error => {}
                }
            }
        }

        fn type_declaration(&mut self, declaration: &'a $($m)? TypeDeclaration, span: SpanId) {
            let outer = self.enter_type(declaration, span);
            let TypeDeclaration {
                name,
                parameters,
                body,
            } = declaration;
            self.leaf_name(name);
            self.parameters(parameters);
            match &$($m)? body.value {
                TypeBody::Is(root) => self.expression(root),
                TypeBody::Domain(domain) => self.domain(&$($m)? domain.value),
                TypeBody::Has(members) => {
                    for Spanned { value, span_id } in members {
                        match value {
                            TypeMember::Binding(binding) => self.binding(binding, *span_id),
                            TypeMember::ProvisionApplied(applied) => self.expression(applied),
                            TypeMember::Provision(name) => self.leaf_name(name),
                            TypeMember::Error => {}
                        }
                    }
                }
            }
            self.leave(outer);
        }

        fn binding(&mut self, binding: &'a $($m)? Binding, span: SpanId) {
            let outer = self.enter_binding(binding, span);
            let Binding {
                attributes,
                name,
                parameters,
                convention: _,
                result_binder,
                annotation,
                contract,
                alternatives,
                extra_results,
                value,
            } = binding;
            for attribute in attributes {
                let word = match attribute.value {
                    FieldAttribute::Infix {
                        hash: _,
                        keyword: _,
                        open: _,
                        operator: _,
                        close: _,
                    } => "infix",
                    FieldAttribute::Inline { hash: _, keyword: _ } => "inline",
                    FieldAttribute::Unchecked { hash: _, keyword: _ } => "unchecked",
                };
                self.leaf_marker(word, attribute.span_id);
            }
            self.leaf_name(name);
            if let Some(name) = result_binder {
                self.leaf_name(name);
            }
            self.parameters(parameters);
            if let Some(annotation) = annotation {
                self.annotation(&$($m)? annotation.value);
            }
            if let Some(contract) = contract {
                self.contract(&$($m)? contract.value);
            }
            for alternative in alternatives {
                let ResultAlternative {
                    or_keyword: _,
                    annotation,
                    contract,
                } = &$($m)? alternative.value;
                self.annotation(&$($m)? annotation.value);
                if let Some(contract) = contract {
                    self.contract(&$($m)? contract.value);
                }
            }
            for extra in extra_results {
                let ExtraResult {
                    comma: _,
                    name,
                    annotation,
                } = &$($m)? extra.value;
                self.leaf_name(name);
                self.annotation(&$($m)? annotation.value);
            }
            if let Some(BindingValue {
                operator: _,
                expression,
            }) = value
            {
                self.expression(expression);
            }
            self.leave(outer);
        }

        fn parameters(&mut self, parameters: &'a $($m)? Option<Spanned<Vec<Spanned<Parameter>>>>) {
            if let Some(parameters) = parameters {
                self.parameter_list(&$($m)? parameters.value);
            }
        }

        fn parameter_list(&mut self, parameters: &'a $($m)? [Spanned<Parameter>]) {
            for parameter in parameters {
                let Parameter {
                    name,
                    convention,
                    annotation,
                    default,
                } = &$($m)? parameter.value;
                self.leaf_name(name);
                if let Some(convention) = convention {
                    let ParameterConvention { keyword: _, group } = &$($m)? convention.value;
                    self.group(group);
                }
                if let Some(annotation) = annotation {
                    self.annotation(&$($m)? annotation.value);
                }
                if let Some(default) = default {
                    self.expression(default);
                }
            }
        }

        fn group(&mut self, group: &'a $($m)? Option<Spanned<GroupPath>>) {
            if let Some(group) = group {
                let GroupPath {
                    open: _,
                    components,
                    close: _,
                } = &$($m)? group.value;
                for component in components {
                    self.leaf_name(component);
                }
            }
        }

        fn annotation(&mut self, annotation: &'a $($m)? Annotation) {
            match annotation {
                Annotation::Expression(root) => self.expression(root),
                Annotation::Domain {
                    is_keyword: _,
                    domain,
                } => self.domain(&$($m)? domain.value),
                Annotation::Refined { base, refinements } => {
                    if let Some(base) = base {
                        self.expression(base);
                    }
                    self.refinements(refinements);
                }
                Annotation::Bound {
                    has_keyword: _,
                    bound,
                } => self.expression(bound),
                Annotation::Predicate {
                    is_keyword: _,
                    predicate,
                    refinements,
                } => {
                    self.predicate(&$($m)? predicate.value);
                    self.refinements(refinements);
                }
            }
        }

        fn domain(&mut self, domain: &'a $($m)? TypeDomain) {
            let TypeDomain {
                in_keyword: _,
                base,
                refinements,
            } = domain;
            match &$($m)? base.value {
                DomainBase::Expression(root) => self.expression(root),
                DomainBase::Range {
                    lower,
                    to_keyword: _,
                    upper,
                } => {
                    self.expression(lower);
                    self.expression(upper);
                }
            }
            self.refinements(refinements);
        }

        fn refinements(&mut self, refinements: &'a $($m)? [Spanned<Refinement>]) {
            for refinement in refinements {
                let Refinement {
                    joiner: _,
                    predicate,
                } = &$($m)? refinement.value;
                self.predicate(&$($m)? predicate.value);
            }
        }

        fn predicate(&mut self, predicate: &'a $($m)? RefinementPredicate) {
            match predicate {
                RefinementPredicate::Expression(root) => self.expression(root),
                RefinementPredicate::ImplicitComparison { operator: _, right } => {
                    self.expression(right);
                }
                RefinementPredicate::ImplicitDomain(domain) => self.domain(&$($m)? domain.value),
            }
        }

        fn contract(&mut self, contract: &'a $($m)? Contract) {
            let Contract {
                where_keyword: _,
                open: _,
                items,
                joiners: _,
                close: _,
            } = contract;
            for item in items {
                match &$($m)? item.value {
                    ClauseItem::Transition(Transition {
                        place,
                        operator: _,
                        value,
                    }) => {
                        self.expression(place);
                        self.expression(value);
                    }
                    ClauseItem::Claim(claim) => self.predicate(claim),
                }
            }
        }

        fn block(&mut self, block: &'a $($m)? Block) {
            self.enter_block(block);
            let Block { statements } = block;
            for statement in statements {
                let outer = self.enter_statement(statement);
                self.statement(statement);
                self.leave(outer);
            }
        }

        fn statement(&mut self, statement: &'a $($m)? Spanned<Statement>) {
            let Spanned { value, span_id } = statement;
            match value {
                Statement::Binding(binding) => self.binding(binding, *span_id),
                Statement::Assign(AssignStatement {
                    place,
                    compound: _,
                    operator: _,
                    value,
                }) => {
                    self.expression(place);
                    self.expression(value);
                }
                Statement::Destructure(destructure) => self.destructure_statement(destructure),
                Statement::Expression(root) => self.expression(root),
                Statement::Return(ReturnStatement { value }) => {
                    if let Some(value) = value {
                        self.expression(value);
                    }
                }
                Statement::When(when) => {
                    let WhenStatement {
                        when_keyword,
                        condition,
                        then_block,
                        else_branch,
                    } = &$($m)? **when;
                    self.leaf_when(*when_keyword);
                    self.expression(condition);
                    self.block(&$($m)? then_block.value);
                    self.else_branch(else_branch);
                }
                Statement::WhenIs(when) => {
                    let WhenIsStatement {
                        when_keyword,
                        subject,
                        is_keyword: _,
                        pattern,
                        then_block,
                        else_branch,
                    } = &$($m)? **when;
                    self.leaf_when(*when_keyword);
                    self.expression(subject);
                    self.match_pattern(&$($m)? pattern.value);
                    self.block(&$($m)? then_block.value);
                    self.else_branch(else_branch);
                }
                // The call's argument is the parts, so they are walked in its place.
                Statement::Template(template) => {
                    let TemplateStatement { call, parts } = &$($m)? **template;
                    let outer = self.enter_expression(call);
                    if let Expr::Call {
                        callee,
                        arguments: _,
                    } = &$($m)? call.value
                    {
                        self.expression(callee);
                    }
                    for part in parts {
                        let (TemplatePart::Text(value) | TemplatePart::Hole(value)) = part;
                        self.expression(value);
                    }
                    self.leave(outer);
                }
                Statement::Error => {}
            }
        }

        fn else_branch(&mut self, branch: &'a $($m)? Option<ElseBranch>) {
            if let Some(ElseBranch {
                else_keyword: _,
                block,
            }) = branch
            {
                self.block(&$($m)? block.value);
            }
        }

        fn destructure_statement(&mut self, statement: &'a $($m)? DestructureStatement) {
            let DestructureStatement {
                value,
                keyword: _,
                pattern,
            } = statement;
            match &$($m)? pattern.value {
                DestructurePattern::Case(variant) => self.variant_pattern(variant),
                DestructurePattern::Fields(fields) | DestructurePattern::Ends(fields) => {
                    self.pattern_fields(fields);
                }
            }
            self.expression(value);
        }

        fn variant_pattern(&mut self, pattern: &'a $($m)? VariantPattern) {
            let VariantPattern {
                qualifier,
                dot: _,
                constructor,
                fields,
            } = pattern;
            self.leaf_name(constructor);
            if let Some(qualifier) = qualifier {
                self.expression(qualifier);
            }
            if let Some(fields) = fields {
                self.pattern_fields(fields);
            }
        }

        fn pattern_fields(&mut self, fields: &'a $($m)? PatternFields) {
            let PatternFields {
                open: _,
                binders,
                selectors,
                nested,
                rest: _,
                close: _,
            } = fields;
            // A pattern written in place of a binder is a pattern of its own.
            for (at, binder) in (&$($m)? binders.value).into_iter().enumerate() {
                if nested.get(at).is_none_or(Option::is_none) {
                    self.leaf_name(binder);
                }
            }
            for selector in selectors.into_iter().flatten() {
                self.leaf_name(selector);
            }
            for inner in nested.into_iter().flatten() {
                self.variant_pattern(&$($m)? inner.value);
            }
        }

        fn match_pattern(&mut self, pattern: &'a $($m)? MatchPattern) {
            match pattern {
                MatchPattern::Variant(variant) => self.variant_pattern(variant),
                MatchPattern::Integer(root) | MatchPattern::Text(root) => self.expression(root),
                MatchPattern::Domain {
                    binder,
                    in_keyword: _,
                    domain,
                } => {
                    if let Some(binder) = binder {
                        self.leaf_name(binder);
                    }
                    self.expression(domain);
                }
                MatchPattern::Else { else_keyword: _ } => {}
            }
        }

        fn expression(&mut self, root: &'a $($m)? Expression) {
            let outer = self.enter_expression(root);
            let Spanned { value, span_id } = root;
            match value {
                Expr::Name(name) => self.leaf_text(name, *span_id),
                Expr::Literal(_, _) | Expr::Missing => {}
                Expr::Query { hash: _, name } => self.leaf_name(name),
                Expr::PrefixedType(PrefixedType {
                    keyword: _,
                    group,
                    target,
                }) => {
                    self.group(group);
                    self.expression(target);
                }
                Expr::Member { base, name } => {
                    self.expression(base);
                    self.leaf_name(name);
                }
                Expr::IncompleteMember { base } => self.expression(base),
                Expr::Call { callee, arguments } => {
                    self.expression(callee);
                    for argument in &$($m)? arguments.value {
                        match &$($m)? argument.value {
                            Argument::Positional(value) => self.expression(value),
                            Argument::Named { name, value } => {
                                self.leaf_name(name);
                                self.expression(value);
                            }
                            Argument::Typed { name, annotation } => {
                                self.leaf_name(name);
                                self.expression(annotation);
                            }
                        }
                    }
                }
                Expr::Unary {
                    operator: _,
                    operand,
                } => self.expression(operand),
                Expr::Binary {
                    left,
                    operator: _,
                    right,
                } => {
                    self.expression(left);
                    self.expression(right);
                }
                Expr::Case { dot: _, name } => self.expression(name),
                Expr::Within {
                    in_keyword: _,
                    range,
                } => self.expression(range),
                Expr::IsTest(test) => {
                    let IsTest {
                        subject,
                        is_keyword: _,
                        pattern,
                    } = &$($m)? **test;
                    self.expression(subject);
                    self.match_pattern(&$($m)? pattern.value);
                }
                Expr::Bind(binding) => self.binding(binding, *span_id),
                Expr::Cast {
                    value,
                    as_keyword: _,
                    target,
                } => {
                    self.expression(value);
                    self.expression(target);
                }
                Expr::FunctionType { parameters, result } => {
                    self.parameter_list(&$($m)? parameters.value);
                    if let Some(result) = result {
                        self.annotation(&$($m)? result.value);
                    }
                }
                Expr::Group(inner) => self.expression(inner),
                Expr::Block(inner) => self.block(inner),
                Expr::Array(array) => {
                    let ArrayExpression {
                        open: _,
                        elements,
                        labels,
                        separators: _,
                        length,
                        close: _,
                    } = &$($m)? **array;
                    for label in labels.into_iter().flatten() {
                        self.leaf_name(label);
                    }
                    for element in elements {
                        self.expression(element);
                    }
                    self.array_length(length);
                }
                Expr::Sequence(sequence) => {
                    let SequenceExpression {
                        delimiters: _,
                        elements,
                        separators: _,
                    } = &$($m)? **sequence;
                    for element in elements {
                        self.expression(element);
                    }
                }
                Expr::Repeat(repeat) => {
                    let RepeatExpression {
                        open: _,
                        value,
                        separator: _,
                        length,
                        close: _,
                    } = &$($m)? **repeat;
                    self.expression(value);
                    self.expression(length);
                }
                Expr::Select(select) => {
                    let SelectExpression {
                        base,
                        dot: _,
                        open: _,
                        index,
                        length,
                        close: _,
                    } = &$($m)? **select;
                    self.expression(base);
                    self.expression(index);
                    self.array_length(length);
                }
                Expr::NumericSelect(select) => {
                    let NumericSelectExpression {
                        base,
                        dot: _,
                        index,
                    } = &$($m)? **select;
                    self.expression(base);
                    self.expression(index);
                }
                Expr::Range {
                    start,
                    to_keyword: _,
                    end,
                } => {
                    self.expression(start);
                    self.expression(end);
                }
                Expr::Loop(looped) => match &$($m)? **looped {
                    LoopExpression::For {
                        for_keyword: _,
                        binder,
                        in_keyword: _,
                        iterable,
                        invariant,
                        do_keyword: _,
                        body,
                    } => {
                        self.leaf_name(binder);
                        self.expression(iterable);
                        self.invariant(invariant);
                        self.expression(body);
                    }
                    LoopExpression::While {
                        while_keyword: _,
                        condition,
                        invariant,
                        do_keyword: _,
                        body,
                    } => {
                        self.expression(condition);
                        self.invariant(invariant);
                        self.expression(body);
                    }
                },
                Expr::Match(case) => {
                    let MatchExpression {
                        when_keyword,
                        subject,
                        is_keyword: _,
                        arms,
                    } = &$($m)? **case;
                    self.leaf_when(*when_keyword);
                    self.expression(subject);
                    for arm in &$($m)? arms.value {
                        self.match_arm(arm);
                    }
                }
                Expr::Conditional(case) => {
                    let ConditionalExpression {
                        when_keyword,
                        condition,
                        then_keyword: _,
                        then_branch,
                        else_keyword: _,
                        else_branch,
                    } = &$($m)? **case;
                    self.leaf_when(*when_keyword);
                    self.expression(condition);
                    self.expression(then_branch);
                    self.expression(else_branch);
                }
                Expr::Chain(chain) => {
                    let ChainExpression {
                        when_keyword,
                        arms,
                        else_keyword: _,
                        otherwise,
                    } = &$($m)? **chain;
                    self.leaf_when(*when_keyword);
                    for arm in arms {
                        let ChainArm {
                            condition,
                            then_keyword: _,
                            value,
                        } = &$($m)? arm.value;
                        self.expression(condition);
                        self.expression(value);
                    }
                    self.expression(otherwise);
                }
            }
            self.leave(outer);
        }

        fn match_arm(&mut self, arm: &'a $($m)? Spanned<MatchArm>) {
            let outer = self.enter_arm(arm);
            let MatchArm {
                pattern,
                guard,
                then_keyword: _,
                body,
            } = &$($m)? arm.value;
            self.match_pattern(&$($m)? pattern.value);
            if let Some(Guard {
                and_keyword: _,
                condition,
            }) = guard
            {
                self.expression(condition);
            }
            self.expression(body);
            self.leave(outer);
        }

        fn array_length(&mut self, length: &'a $($m)? Option<ArrayLength>) {
            if let Some(ArrayLength {
                separator: _,
                value,
            }) = length
            {
                self.expression(value);
            }
        }

        fn invariant(&mut self, invariant: &'a $($m)? Option<LoopInvariant>) {
            if let Some(LoopInvariant {
                where_keyword: _,
                condition,
            }) = invariant
            {
                self.expression(condition);
            }
        }
    };
}

struct Read<'a> {
    spans: &'a SpanTable,
    nodes: Vec<(SyntaxNode<'a>, Option<usize>)>,
    parent: Option<usize>,
}

impl<'a> Read<'a> {
    fn enter(&mut self, kind: SyntaxNodeKind<'a>, span: SpanId) -> Option<usize> {
        let span = self.spans.get(span);
        self.nodes.push((SyntaxNode { kind, span }, self.parent));
        self.parent.replace(self.nodes.len() - 1)
    }

    fn enter_block(&mut self, _: &'a Block) {}

    fn leave(&mut self, outer: Option<usize>) {
        self.parent = outer;
    }

    fn enter_expression(&mut self, node: &'a Expression) -> Option<usize> {
        self.enter(SyntaxNodeKind::Expression(node), node.span_id)
    }

    fn enter_binding(&mut self, node: &'a Binding, span: SpanId) -> Option<usize> {
        self.enter(SyntaxNodeKind::Binding(node), span)
    }

    fn enter_type(&mut self, node: &'a TypeDeclaration, span: SpanId) -> Option<usize> {
        self.enter(SyntaxNodeKind::TypeDeclaration(node), span)
    }

    fn enter_statement(&mut self, node: &'a Spanned<Statement>) -> Option<usize> {
        self.enter(SyntaxNodeKind::Statement(node), node.span_id)
    }

    fn enter_arm(&mut self, node: &'a Spanned<MatchArm>) -> Option<usize> {
        self.enter(SyntaxNodeKind::MatchArm(node), node.span_id)
    }

    fn leaf(&mut self, kind: SyntaxNodeKind<'a>, span: SpanId) {
        let outer = self.enter(kind, span);
        self.leave(outer);
    }

    fn leaf_name(&mut self, name: &'a Name) {
        self.leaf(SyntaxNodeKind::Name(&name.value), name.span_id);
    }

    /// The name an expression is, a node of its own inside it.
    fn leaf_text(&mut self, name: &'a str, span: SpanId) {
        self.leaf(SyntaxNodeKind::Name(name), span);
    }

    fn leaf_when(&mut self, span: SpanId) {
        self.leaf(SyntaxNodeKind::WhenKeyword, span);
    }

    fn leaf_marker(&mut self, word: &'static str, span: SpanId) {
        self.leaf(SyntaxNodeKind::Marker(word), span);
    }

    walk!();
}

/// What a rewrite does at each expression, and at each block before its statements.
pub(crate) trait Walk {
    fn expression(&mut self, _expression: &mut Expression) {}
    fn block(&mut self, _block: &mut Block) {}
}

struct Expressions<'f, F>(&'f mut F);

impl<F: FnMut(&mut Expression)> Walk for Expressions<'_, F> {
    fn expression(&mut self, expression: &mut Expression) {
        (self.0)(expression);
    }
}

struct Rewrite<'v, W>(&'v mut W);

impl<'a, W: Walk> Rewrite<'_, W> {
    fn enter_expression(&mut self, node: &mut Expression) {
        self.0.expression(node);
    }

    fn enter_block(&mut self, block: &mut Block) {
        self.0.block(block);
    }

    fn enter_binding(&mut self, _: &mut Binding, _: SpanId) {}
    fn enter_type(&mut self, _: &mut TypeDeclaration, _: SpanId) {}
    fn enter_statement(&mut self, _: &mut Spanned<Statement>) {}
    fn enter_arm(&mut self, _: &mut Spanned<MatchArm>) {}
    fn leave(&mut self, _: ()) {}
    fn leaf_name(&mut self, _: &mut Name) {}
    fn leaf_text(&mut self, _: &mut str, _: SpanId) {}
    fn leaf_when(&mut self, _: SpanId) {}
    fn leaf_marker(&mut self, _: &'static str, _: SpanId) {}

    walk!(mut);
}

impl SourceFile {
    /// Every [`SyntaxNode`] of the file in source order, each paired with the index of the
    /// nearest one holding it.
    pub fn syntax_nodes(&self) -> Vec<(SyntaxNode<'_>, Option<usize>)> {
        let mut read = Read {
            spans: &self.span_table,
            nodes: Vec::new(),
            parent: None,
        };
        read.file(&self.items);
        read.nodes
    }

    /// The deepest node touching the byte `offset`, last, after the nodes that hold it. Syntax
    /// ending at `offset` counts before whitespace and at the end of the file, and an empty
    /// recovery node wins at its own position.
    pub fn nodes_at(&self, offset: usize) -> Vec<SyntaxNode<'_>> {
        let nodes = self.syntax_nodes();
        let end_touch = self
            .text
            .as_bytes()
            .get(offset)
            .is_none_or(u8::is_ascii_whitespace);
        let mut depths: Vec<usize> = Vec::with_capacity(nodes.len());
        let mut best: Option<(bool, usize, usize)> = None;
        for (index, (node, parent)) in nodes.iter().enumerate() {
            let depth = parent.map_or(0, |parent| depths[parent] + 1);
            depths.push(depth);
            let span = node.span;
            let touches = span.contains(offset) || span.end() == offset;
            let eligible = span.is_empty() || span.contains(offset) || end_touch;
            let rank = (span.is_empty(), depth);
            if touches && eligible && best.is_none_or(|(e, d, _)| rank > (e, d)) {
                best = Some((span.is_empty(), depth, index));
            }
        }
        let mut path = Vec::new();
        let mut next = best.map(|(_, _, index)| index);
        while let Some(index) = next {
            path.push(nodes[index].0);
            next = nodes[index].1;
        }
        path.reverse();
        path
    }

    /// Calls `visit` on each expression, then walks into what the expression holds afterwards:
    /// an expression `visit` replaces is walked as it now is.
    pub fn visit_expressions_mut(&mut self, visit: &mut impl FnMut(&mut Expression)) {
        self.walk(&mut Expressions(visit));
    }

    pub(crate) fn walk(&mut self, visit: &mut impl Walk) {
        Rewrite(visit).file(&mut self.items);
    }
}
