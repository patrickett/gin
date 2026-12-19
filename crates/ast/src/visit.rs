//! Every expression of a file, outermost first, for a pass that rewrites some of them.

use crate::{
    Annotation, Argument, Binding, Block, ClauseItem, Contract, DestructurePattern, DomainBase,
    ElseBranch, Expr, Expression, Item, LoopExpression, MatchPattern, Parameter, PatternFields,
    Refinement, RefinementPredicate, SourceFile, Spanned, Statement, TypeBody, TypeDomain,
    TypeMember, VariantPattern,
};

impl SourceFile {
    /// Calls `visit` on each expression, then walks into what the expression holds afterwards:
    /// an expression `visit` replaces is walked as it now is.
    pub fn visit_expressions_mut(&mut self, visit: &mut impl FnMut(&mut Expression)) {
        for item in &mut self.items {
            match &mut item.value {
                Item::Destructure(destructure) => {
                    pattern(&mut destructure.pattern.value, visit);
                    expression(&mut destructure.value, visit);
                }
                Item::Binding(binding) => self::binding(binding, visit),
                Item::Type(declaration) => {
                    parameters(&mut declaration.parameters, visit);
                    match &mut declaration.body.value {
                        TypeBody::Is(root) => expression(root, visit),
                        TypeBody::Domain(domain) => self::domain(&mut domain.value, visit),
                        TypeBody::Has(members) => {
                            for member in members {
                                match &mut member.value {
                                    TypeMember::Binding(binding) => self::binding(binding, visit),
                                    TypeMember::ProvisionApplied(applied) => {
                                        expression(applied, visit);
                                    }
                                    TypeMember::Provision(_) | TypeMember::Error => {}
                                }
                            }
                        }
                    }
                }
                Item::Expression(root) => expression(root, visit),
                Item::Private
                | Item::Entry
                | Item::Unchecked
                | Item::Wrap
                | Item::Unrestricted
                | Item::Error => {}
            }
        }
    }
}

type Visit<'v, F> = &'v mut F;

fn binding<F: FnMut(&mut Expression)>(binding: &mut Binding, visit: Visit<'_, F>) {
    parameters(&mut binding.parameters, visit);
    if let Some(annotation) = &mut binding.annotation {
        self::annotation(&mut annotation.value, visit);
    }
    if let Some(contract) = &mut binding.contract {
        self::contract(&mut contract.value, visit);
    }
    for alternative in &mut binding.alternatives {
        self::annotation(&mut alternative.value.annotation.value, visit);
        if let Some(contract) = &mut alternative.value.contract {
            self::contract(&mut contract.value, visit);
        }
    }
    for extra in &mut binding.extra_results {
        self::annotation(&mut extra.value.annotation.value, visit);
    }
    if let Some(value) = &mut binding.value {
        expression(&mut value.expression, visit);
    }
}

fn parameters<F: FnMut(&mut Expression)>(
    parameters: &mut Option<Spanned<Vec<Spanned<Parameter>>>>,
    visit: Visit<'_, F>,
) {
    if let Some(parameters) = parameters {
        parameter_list(&mut parameters.value, visit);
    }
}

fn parameter_list<F: FnMut(&mut Expression)>(
    parameters: &mut [Spanned<Parameter>],
    visit: Visit<'_, F>,
) {
    for parameter in parameters {
        if let Some(annotation) = &mut parameter.value.annotation {
            self::annotation(&mut annotation.value, visit);
        }
        if let Some(default) = &mut parameter.value.default {
            expression(default, visit);
        }
    }
}

fn annotation<F: FnMut(&mut Expression)>(annotation: &mut Annotation, visit: Visit<'_, F>) {
    match annotation {
        Annotation::Expression(root) => expression(root, visit),
        Annotation::Domain { domain, .. } => self::domain(&mut domain.value, visit),
        Annotation::Refined { base, refinements } => {
            if let Some(base) = base {
                expression(base, visit);
            }
            self::refinements(refinements, visit);
        }
        Annotation::Bound { bound, .. } => expression(bound, visit),
        Annotation::Predicate {
            predicate,
            refinements,
            ..
        } => {
            self::predicate(&mut predicate.value, visit);
            self::refinements(refinements, visit);
        }
    }
}

