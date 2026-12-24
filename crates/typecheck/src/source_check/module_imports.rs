//! `core.memory use Region, carve` at the top of a file: names taken from a module.
//!
//! A module is not a value, so its names are taken with `use`, not taken apart as a record is
//! with `is`. Renames, `_`, and the no-parentheses form for two or more names read as they do in
//! a pattern. A name that is only used once need not be taken at all: `core.memory.carve(region)`
//! is a path to it. There is no string path form, so every module reached is one the package
//! manifest names.

use ast::{
    DestructurePattern, DestructureStatement, Expr, Expression, Item, Name, PatternFields,
    SourceFile, SpanId,
};

/// One top-level destructure read as an import, of another module or of another file of this
/// one.
pub(super) struct ModuleImport<'a> {
    pub(super) span: SpanId,
    pub(super) statement: &'a DestructureStatement,
    /// `None` when the value is not a dotted path or the pattern names a case.
    pub(super) path: Option<Vec<Name>>,
    pub(super) fields: Option<&'a PatternFields>,
}

impl ModuleImport<'_> {
    /// The file of `module` the path names: `core.memory.pointer` is `pointer.gin` of
    /// `core.memory`. A file's names are written down where they are used, as Rust's `use` does,
    /// while the module's files are still checked together, so they may use each other.
    pub(super) fn sibling(&self, module: &str, files: &[SourceFile]) -> Option<usize> {
        let dotted = self.dotted()?;
        let stem = dotted.strip_prefix(module)?.strip_prefix('.')?;
        files
            .iter()
            .position(|file| file.name.as_deref() == Some(stem))
    }

    pub(super) fn is_self(&self) -> bool {
        matches!(self.path.as_deref(), Some([only]) if only.value == "self")
    }

    pub(super) fn dotted(&self) -> Option<String> {
        let path = self.path.as_ref()?;
        Some(
            path.iter()
                .map(|name| name.value.as_str())
                .collect::<Vec<_>>()
                .join("."),
        )
    }
}

pub(super) fn module_imports(file: &SourceFile) -> impl Iterator<Item = ModuleImport<'_>> {
    file.items.iter().filter_map(|item| {
        let Item::Destructure(statement) = &item.value else {
            return None;
        };
        let fields = match &statement.pattern.value {
            DestructurePattern::Fields(fields) => Some(fields),
            DestructurePattern::Case(_) | DestructurePattern::Ends(_) => None,
        };
        Some(ModuleImport {
            span: item.span_id,
            statement,
            path: statement.path(),
            fields,
        })
    })
}

/// `core.memory.carve(region)`: a declaration of a dependency named by its module path, with
/// nothing taken apart first. Each such path becomes the one name `core.memory.carve`, which
/// the dependency's declarations are known by here. A path through a file of this module,
/// `core.memory.pointer.Address` in `core.memory`, becomes the one name
/// `core.memory.pointer.Address`, which the declaration is also known by. The files are copied only when one of them writes such a path.
pub(super) fn qualify(files: &[SourceFile], module: &str, modules: &[&str]) -> Qualified {
    let mut qualified = Qualified {
        files: None,
        used: vec![false; modules.len()],
        through_files: Vec::new(),
    };
    let own: Vec<String> = files
        .iter()
        .map(|file| match (&file.name, module.is_empty()) {
            (Some(stem), false) => format!("{module}.{stem}"),
            _ => String::new(),
        })
        .collect();
    let first_names: Vec<&str> = modules
        .iter()
        .copied()
        .chain(std::iter::once(module))
        .filter_map(|path| path.split('.').next())
        .filter(|name| !name.is_empty())
        .collect();
    for (index, file) in files.iter().enumerate() {
        let mentioned = file.tokens.iter().any(|token| {
            matches!(
                token.kind,
                ast::SourceTokenKind::Id | ast::SourceTokenKind::Tag
            ) && first_names.contains(&file.text_of(token.span))
        });
        if !mentioned {
            continue;
        }
        let mut file = file.clone();
        let mut changed = false;
        file.visit_expressions_mut(&mut |expression| {
            if let Some((from, name)) = through_file(expression, &own) {
                qualified.through_files.push(ThroughFile {
                    file: index,
                    from,
                    span: expression.span_id,
                    path: format!("{}.{name}", own[from]),
                    name,
                });
                changed = true;
            } else if let Some(module) = collapse(expression, modules) {
                qualified.used[module] = true;
                changed = true;
            }
        });
        if changed {
            qualified.files.get_or_insert_with(|| files.to_vec())[index] = file;
        }
    }
    qualified
}

pub(super) struct Qualified {
    /// The files with each written path made one name; `None` when no file writes one.
    pub(super) files: Option<Vec<SourceFile>>,
    /// Beside each module, whether a file names one of its declarations by path.
    pub(super) used: Vec<bool>,
    /// Each name written through a file of this module.
    pub(super) through_files: Vec<ThroughFile>,
}

/// `core.memory.pointer.Address` written in file `file`, naming file `from`; the expression at
/// `span` is now the one name `path`, which stands for `name`. A name with dots in it is never
/// a local's, so no local can take the path's place.
pub(super) struct ThroughFile {
    pub(super) file: usize,
    pub(super) from: usize,
    pub(super) span: SpanId,
    pub(super) path: String,
    pub(super) name: String,
}

/// `module.file.Name`, made the one name `module.file.Name`: the name, and the index of the
/// file it goes through.
fn through_file(expression: &mut Expression, own: &[String]) -> Option<(usize, String)> {
    let path = chain(expression)?;
    let (last, prefix) = path.split_last()?;
    let from = own
        .iter()
        .position(|dotted| !dotted.is_empty() && dotted.split('.').eq(prefix.iter().copied()))?;
    let name = (*last).to_owned();
    expression.value = Expr::Name(path.join("."));
    Some((from, name))
}

/// The names of `a.b.c`, when the expression is a dotted path of names.
fn chain(expression: &Expression) -> Option<Vec<&str>> {
    match &expression.value {
        Expr::Name(name) => Some(vec![name.as_str()]),
        Expr::Member { base, name } => {
            let mut path = chain(base)?;
            path.push(&name.value);
            Some(path)
        }
        _ => None,
    }
}

/// The longest module path the chain begins with, and the name after it, made one name. The
/// index of that module.
fn collapse(expression: &mut Expression, modules: &[&str]) -> Option<usize> {
    let path: Vec<String> = chain(expression)?.into_iter().map(str::to_owned).collect();
    if path.len() < 2 {
        return None;
    }
    let (length, module) = (1..path.len()).rev().find_map(|length| {
        let dotted = path[..length].join(".");
        modules
            .iter()
            .position(|module| *module == dotted)
            .map(|module| (length, module))
    })?;
    let dotted = path[..=length].join(".");
    let mut node = expression;
    for _ in 0..path.len() - (length + 1) {
        let Expr::Member { base, .. } = &mut node.value else {
            unreachable!("a chain is members down to its first name");
        };
        node = base;
    }
    node.value = Expr::Name(dotted);
    Some(module)
}
