//! Reading a source text as the declarations it is made of, so a session can replace one by
//! name, and finding which declaration (and which parameters) a byte offset belongs to.

use std::collections::BTreeSet;

use ast::{Binding, Expr, Item, SourceFile, Statement, SyntaxNodeKind, TypeBody, TypeMember};

/// One parameter as written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParamInfo {
    pub name: String,
    /// Where the name is written.
    pub at: (usize, usize),
    pub convention: Option<String>,
    /// The annotation text as written (`in 0 to 9`, `Point`), or `None` for an unannotated one.
    pub ty: Option<String>,
}

/// A local bound before some point of a function body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalInfo {
    pub name: String,
    /// Where the name is written.
    pub at: (usize, usize),
    pub ty: Option<String>,
}

/// One top-level declaration: its leading `#entry`/`#unrestricted`/... marker lines included.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decl {
    /// `function`, `binding`, `type`, `import`.
    pub kind: &'static str,
    pub name: String,
    /// What a later declaration must equal to replace this one.
    pub key: String,
    pub start: usize,
    pub end: usize,
    pub params: Vec<ParamInfo>,
    /// The result's name, as in `f() out in 0 to 9`.
    pub binder: Option<String>,
    /// The result annotation as written.
    pub result: Option<String>,
    /// The `where` clause as written, and further result alternatives.
    pub contract: Option<String>,
    pub alternatives: Vec<String>,
    /// Methods of a `has` block, by byte range.
    pub members: Vec<Member>,
    /// The statements of the body, for locals.
    pub locals: Vec<(usize, LocalInfo)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub name: String,
    /// Where its own name is written.
    pub at: (usize, usize),
    pub start: usize,
    pub end: usize,
    pub params: Vec<ParamInfo>,
    pub binder: Option<String>,
    pub result: Option<String>,
    pub contract: Option<String>,
    pub alternatives: Vec<String>,
    pub locals: Vec<(usize, LocalInfo)>,
}

/// A parsed submission.
pub enum Split {
    Empty,
    Declarations(Vec<(Decl, String)>),
    /// A single expression, as written.
    Expression(String),
}

fn text(file: &SourceFile, id: ast::SpanId) -> &str {
    let span = file.span_table.get(id);
    file.text.get(span.start()..span.end()).unwrap_or("")
}

fn at(file: &SourceFile, id: ast::SpanId) -> (usize, usize) {
    let span = file.span_table.get(id);
    (span.start(), span.end())
}

fn params(file: &SourceFile, binding: &Binding) -> Vec<ParamInfo> {
    let Some(list) = &binding.parameters else {
        return Vec::new();
    };
    list.value
        .iter()
        .map(|p| ParamInfo {
            name: p.value.name.value.clone(),
            at: at(file, p.value.name.span_id),
            convention: p
                .value
                .convention
                .as_ref()
                .map(|c| text(file, c.span_id).trim().to_owned()),
            ty: p
                .value
                .annotation
                .as_ref()
                .map(|a| text(file, a.span_id).trim().to_owned()),
        })
        .collect()
}

fn locals(file: &SourceFile, binding: &Binding) -> Vec<(usize, LocalInfo)> {
    let Some(value) = &binding.value else {
        return Vec::new();
    };
    let Expr::Block(block) = &value.expression.value else {
        return Vec::new();
    };
    block
        .statements
        .iter()
        .filter_map(|statement| match &statement.value {
            Statement::Binding(local) if local.parameters.is_none() => {
                let end = file.span_table.get(statement.span_id).end();
                Some(vec![(
                    end,
                    LocalInfo {
                        name: local.name.value.clone(),
                        at: at(file, local.name.span_id),
                        ty: local
                            .annotation
                            .as_ref()
                            .map(|a| text(file, a.span_id).trim().to_owned()),
                    },
                )])
            }
            Statement::Destructure(destructure) => {
                let end = file.span_table.get(statement.span_id).end();
                let fields = destructure.pattern.value.fields()?;
                let declared = destructure
                    .pattern
                    .value
                    .case()
                    .map(|case| fields_of(file, &case.constructor.value))
                    .unwrap_or_default();
                Some(
                    fields
                        .binders
                        .value
                        .iter()
                        .zip(&fields.selectors)
                        .enumerate()
                        .map(|(index, (binder, selector))| {
                            // Once one part is labelled, a bare part names its field.
                            let labelled = fields.selectors.iter().any(Option::is_some);
                            let field = match (selector, labelled) {
                                (Some(name), _) => declared.iter().find(|(n, _)| *n == name.value),
                                (None, true) => declared.iter().find(|(n, _)| *n == binder.value),
                                (None, false) => declared.get(index),
                            };
                            let ty = field.and_then(|(_, ty)| ty.clone());
                            (
                                end,
                                LocalInfo {
                                    name: binder.value.clone(),
                                    at: at(file, binder.span_id),
                                    ty,
                                },
                            )
                        })
                        .collect(),
                )
            }
            _ => None,
        })
        .flatten()
        .collect()
}

/// The fields of the record `name` declared in `file`, in order, each with its annotation.
fn fields_of(file: &SourceFile, name: &str) -> Vec<(String, Option<String>)> {
    file.items
        .iter()
        .find_map(|item| match &item.value {
            Item::Type(declaration) if declaration.name.value == name => {
                match &declaration.body.value {
                    TypeBody::Has(members) => Some(members),
                    _ => None,
                }
            }
            _ => None,
        })
        .into_iter()
        .flatten()
        .filter_map(|member| match &member.value {
            TypeMember::Binding(field) if field.parameters.is_none() && field.value.is_none() => {
                let ty = field.annotation.as_ref();
                Some((
                    field.name.value.clone(),
                    ty.map(|a| text(file, a.span_id).trim().to_owned()),
                ))
            }
            _ => None,
        })
        .collect()
}