fn domain<F: FnMut(&mut Expression)>(domain: &mut TypeDomain, visit: Visit<'_, F>) {
    match &mut domain.base.value {
        DomainBase::Expression(root) => expression(root, visit),
        DomainBase::Range { lower, upper, .. } => {
            expression(lower, visit);
            expression(upper, visit);
        }
    }
    refinements(&mut domain.refinements, visit);
}

fn refinements<F: FnMut(&mut Expression)>(
    refinements: &mut [Spanned<Refinement>],
    visit: Visit<'_, F>,
) {
    for refinement in refinements {
        predicate(&mut refinement.value.predicate.value, visit);
    }
}

fn predicate<F: FnMut(&mut Expression)>(predicate: &mut RefinementPredicate, visit: Visit<'_, F>) {
    match predicate {
        RefinementPredicate::Expression(root) => expression(root, visit),
        RefinementPredicate::ImplicitComparison { right, .. } => expression(right, visit),
        RefinementPredicate::ImplicitDomain(domain) => self::domain(&mut domain.value, visit),
    }
}

fn contract<F: FnMut(&mut Expression)>(contract: &mut Contract, visit: Visit<'_, F>) {
    for item in &mut contract.items {
        match &mut item.value {
            ClauseItem::Transition(transition) => {
                expression(&mut transition.place, visit);
                expression(&mut transition.value, visit);
            }
            ClauseItem::Claim(claim) => predicate(claim, visit),
        }
    }
}

fn block<F: FnMut(&mut Expression)>(block: &mut Block, visit: Visit<'_, F>) {
    for statement in &mut block.statements {
        match &mut statement.value {
            Statement::Binding(binding) => self::binding(binding, visit),
            Statement::Assign(assign) => {
                expression(&mut assign.place, visit);
                expression(&mut assign.value, visit);
            }
            Statement::Destructure(destructure) => {
                pattern(&mut destructure.pattern.value, visit);
                expression(&mut destructure.value, visit);
            }
            Statement::Expression(root) => expression(root, visit),
            Statement::Return(statement) => {
                if let Some(value) = &mut statement.value {
                    expression(value, visit);
                }
            }
            Statement::When(when) => {
                expression(&mut when.condition, visit);
                self::block(&mut when.then_block.value, visit);
                else_branch(&mut when.else_branch, visit);
            }
            Statement::WhenIs(when) => {
                expression(&mut when.subject, visit);
                match_pattern(&mut when.pattern.value, visit);
                self::block(&mut when.then_block.value, visit);
                else_branch(&mut when.else_branch, visit);
            }
            Statement::Error => {}
        }
    }
}

fn else_branch<F: FnMut(&mut Expression)>(branch: &mut Option<ElseBranch>, visit: Visit<'_, F>) {
    if let Some(branch) = branch {
        block(&mut branch.block.value, visit);
    }
}

fn pattern<F: FnMut(&mut Expression)>(pattern: &mut DestructurePattern, visit: Visit<'_, F>) {
    match pattern {
        DestructurePattern::Case(variant) => variant_pattern(variant, visit),
        DestructurePattern::Fields(fields) | DestructurePattern::Ends(fields) => {
            pattern_fields(fields, visit);
        }
    }
}

fn variant_pattern<F: FnMut(&mut Expression)>(pattern: &mut VariantPattern, visit: Visit<'_, F>) {
    if let Some(qualifier) = &mut pattern.qualifier {
        expression(qualifier, visit);
    }
    if let Some(fields) = &mut pattern.fields {
        pattern_fields(fields, visit);
    }
}

fn pattern_fields<F: FnMut(&mut Expression)>(fields: &mut PatternFields, visit: Visit<'_, F>) {
    for inner in fields.nested.iter_mut().flatten() {
        variant_pattern(&mut inner.value, visit);
    }
}

fn match_pattern<F: FnMut(&mut Expression)>(pattern: &mut MatchPattern, visit: Visit<'_, F>) {
    match pattern {
        MatchPattern::Variant(variant) => variant_pattern(variant, visit),
        MatchPattern::Integer(root) | MatchPattern::Text(root) => expression(root, visit),
        MatchPattern::Domain { domain, .. } => expression(domain, visit),
        MatchPattern::Else { .. } => {}
    }
}

