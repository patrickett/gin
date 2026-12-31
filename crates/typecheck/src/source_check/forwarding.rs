//! `pick(x Num) Num: add_one` is `add_one(x)`: a body that is only the name of a function which
//! takes something is that function's call with the parameters declared here. Each body that is
//! only a name is also written as that call before checking, and the checker takes the call once
//! its names are known, so everything after reads an ordinary call.
use super::diagnostics::{FunctionDeclaration, declared_parameters};
use super::{Checker, Result};
use ast::{Annotation, Argument, Binding, Expr, Expression, Item, SourceFile, Spanned};
use std::collections::HashMap;

/// Each declaration whose body is only a name none of its parameters has, with that body written
/// as the call of the name.
pub(super) fn calls(files: &[SourceFile]) -> Vec<Binding> {
    files
        .iter()
        .flat_map(|file| &file.items)
        .filter_map(|item| match &item.value {
            Item::Binding(binding) => written_as_call(binding),
            _ => None,
        })
        .collect()
}

fn body_name(body: &Expression) -> Option<&str> {
    match &body.value {
        Expr::Group(inner) => body_name(inner),
        Expr::Name(name) => Some(name),
        _ => None,
    }
}

fn written_as_call(binding: &Binding) -> Option<Binding> {
    // `pick() (x Num) Num` gives back a function, so its body is not called.
    let gives_function = matches!(&binding.annotation, Some(written)
        if matches!(&written.value, Annotation::Expression(expression)
            if matches!(expression.value, Expr::FunctionType { .. })));
    let parameters = binding.parameters.as_ref()?;
    let body = &binding.value.as_ref()?.expression;
    let name = body_name(body)?;
    if gives_function
        || parameters.value.is_empty()
        || parameters
            .value
            .iter()
            .any(|parameter| parameter.value.name.value == name)
    {
        return None;
    }
    let arguments = parameters
        .value
        .iter()
        .map(|parameter| {
            let name = &parameter.value.name;
            let value = Spanned::new(Expr::Name(name.value.clone()), name.span_id);
            Spanned::new(Argument::Positional(value), name.span_id)
        })
        .collect();
    let callee = Spanned::new(Expr::Name(name.to_owned()), body.span_id);
    let call = Expr::Call {
        callee: Box::new(callee),
        arguments: Spanned::new(arguments, parameters.span_id),
    };
    let mut written = binding.clone();
    written.value.as_mut()?.expression = Spanned::new(call, body.span_id);
    Some(written)
}

impl<'a> Checker<'a> {
    /// Gives each declaration its call from `calls` where the name in its body is a function
    /// that takes something.
    pub(super) fn forward_bodies(
        &mut self,
        declarations: &mut [FunctionDeclaration<'a>],
        calls: &'a [Binding],
    ) -> Result<()> {
        let calls: HashMap<_, _> = calls.iter().map(|call| (call.name.span_id, call)).collect();
        for index in 0..declarations.len() {
            let declaration = &declarations[index];
            if declaration.receiver.is_some() || declaration.code_part {
                continue;
            }
            let Some(&call) = calls.get(&declaration.binding.name.span_id) else {
                continue;
            };
            let Some(Expr::Call { callee, .. }) =
                call.value.as_ref().map(|body| &body.expression.value)
            else {
                continue;
            };
            let Expr::Name(name) = &callee.value else {
                continue;
            };
            let Some(function) = self.lookup_symbol(name, true)? else {
                continue;
            };
            // A function of this module is read from its declaration, an imported one from
            // its interface.
            let takes_something = match declarations.get(function) {
                Some(named) => declared_parameters(named.binding)
                    .is_some_and(|parameters| !parameters.value.is_empty()),
                None => !self.function_interface(function)?.parameters.is_empty(),
            };
            if takes_something {
                declarations[index].binding = call;
            }
        }
        Ok(())
    }
}