/// The declarations of `file`, in order, each with the markers that precede it.
pub fn declarations(file: &SourceFile) -> Vec<Decl> {
    let mut out = Vec::new();
    let mut marker: Option<usize> = None;
    for item in &file.items {
        let span = file.span_table.get(item.span_id);
        let (start, end) = (span.start(), span.end());
        let decl = |kind, name: String, key: String, binding: Option<&Binding>| Decl {
            kind,
            name,
            key,
            start: marker.unwrap_or(start),
            end,
            params: binding.map(|b| params(file, b)).unwrap_or_default(),
            binder: binding.and_then(|b| b.result_binder.as_ref().map(|n| n.value.clone())),
            result: binding.and_then(|b| {
                b.annotation
                    .as_ref()
                    .map(|a| text(file, a.span_id).trim().to_owned())
            }),
            contract: binding.and_then(|b| {
                b.contract
                    .as_ref()
                    .map(|c| text(file, c.span_id).trim().to_owned())
            }),
            alternatives: binding
                .map(|b| {
                    b.alternatives
                        .iter()
                        .map(|a| text(file, a.span_id).trim().to_owned())
                        .collect()
                })
                .unwrap_or_default(),
            members: Vec::new(),
            locals: binding.map(|b| locals(file, b)).unwrap_or_default(),
        };
        match &item.value {
            Item::Entry | Item::Unchecked | Item::Wrap | Item::Unrestricted => {
                marker.get_or_insert(start);
                continue;
            }
            Item::Binding(binding) => {
                let name = binding.name.value.clone();
                let (kind, key) = match &binding.parameters {
                    Some(list) => ("function", format!("fn {name}/{}", list.value.len())),
                    None => ("binding", format!("let {name}")),
                };
                out.push(decl(kind, name, key, Some(binding)));
            }
            Item::Type(declaration) => {
                let name = declaration.name.value.clone();
                let key = match &declaration.body.value {
                    TypeBody::Has(_) => {
                        let header = file.text[start..end].lines().next().unwrap_or("").trim();
                        format!("has {header}")
                    }
                    _ => format!("type {name}"),
                };
                let mut d = decl("type", name.clone(), key, None);
                if let TypeBody::Has(members) = &declaration.body.value {
                    for member in members {
                        if let TypeMember::Binding(b) = &member.value {
                            let span = file.span_table.get(member.span_id);
                            d.members.push(Member {
                                name: format!("{name}.{}", b.name.value),
                                at: at(file, b.name.span_id),
                                start: span.start(),
                                end: span.end(),
                                params: params(file, b),
                                binder: b.result_binder.as_ref().map(|n| n.value.clone()),
                                result: b
                                    .annotation
                                    .as_ref()
                                    .map(|a| text(file, a.span_id).trim().to_owned()),
                                contract: b
                                    .contract
                                    .as_ref()
                                    .map(|c| text(file, c.span_id).trim().to_owned()),
                                alternatives: b
                                    .alternatives
                                    .iter()
                                    .map(|a| text(file, a.span_id).trim().to_owned())
                                    .collect(),
                                locals: locals(file, b),
                            });
                        }
                    }
                }
                out.push(d);
            }
            Item::Destructure(_) => {
                let key = format!("import {}", file.text[start..end].trim());
                out.push(decl("import", key.clone(), key, None));
            }
            Item::Expression(_) | Item::Error => {}
        }
        marker = None;
    }
    out
}

/// Beside each of `decls`, the declarations of `file` in order: every name in its tree.
pub fn written_names(file: &SourceFile, decls: &[Decl]) -> Vec<BTreeSet<String>> {
    let mut names = vec![BTreeSet::new(); decls.len()];
    for (node, _) in file.syntax_nodes() {
        let SyntaxNodeKind::Name(name) = node.kind else {
            continue;
        };
        let index = decls.partition_point(|decl| decl.end < node.span.end());
        if decls
            .get(index)
            .is_some_and(|decl| decl.start <= node.span.start())
        {
            names[index].insert(name.to_owned());
        }
    }
    names
}

/// Split a submission into declarations, or recognise one expression.
pub fn split(source: &str) -> Result<Split, Vec<diagnostic::Diagnostic>> {
    if source.trim().is_empty() {
        return Ok(Split::Empty);
    }
    let file = parser::parse_strict(source)?;
    let expressions = file
        .items
        .iter()
        .filter(|i| matches!(i.value, Item::Expression(_)))
        .count();
    if expressions > 0 {
        if file.items.len() == 1 {
            return Ok(Split::Expression(source.trim().to_owned()));
        }
        return Err(vec![diagnostic::Diagnostic::new(
            diagnostic::code::SourceCheckCode::NotSupported,
            "a submission is either declarations or one expression, not both",
            diagnostic::Support::Fix(
                "submit the declarations first, then the expression".to_owned(),
            ),
        )]);
    }
    let decls = declarations(&file);
    Ok(Split::Declarations(
        decls
            .into_iter()
            .map(|d| {
                let t = source[d.start..d.end].to_owned();
                (d, t)
            })
            .collect(),
    ))
}