fn expression<F: FnMut(&mut Expression)>(root: &mut Expression, visit: Visit<'_, F>) {
    visit(root);
    match &mut root.value {
        Expr::Name(_) | Expr::Literal(_) | Expr::Query { .. } | Expr::Hole | Expr::Missing => {}
        Expr::PrefixedType(prefixed) => expression(&mut prefixed.target, visit),
        Expr::Member { base, .. } | Expr::IncompleteMember { base } => expression(base, visit),
        Expr::Call { callee, arguments } => {
            expression(callee, visit);
            for argument in &mut arguments.value {
                match &mut argument.value {
                    Argument::Positional(value) | Argument::Named { value, .. } => {
                        expression(value, visit);
                    }
                    Argument::Typed { annotation, .. } => expression(annotation, visit),
                }
            }
        }
        Expr::Unary { operand, .. } => expression(operand, visit),
        Expr::Binary { left, right, .. } => {
            expression(left, visit);
            expression(right, visit);
        }
        Expr::Case { name, .. } => expression(name, visit),
        Expr::Within { range, .. } => expression(range, visit),
        Expr::IsTest(test) => {
            expression(&mut test.subject, visit);
            match_pattern(&mut test.pattern.value, visit);
        }
        Expr::Bind(binding) => self::binding(binding, visit),
        Expr::Cast { value, target, .. } => {
            expression(value, visit);
            expression(target, visit);
        }
        Expr::FunctionType { parameters, result } => {
            parameter_list(&mut parameters.value, visit);
            if let Some(result) = result {
                annotation(&mut result.value, visit);
            }
        }
        Expr::Group(inner) => expression(inner, visit),
        Expr::Block(inner) => block(inner, visit),
        Expr::Array(array) => {
            for element in &mut array.elements {
                expression(element, visit);
            }
            if let Some(length) = &mut array.length {
                expression(&mut length.value, visit);
            }
        }
        Expr::Sequence(sequence) => {
            for element in &mut sequence.elements {
                expression(element, visit);
            }
        }
        Expr::Repeat(repeat) => {
            expression(&mut repeat.value, visit);
            expression(&mut repeat.length, visit);
        }
        Expr::Select(select) => {
            expression(&mut select.base, visit);
            expression(&mut select.index, visit);
            if let Some(length) = &mut select.length {
                expression(&mut length.value, visit);
            }
        }
        Expr::NumericSelect(select) => {
            expression(&mut select.base, visit);
            expression(&mut select.index, visit);
        }
        Expr::Range { start, end, .. } => {
            expression(start, visit);
            expression(end, visit);
        }
        Expr::Loop(looped) => match &mut **looped {
            LoopExpression::For {
                iterable,
                invariant,
                body,
                ..
            } => {
                expression(iterable, visit);
                if let Some(invariant) = invariant {
                    expression(&mut invariant.condition, visit);
                }
                expression(body, visit);
            }
            LoopExpression::While {
                condition,
                invariant,
                body,
                ..
            } => {
                expression(condition, visit);
                if let Some(invariant) = invariant {
                    expression(&mut invariant.condition, visit);
                }
                expression(body, visit);
            }
        },
        Expr::Match(case) => {
            expression(&mut case.subject, visit);
            for arm in &mut case.arms.value {
                match_pattern(&mut arm.value.pattern.value, visit);
                if let Some(guard) = &mut arm.value.guard {
                    expression(&mut guard.condition, visit);
                }
                expression(&mut arm.value.body, visit);
            }
        }
        Expr::Conditional(case) => {
            expression(&mut case.condition, visit);
            expression(&mut case.then_branch, visit);
            expression(&mut case.else_branch, visit);
        }
        Expr::Chain(chain) => {
            for arm in &mut chain.arms {
                expression(&mut arm.value.condition, visit);
                expression(&mut arm.value.value, visit);
            }
            expression(&mut chain.otherwise, visit);
        }
    }
}
