//! The files of one module share a namespace for checking, but a file sees only what it
//! declares and what it imports: a name declared in a sibling file is written down with
//! `use Name` before it is used, so every name in a file can be traced to where it came from.

use ast::{
    BinaryOperator, Expr, Expression, ImportSource, Item, SourceFile, SpanId, SyntaxNodeKind,
    TypeBody, TypeMember,
};

use super::diagnostics::DiagnosticResult;
use super::*;

mod locals;

impl<'a> Checker<'a> {
    /// Only the first `count` files are the module's own; any after them are imported traits.
    pub(super) fn file_visibility(&mut self, count: usize) -> DiagnosticResult<()> {
        let files = &self.files[..count];
        let declared: Vec<Vec<&'a str>> = files.iter().map(declared_names).collect();
        let dependency_imports: Vec<Vec<&str>> = files.iter().map(dependency_imports).collect();
        for (index, file) in files.iter().enumerate() {
            let others = |name: &str| {
                declared
                    .iter()
                    .enumerate()
                    .any(|(other, names)| other != index && names.contains(&name))
            };
            let mut imported = Vec::new();
            for (name, span) in current_imports(file) {
                self.charge(declared.len() + name.len())?;
                if !others(name) {
                    let detail = format!(
                        "`use {name}` names nothing declared in another file of this module"
                    );
                    let error = self.explain(SourceCheckError::UnknownName, detail);
                    return Err(self.failure(error, span));
                }
                imported.push(name);
            }
            if files.len() == 1 {
                continue;
            }
            let references = references(file);
            self.charge(references.len())?;
            for (name, span) in references {
                if declared[index].contains(&name)
                    || imported.contains(&name)
                    || dependency_imports[index].contains(&name)
                {
                    continue;
                }
                let detail = if others(name) {
                    format!(
                        "`{name}` is declared in another file of this module; add `use {name}` to this file"
                    )
                } else if dependency_imports.iter().any(|names| names.contains(&name)) {
                    format!(
                        "`{name}` is imported by another file of this module; import it explicitly in this file too"
                    )
                } else {
                    continue;
                };
                let error = self.explain(SourceCheckError::UnknownName, detail);
                return Err(self.failure(error, span));
            }
        }
        Ok(())
    }
}

fn declared_names(file: &SourceFile) -> Vec<&str> {
    file.items
        .iter()
        .filter_map(|item| match &item.value {
            Item::Type(declaration) => Some(declaration.name.value.as_str()),
            Item::Binding(binding) => Some(binding.name.value.as_str()),
            _ => None,
        })
        .collect()
}

fn current_imports(file: &SourceFile) -> Vec<(&str, SpanId)> {
    let mut names = Vec::new();
    for item in &file.items {
        let Item::Import(import) = &item.value else {
            continue;
        };
        for entry in &import.entries {
            if let ImportSource::Current(name) = &entry.source.value {
                names.push((name.value.as_str(), entry.span_id));
            }
        }
    }
    names
}

fn dependency_imports(file: &SourceFile) -> Vec<&str> {
    file.items
        .iter()
        .filter_map(|item| match &item.value {
            Item::Import(import) => Some(import),
            _ => None,
        })
        .flat_map(|import| &import.entries)
        .filter(|entry| matches!(entry.source.value, ImportSource::Module(_)))
        .flat_map(|entry| &entry.members)
        .filter_map(|member| member.alias.as_ref().or_else(|| member.path.last()))
        .map(|name| name.value.as_str())
        .collect()
}

fn references(file: &SourceFile) -> Vec<(&str, SpanId)> {
    let mut variants: Vec<*const Expression> = Vec::new();
    let mut names = Vec::new();
    for item in &file.items {
        let Item::Type(declaration) = &item.value else {
            continue;
        };
        match &declaration.body.value {
            TypeBody::Is(root) => variant_names(root, &mut variants),
            TypeBody::Has(members) => {
                for member in members {
                    if let TypeMember::Provision(name) = &member.value {
                        names.push((name.value.as_str(), name.span_id));
                    }
                }
            }
            TypeBody::Domain(_) => {}
        }
    }
    let nodes = file.syntax_nodes();
    let locals = locals::collect(file, &nodes);
    for (node, parent) in &nodes {
        let SyntaxNodeKind::Expression(expression) = node.kind else {
            continue;
        };
        let Expr::Name(name) = &expression.value else {
            continue;
        };
        if variants.contains(&(expression as *const Expression)) {
            continue;
        }
        if parent.is_some_and(|parent| {
            matches!(nodes[parent].0.kind,
                SyntaxNodeKind::Expression(expression) if matches!(expression.value, Expr::Case { .. }))
        }) {
            continue;
        }
        if locals
            .iter()
            .any(|local| local.name == name && local.scope.contains(node.span.start()))
        {
            continue;
        }
        names.push((name.as_str(), expression.span_id));
    }
    names
}

/// The constructor names of an `or` list: `Flaw` in `Flaw(Reason)` and `Debug` in
/// `Debug = 'debug'`. A bare name may be a type already declared, so it stays a reference.
fn variant_names(root: &Expression, variants: &mut Vec<*const Expression>) {
    let listed = matches!(&root.value, Expr::Binary { operator, .. } if operator.value == BinaryOperator::Or);
    if !listed {
        return;
    }
    let mut pending = vec![root];
    while let Some(expression) = pending.pop() {
        match &expression.value {
            Expr::Binary {
                left,
                operator,
                right,
            } => match operator.value {
                BinaryOperator::Or => {
                    pending.push(right);
                    pending.push(left);
                }
                BinaryOperator::Equal => variants.push(&**left as *const Expression),
                _ => {}
            },
            Expr::Call { callee, .. } => variants.push(&**callee as *const Expression),
            _ => {}
        }
    }
}
