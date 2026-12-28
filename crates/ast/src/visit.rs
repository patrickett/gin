//! The one walk over a file's syntax, for reading it and for rewriting its expressions.

use std::fmt;

use crate::{
    Annotation, Argument, Binding, Block, ClauseItem, Contract, DestructurePattern, DomainBase,
    Expr, Expression, FieldAttribute, Item, LoopExpression, MatchArm, MatchPattern, Name,
    Parameter, PatternFields, Refinement, RefinementPredicate, SourceFile, Span, SpanId, SpanTable,
    Spanned, Statement, TemplatePart, TypeBody, TypeDeclaration, TypeDomain, TypeMember,
    VariantPattern,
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

macro_rules! walk {
    ($($m:tt)?) => {
        fn file(&mut self, items: &'a $($m)? [Spanned<Item>]) {
            for item in items {
                match &$($m)? item.value {
                    Item::Destructure(destructure) => {
                        self.destructure(&$($m)? destructure.pattern.value);
                        self.expression(&$($m)? destructure.value);
                    }
                    Item::Binding(binding) => self.binding(binding, item.span_id),
                    Item::Type(declaration) => {
                        let outer = self.enter_type(declaration, item.span_id);
                        self.leaf_name(&$($m)? declaration.name);
                        self.parameters(&$($m)? declaration.parameters);
                        match &$($m)? declaration.body.value {
                            TypeBody::Is(root) => self.expression(root),
                            TypeBody::Domain(domain) => self.domain(&$($m)? domain.value),
                            TypeBody::Has(members) => {
                                for member in members {
                                    match &$($m)? member.value {
                                        TypeMember::Binding(binding) => {
                                            self.binding(binding, member.span_id);
                                        }
                                        TypeMember::ProvisionApplied(applied) => {
                                            self.expression(applied);
                                        }
                                        TypeMember::Provision(name) => self.leaf_name(name),
                                        TypeMember::Error => {}
                                    }
                                }
                            }
                        }
                        self.leave(outer);
                    }
                    Item::Expression(root) => self.expression(root),
                    Item::Entry => self.leaf_marker("entry", item.span_id),
                    Item::Unchecked => self.leaf_marker("unchecked", item.span_id),
                    Item::Wrap => self.leaf_marker("wrap", item.span_id),
                    Item::Unrestricted => self.leaf_marker("unrestricted", item.span_id),
                    Item::Error => {}
                }
            }
        }

        fn binding(&mut self, binding: &'a $($m)? Binding, span: SpanId) {
            let outer = self.enter_binding(binding, span);
            for attribute in &$($m)? binding.attributes {
                let word = match attribute.value {
                    FieldAttribute::Infix { .. } => "infix",
                    FieldAttribute::Inline { .. } => "inline",
                    FieldAttribute::Unchecked { .. } => "unchecked",
                };
                self.leaf_marker(word, attribute.span_id);
            }
            self.leaf_name(&$($m)? binding.name);
            if let Some(name) = &$($m)? binding.result_binder {
                self.leaf_name(name);
            }
            self.parameters(&$($m)? binding.parameters);
            if let Some(annotation) = &$($m)? binding.annotation {
                self.annotation(&$($m)? annotation.value);
            }
            if let Some(contract) = &$($m)? binding.contract {
                self.contract(&$($m)? contract.value);
            }
            for alternative in &$($m)? binding.alternatives {
                self.annotation(&$($m)? alternative.value.annotation.value);
                if let Some(contract) = &$($m)? alternative.value.contract {
                    self.contract(&$($m)? contract.value);
                }
            }
            for extra in &$($m)? binding.extra_results {
                self.leaf_name(&$($m)? extra.value.name);
                self.annotation(&$($m)? extra.value.annotation.value);
            }
            if let Some(value) = &$($m)? binding.value {
                self.expression(&$($m)? value.expression);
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
                self.leaf_name(&$($m)? parameter.value.name);
                if let Some(convention) = &$($m)? parameter.value.convention {
                    if let Some(group) = &$($m)? convention.value.group {
                        for component in &$($m)? group.value.components {
                            self.leaf_name(component);
                        }
                    }
                }
                if let Some(annotation) = &$($m)? parameter.value.annotation {
                    self.annotation(&$($m)? annotation.value);
                }
                if let Some(default) = &$($m)? parameter.value.default {
                    self.expression(default);
                }
            }
        }

        fn annotation(&mut self, annotation: &'a $($m)? Annotation) {
            match annotation {
                Annotation::Expression(root) => self.expression(root),
                Annotation::Domain { domain, .. } => self.domain(&$($m)? domain.value),
                Annotation::Refined { base, refinements } => {
                    if let Some(base) = base {
                        self.expression(base);
                    }
                    self.refinements(refinements);
                }
                Annotation::Bound { bound, .. } => self.expression(bound),
                Annotation::Predicate {
                    predicate,
                    refinements,
                    ..
                } => {
                    self.predicate(&$($m)? predicate.value);
                    self.refinements(refinements);
                }
            }
        }

        fn domain(&mut self, domain: &'a $($m)? TypeDomain) {
            match &$($m)? domain.base.value {
                DomainBase::Expression(root) => self.expression(root),
                DomainBase::Range { lower, upper, .. } => {
                    self.expression(lower);
                    self.expression(upper);
                }
            }
            self.refinements(&$($m)? domain.refinements);
        }

        fn refinements(&mut self, refinements: &'a $($m)? [Spanned<Refinement>]) {
            for refinement in refinements {
                self.predicate(&$($m)? refinement.value.predicate.value);
            }
        }

        fn predicate(&mut self, predicate: &'a $($m)? RefinementPredicate) {
            match predicate {
                RefinementPredicate::Expression(root) => self.expression(root),
                RefinementPredicate::ImplicitComparison { right, .. } => self.expression(right),
                RefinementPredicate::ImplicitDomain(domain) => self.domain(&$($m)? domain.value),
            }
        }

        fn contract(&mut self, contract: &'a $($m)? Contract) {
            for item in &$($m)? contract.items {
                match &$($m)? item.value {
                    ClauseItem::Transition(transition) => {
                        self.expression(&$($m)? transition.place);
                        self.expression(&$($m)? transition.value);
                    }
                    ClauseItem::Claim(claim) => self.predicate(claim),
                }
            }
        }

        fn block(&mut self, block: &'a $($m)? Block) {
            self.enter_block(block);
            for statement in &$($m)? block.statements {
                let outer = self.enter_statement(statement);
                let span = statement.span_id;
                match &$($m)? statement.value {
                    Statement::Binding(binding) => self.binding(binding, span),
                    Statement::Assign(assign) => {
                        self.expression(&$($m)? assign.place);
                        self.expression(&$($m)? assign.value);
                    }
                    Statement::Destructure(destructure) => {
                        self.destructure(&$($m)? destructure.pattern.value);
                        self.expression(&$($m)? destructure.value);
                    }
                    Statement::Expression(root) => self.expression(root),
                    Statement::Return(statement) => {
                        if let Some(value) = &$($m)? statement.value {
                            self.expression(value);
                        }
                    }
                    Statement::When(when) => {
                        self.leaf_when(when.when_keyword);
                        self.expression(&$($m)? when.condition);
                        self.block(&$($m)? when.then_block.value);
                        if let Some(branch) = &$($m)? when.else_branch {
                            self.block(&$($m)? branch.block.value);
                        }
                    }
                    Statement::WhenIs(when) => {
                        self.leaf_when(when.when_keyword);
                        self.expression(&$($m)? when.subject);
                        self.match_pattern(&$($m)? when.pattern.value);
                        self.block(&$($m)? when.then_block.value);
                        if let Some(branch) = &$($m)? when.else_branch {
                            self.block(&$($m)? branch.block.value);
                        }
                    }
                    // The call's argument is the parts, so they are walked in its place.
                    Statement::Template(template) => {
                        let call = self.enter_expression(&$($m)? template.call);
                        if let Expr::Call { callee, .. } = &$($m)? template.call.value {
                            self.expression(callee);
                        }
                        for part in &$($m)? template.parts {
                            let (TemplatePart::Text(value) | TemplatePart::Hole(value)) = part;
                            self.expression(value);
                        }
                        self.leave(call);
                    }
                    Statement::Error => {}
                }
                self.leave(outer);
            }
        }

        fn destructure(&mut self, pattern: &'a $($m)? DestructurePattern) {
            match pattern {
                DestructurePattern::Case(variant) => self.variant_pattern(variant),
                DestructurePattern::Fields(fields) | DestructurePattern::Ends(fields) => {
                    self.pattern_fields(fields);
                }
            }
        }

        fn variant_pattern(&mut self, pattern: &'a $($m)? VariantPattern) {
            self.leaf_name(&$($m)? pattern.constructor);
            if let Some(qualifier) = &$($m)? pattern.qualifier {
                self.expression(qualifier);
            }
            if let Some(fields) = &$($m)? pattern.fields {
                self.pattern_fields(fields);
            }
        }

        fn pattern_fields(&mut self, fields: &'a $($m)? PatternFields) {
            // A pattern written in place of a binder is a pattern of its own.
            for (at, binder) in (&$($m)? fields.binders.value).into_iter().enumerate() {
                if fields.nested.get(at).is_none_or(Option::is_none) {
                    self.leaf_name(binder);
                }
            }
            for selector in &$($m)? fields.selectors {
                if let Some(selector) = selector {
                    self.leaf_name(selector);
                }
            }
            for nested in &$($m)? fields.nested {
                if let Some(inner) = nested {
                    self.variant_pattern(&$($m)? inner.value);
                }
            }
        }

        fn match_pattern(&mut self, pattern: &'a $($m)? MatchPattern) {
            match pattern {
                MatchPattern::Variant(variant) => self.variant_pattern(variant),
                MatchPattern::Integer(root) | MatchPattern::Text(root) => self.expression(root),
                MatchPattern::Domain { binder, domain, .. } => {
                    if let Some(binder) = binder {
                        self.leaf_name(binder);
                    }
                    self.expression(domain);
                }
                MatchPattern::Else { .. } => {}
            }
        }

        fn expression(&mut self, root: &'a $($m)? Expression) {
            let outer = self.enter_expression(root);
            let span = root.span_id;
            match &$($m)? root.value {
        Expr::Literal(..) | Expr::Hole | Expr::Missing => {}
        Expr::Name(name) => self.leaf_text(name, span),
        Expr::Query { name, .. } => self.leaf_name(name),
        Expr::PrefixedType(prefixed) => {
            if let Some(group) = &$($m)? prefixed.group {
                for component in &$($m)? group.value.components {
                    self.leaf_name(component);
                }
            }
            self.expression(&$($m)? prefixed.target);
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
        Expr::Unary { operand, .. } => self.expression(operand),
        Expr::Binary { left, right, .. } => {
            self.expression(left);
            self.expression(right);
        }
        Expr::Case { name, .. } => self.expression(name),
        Expr::Within { range, .. } => self.expression(range),
        Expr::IsTest(test) => {
            self.expression(&$($m)? test.subject);
            self.match_pattern(&$($m)? test.pattern.value);
        }
        Expr::Bind(binding) => self.binding(binding, span),
        Expr::Cast { value, target, .. } => {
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
            for label in &$($m)? array.labels {
                if let Some(label) = label {
                    self.leaf_name(label);
                }
            }
            for element in &$($m)? array.elements {
                self.expression(element);
            }
            if let Some(length) = &$($m)? array.length {
                self.expression(&$($m)? length.value);
            }
        }
        Expr::Sequence(sequence) => {
            for element in &$($m)? sequence.elements {
                self.expression(element);
            }
        }
        Expr::Repeat(repeat) => {
            self.expression(&$($m)? repeat.value);
            self.expression(&$($m)? repeat.length);
        }
        Expr::Select(select) => {
            self.expression(&$($m)? select.base);
            self.expression(&$($m)? select.index);
            if let Some(length) = &$($m)? select.length {
                self.expression(&$($m)? length.value);
            }
        }
        Expr::NumericSelect(select) => {
            self.expression(&$($m)? select.base);
            self.expression(&$($m)? select.index);
        }
        Expr::Range { start, end, .. } => {
            self.expression(start);
            self.expression(end);
        }
        Expr::Loop(looped) => match &$($m)? **looped {
            LoopExpression::For {
                binder,
                iterable,
                invariant,
                body,
                ..
            } => {
                self.leaf_name(binder);
                self.expression(iterable);
                if let Some(invariant) = invariant {
                    self.expression(&$($m)? invariant.condition);
                }
                self.expression(body);
            }
            LoopExpression::While {
                condition,
                invariant,
                body,
                ..
            } => {
                self.expression(condition);
                if let Some(invariant) = invariant {
                    self.expression(&$($m)? invariant.condition);
                }
                self.expression(body);
            }
        },
        Expr::Match(case) => {
            self.leaf_when(case.when_keyword);
            self.expression(&$($m)? case.subject);
            for arm in &$($m)? case.arms.value {
                    let outer = self.enter_arm(arm);
                    self.match_pattern(&$($m)? arm.value.pattern.value);
                    if let Some(guard) = &$($m)? arm.value.guard {
                        self.expression(&$($m)? guard.condition);
                    }
                    self.expression(&$($m)? arm.value.body);
                    self.leave(outer);
                }
            }
            Expr::Conditional(case) => {
            self.leaf_when(case.when_keyword);
            self.expression(&$($m)? case.condition);
            self.expression(&$($m)? case.then_branch);
            self.expression(&$($m)? case.else_branch);
        }
        Expr::Chain(chain) => {
            self.leaf_when(chain.when_keyword);
            for arm in &$($m)? chain.arms {
                self.expression(&$($m)? arm.value.condition);
                self.expression(&$($m)? arm.value.value);
            }
            self.expression(&$($m)? chain.otherwise);
        }
    }
            self.leave(outer);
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
