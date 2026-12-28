use ast::{
    Binding, DestructurePattern, Expr, LoopExpression, MatchPattern, Parameter, SourceFile, Span,
    SpanId, Spanned, Statement, SyntaxNode, SyntaxNodeKind as Kind, VariantPattern,
};

type Nodes<'a> = [(SyntaxNode<'a>, Option<usize>)];

pub(super) struct Local<'a> {
    pub name: &'a str,
    pub scope: Span,
    pub binder: SpanId,
}

pub(super) fn collect<'a>(file: &SourceFile, nodes: &Nodes<'a>) -> Vec<Local<'a>> {
    let mut locals = Vec::new();
    for (index, (node, _)) in nodes.iter().enumerate() {
        match node.kind {
            Kind::Binding(binding) => {
                parameters(
                    file,
                    binding.parameters.as_ref(),
                    node.span.end(),
                    &mut locals,
                );
                result_binder(file, binding, &mut locals);
            }
            Kind::TypeDeclaration(declaration) => {
                parameters(
                    file,
                    declaration.parameters.as_ref(),
                    node.span.end(),
                    &mut locals,
                );
            }
            Kind::Statement(statement) => match &statement.value {
                Statement::Binding(binding) => {
                    if let Some(scope) = following_scope(file, nodes, index) {
                        locals.push(Local {
                            name: &binding.name.value,
                            scope,
                            binder: binding.name.span_id,
                        });
                    }
                }
                Statement::Destructure(destructure) => {
                    if let Some(scope) = following_scope(file, nodes, index) {
                        match &destructure.pattern.value {
                            DestructurePattern::Case(variant) => {
                                pattern(variant, scope, &mut locals);
                            }
                            DestructurePattern::Fields(fields)
                            | DestructurePattern::Ends(fields) => {
                                locals.extend(fields.binders.value.iter().map(|binder| Local {
                                    name: &binder.value,
                                    scope,
                                    binder: binder.span_id,
                                }));
                            }
                        }
                    }
                }
                Statement::WhenIs(when) => {
                    if let MatchPattern::Variant(variant) = &when.pattern.value {
                        pattern(
                            variant,
                            file.span_table.get(when.then_block.span_id),
                            &mut locals,
                        );
                    }
                }
                _ => {}
            },
            Kind::MatchArm(arm) => {
                if let MatchPattern::Variant(variant) = &arm.value.pattern.value {
                    let start = file.span_table.get(arm.value.pattern.span_id).end();
                    pattern(variant, Span::new(start, node.span.end()), &mut locals);
                }
            }
            Kind::Expression(expression) => {
                let Expr::Loop(looped) = &expression.value else {
                    continue;
                };
                let LoopExpression::For {
                    binder, iterable, ..
                } = looped.as_ref()
                else {
                    continue;
                };
                let start = file.span_table.get(iterable.span_id).end();
                locals.push(Local {
                    name: &binder.value,
                    scope: Span::new(start, node.span.end()),
                    binder: binder.span_id,
                });
            }
            _ => {}
        }
    }
    locals
}

fn parameters<'a>(
    file: &SourceFile,
    parameters: Option<&'a Spanned<Vec<Spanned<Parameter>>>>,
    end: usize,
    locals: &mut Vec<Local<'a>>,
) {
    for parameter in parameters
        .into_iter()
        .flat_map(|parameters| &parameters.value)
    {
        let start = file.span_table.get(parameter.span_id).end();
        locals.push(Local {
            name: &parameter.value.name.value,
            scope: Span::new(start, end),
            binder: parameter.value.name.span_id,
        });
    }
}

fn result_binder<'a>(file: &SourceFile, binding: &'a Binding, locals: &mut Vec<Local<'a>>) {
    let Some(name) = &binding.result_binder else {
        return;
    };
    for contract in binding.contract.iter().chain(
        binding
            .alternatives
            .iter()
            .filter_map(|alternative| alternative.value.contract.as_ref()),
    ) {
        locals.push(Local {
            name: &name.value,
            scope: file.span_table.get(contract.span_id),
            binder: name.span_id,
        });
    }
}

fn pattern<'a>(variant: &'a VariantPattern, scope: Span, locals: &mut Vec<Local<'a>>) {
    let mut pending = vec![variant];
    while let Some(variant) = pending.pop() {
        let Some(fields) = &variant.fields else {
            continue;
        };
        for (index, binder) in fields.binders.value.iter().enumerate() {
            match fields.nested.get(index).and_then(Option::as_ref) {
                Some(nested) => pending.push(&nested.value),
                None => locals.push(Local {
                    name: &binder.value,
                    scope,
                    binder: binder.span_id,
                }),
            }
        }
    }
}

fn following_scope(file: &SourceFile, nodes: &Nodes<'_>, index: usize) -> Option<Span> {
    let start = nodes[index].0.span.end();
    let position = nodes[index].0.span.start();
    let mut parent = nodes[index].1;
    for _ in 0..nodes.len() {
        let ancestor = parent?;
        let (node, next) = nodes[ancestor];
        match node.kind {
            Kind::Expression(expression) if matches!(expression.value, Expr::Block(_)) => {
                return Some(Span::new(start, node.span.end()));
            }
            Kind::Statement(statement) => {
                let blocks = match &statement.value {
                    Statement::When(when) => Some((&when.then_block, &when.else_branch)),
                    Statement::WhenIs(when) => Some((&when.then_block, &when.else_branch)),
                    _ => None,
                };
                if let Some((then, otherwise)) = blocks {
                    for block in std::iter::once(then).chain(otherwise.iter().map(|b| &b.block)) {
                        let span = file.span_table.get(block.span_id);
                        if span.contains(position) {
                            return Some(Span::new(start, span.end()));
                        }
                    }
                }
            }
            _ => {}
        }
        parent = next;
    }
    None
}
