//! The files of one module share a namespace for checking, but a file sees only what it
//! declares and what it imports: a name declared in `pointer.gin` of `core.memory` is written
//! down with `core.memory.pointer use Pointer` before it is used, so every name in a file can be
//! traced to the file it came from.

use ast::{
    BinaryOperator, Expr, Expression, Item, SourceFile, SpanId, SyntaxNodeKind, TypeBody,
    TypeMember,
};

use std::collections::HashSet;

use super::diagnostics::DiagnosticResult;
use super::*;
use module_imports::module_imports;

mod locals;

impl<'a> Checker<'a> {
    /// Only the first `count` files are the module's own; any after them are imported traits.
    /// `through` lists the names written as `core.memory.pointer.Address`, each of which must
    /// be declared in the file its path names.
    pub(super) fn file_visibility(
        &mut self,
        module: &str,
        count: usize,
        through: &[module_imports::ThroughFile],
        roots: &HashSet<&str>,
    ) -> DiagnosticResult<()> {
        let files = &self.files[..count];
        for file in files {
            self.unshadowed_roots(file, roots)?;
        }
        let declared: Vec<Vec<&'a str>> = files.iter().map(declared_names).collect();
        let dependency_imports: Vec<Vec<&str>> = files
            .iter()
            .map(|file| dependency_imports(file, module, files))
            .collect();
        let path = |file: &SourceFile| match &file.name {
            Some(stem) => format!("{module}.{stem}"),
            None => format!("{module}.<file>"),
        };
        for (index, file) in files.iter().enumerate() {
            let declaring = |name: &str| {
                declared
                    .iter()
                    .enumerate()
                    .position(|(other, names)| other != index && names.contains(&name))
            };
            let mut imported = Vec::new();
            for (name, span, from) in current_imports(file, module, files) {
                self.charge(declared.len() + name.len())
                    .map_err(|flaw| self.unplaced(flaw))?;
                if from == index || !declared[from].contains(&name) {
                    let detail = format!(
                        "`{} use {name}` names nothing declared in that file",
                        path(&files[from])
                    );
                    let error = self.explain(
                        SourceCheckError::UnknownName,
                        SourceCheckCode::UnknownName,
                        detail,
                        explain::Support::Fix(
                            "check the name, or declare it in that file".to_owned(),
                        ),
                    );
                    return Err(self.failure(error, span));
                }
                imported.push(name);
            }
            if files.len() == 1 {
                continue;
            }
            let references = references(file);
            self.charge(references.len())
                .map_err(|flaw| self.unplaced(flaw))?;
            for (name, span) in references {
                if let Some(written) = through
                    .iter()
                    .find(|written| written.file == index && written.span == span)
                {
                    if declared[written.from].contains(&written.name.as_str()) {
                        continue;
                    }
                    let detail = format!("`{name}` names nothing declared in that file");
                    let error = self.explain(
                        SourceCheckError::UnknownName,
                        SourceCheckCode::UnknownName,
                        detail,
                        explain::Support::Fix(
                            "check the name, or declare it in that file".to_owned(),
                        ),
                    );
                    return Err(self.failure(error, span));
                }
                if declared[index].contains(&name)
                    || imported.contains(&name)
                    || dependency_imports[index].contains(&name)
                {
                    continue;
                }
                let (detail, fix) = if let Some(other) = declaring(name) {
                    (
                        format!("`{name}` is declared in another file of this module"),
                        format!("add `{} use {name}` to this file", path(&files[other])),
                    )
                } else if dependency_imports.iter().any(|names| names.contains(&name)) {
                    (
                        format!("`{name}` is imported by another file of this module"),
                        "import it explicitly in this file too".to_owned(),
                    )
                } else {
                    continue;
                };
                let error = self.explain(
                    SourceCheckError::UnknownName,
                    SourceCheckCode::UnknownName,
                    detail,
                    explain::Support::Fix(fix),
                );
                return Err(self.failure(error, span));
            }
        }
        Ok(())
    }
}

impl Checker<'_> {
    /// `lib` in `lib.util.five()` is always the package: no name in the module may be `lib`,
    /// so a path never has to be told apart from a local's fields.
    fn unshadowed_roots(
        &mut self,
        file: &SourceFile,
        roots: &HashSet<&str>,
    ) -> DiagnosticResult<()> {
        if roots.is_empty() {
            return Ok(());
        }
        let nodes = file.syntax_nodes();
        let locals = locals::collect(file, &nodes);
        let top = file.items.iter().filter_map(|item| match &item.value {
            Item::Type(declaration) => {
                Some((declaration.name.value.as_str(), declaration.name.span_id))
            }
            Item::Binding(binding) => Some((binding.name.value.as_str(), binding.name.span_id)),
            _ => None,
        });
        let taken = module_imports(file)
            .filter_map(|import| import.fields)
            .flat_map(|fields| &fields.binders.value)
            .map(|binder| (binder.value.as_str(), binder.span_id));
        let binders: Vec<(&str, SpanId)> = top
            .chain(taken)
            .chain(locals.iter().map(|local| (local.name, local.binder)))
            .collect();
        self.charge(binders.len())
            .map_err(|flaw| self.unplaced(flaw))?;
        for (name, span) in binders {
            if roots.contains(&name) {
                let detail = format!("`{name}` begins paths into a package, as in `{name}.module`");
                let error = self.explain(
                    SourceCheckError::Duplicate,
                    SourceCheckCode::DeclaredTwice,
                    detail,
                    explain::Support::Fix("choose another name".to_owned()),
                );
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

/// Each name taken from another file of this module, with the index of the file it names.
fn current_imports<'f>(
    file: &'f SourceFile,
    module: &str,
    files: &[SourceFile],
) -> Vec<(&'f str, SpanId, usize)> {
    module_imports(file)
        .filter_map(|import| Some((import.sibling(module, files)?, import.fields?)))
        .flat_map(|(from, fields)| {
            fields
                .binders
                .value
                .iter()
                .map(move |name| (name.value.as_str(), name.span_id, from))
        })
        .collect()
}

fn dependency_imports<'f>(
    file: &'f SourceFile,
    module: &str,
    files: &[SourceFile],
) -> Vec<&'f str> {
    module_imports(file)
        .filter(|import| import.sibling(module, files).is_none())
        .filter_map(|import| import.fields)
        .flat_map(|fields| &fields.binders.value)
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
    // The module path of `core.memory use Name` names a module, not a declaration.
    let paths: Vec<SpanId> = module_imports(file)
        .map(|import| import.statement.value.span_id)
        .collect();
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
        if paths
            .iter()
            .any(|path| file.span_table.get(*path).contains(node.span.start()))
        {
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
