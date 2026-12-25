//! Hover: what `$inspect` says about the name under the cursor, as markdown.
//!
//! `inspect` needs a module that checked, so the document is inspected with its flawed
//! declarations blanked (they are reported as diagnostics instead). A name that is not a
//! top-level type, alias, constant or function falls back to what was written: a parameter or
//! a local with its annotation. All numbers (size, alignment, offsets, registers, values) are
//! the checker's and lowering's, through `ginterpreter::inspect`.

use ast::{
    BinaryOperator, CommentKind, Expr, Expression, FieldAttribute, Item, LiteralKind, Name,
    SourceFile, Span, SyntaxNodeKind, TypeBody, TypeMember,
};
use ginterpreter::check::{Checked, HoleInfo, check_text};
use ginterpreter::inspect::{inspect, value_of_function};
use ginterpreter::source::{Decl, LocalInfo, Member, ParamInfo, declarations};
use lsp_types::{Hover, HoverContents, MarkupContent, MarkupKind};
use serde_json::Value as Json;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::analysis::{package_root, without_flawed};
use crate::position::LineIndex;

mod package;

#[cfg(test)]
mod cache_tests;

/// Everything hover needs about one version of one document, built once.
pub struct HoverState {
    /// The check of the document as written (its flaws and holes).
    pub original: Checked,
    /// The check with flawed declarations blanked, when the document has flaws; `module` is
    /// present when that checks.
    blanked: Option<Checked>,
    /// The recovered syntax tree, which exists even when the text has syntax errors.
    pub syntax: Option<SourceFile>,
    pub decls: Vec<Decl>,
    unions: Vec<Union>,
    /// The module the document is: its package's name and the directories below the package
    /// root, `core.int`; the file's stem when it is in no package.
    module: String,
    inspections: BTreeMap<String, OnceLock<Json>>,
    package: Option<package::PackageHover>,
}

/// A type written `Name is A or B(payload)`: its variants as written.
struct Union {
    name: String,
    /// Where the declaration starts, its markers included.
    start: usize,
    variants: Vec<Variant>,
}

struct Variant {
    /// Where the written arm begins: its dot, for a case written `.Name`.
    arm_start: usize,
    name: String,
    name_start: usize,
    name_end: usize,
    /// `B(payload)`, whitespace collapsed.
    written: String,
}

impl Union {
    /// `Name is A\n    or B(payload)`, with the markers above it.
    fn definition(&self, text: &str) -> String {
        let first = self.variants.first().map_or(self.start, |v| v.arm_start);
        let header = text.get(self.start..first).unwrap_or("").trim_end();
        let variants: Vec<&str> = self.variants.iter().map(|v| v.written.as_str()).collect();
        format!("{header} {}", variants.join("\n    or "))
    }
}

fn unions(syntax: &SourceFile, decls: &[Decl]) -> Vec<Union> {
    syntax
        .items
        .iter()
        .filter_map(|item| {
            let Item::Type(declaration) = &item.value else {
                return None;
            };
            let TypeBody::Is(body) = &declaration.body.value else {
                return None;
            };
            let mut arms = Vec::new();
            or_arms(body, &mut arms);
            if arms.len() < 2 {
                return None;
            }
            let variants: Vec<Variant> = arms
                .into_iter()
                .filter_map(|arm| variant(syntax, arm))
                .collect();
            let name = declaration.name.value.clone();
            let start = decls
                .iter()
                .find(|d| d.name == name && d.kind == "type")
                .map_or_else(|| syntax.span_table.get(item.span_id).start(), |d| d.start);
            Some(Union {
                name,
                start,
                variants,
            })
        })
        .collect()
}

fn or_arms<'a>(expression: &'a Expression, arms: &mut Vec<&'a Expression>) {
    match &expression.value {
        Expr::Binary {
            left,
            operator,
            right,
        } if operator.value == BinaryOperator::Or => {
            or_arms(left, arms);
            or_arms(right, arms);
        }
        _ => arms.push(expression),
    }
}

fn variant(syntax: &SourceFile, arm: &Expression) -> Option<Variant> {
    let head = match &arm.value {
        Expr::Call { callee, .. } => callee.as_ref(),
        _ => arm,
    };
    // `.Name` declares a case: its name is the word after the dot.
    let head = match &head.value {
        Expr::Case { name, .. } => name.as_ref(),
        _ => head,
    };
    let Expr::Name(name) = &head.value else {
        return None;
    };
    let name_span = syntax.span_table.get(head.span_id);
    let written = syntax
        .span_table
        .get(arm.span_id)
        .extract(&syntax.text)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let arm_start = syntax.span_table.get(arm.span_id).start();
    Some(Variant {
        arm_start,
        name: name.to_string(),
        name_start: name_span.start(),
        name_end: name_span.end(),
        written,
    })
}

impl HoverState {
    pub fn new(file: &str, text: &str) -> Self {
        let original = check_text(file, text);
        let syntax = parser::parse(text).ok().map(|output| output.file);
        let decls = syntax.as_ref().map(declarations).unwrap_or_default();
        let unions = syntax
            .as_ref()
            .map(|s| unions(s, &decls))
            .unwrap_or_default();
        let blanked = (original.module.is_none() && !original.decls.is_empty())
            .then(|| without_flawed(file, text, &original));
        let inspections = inspection_cache(blanked.as_ref().unwrap_or(&original), &decls);
        Self {
            original,
            blanked,
            syntax,
            decls,
            unions,
            module: module_path(Path::new(file)),
            inspections,
            package: None,
        }
    }

    pub fn with_buffers(file: &str, text: &str, buffers: &BTreeMap<PathBuf, String>) -> Self {
        let Some((mut original, package)) = package::PackageHover::load(file, text, buffers) else {
            return Self::new(file, text);
        };
        let syntax = parser::parse(text).ok().map(|output| output.file);
        let decls = syntax.as_ref().map(declarations).unwrap_or_default();
        let unions = syntax
            .as_ref()
            .map(|s| unions(s, &decls))
            .unwrap_or_default();
        original.source = text.into();
        original.decls = decls.clone();
        Self {
            original,
            blanked: None,
            syntax,
            decls,
            unions,
            module: module_path(Path::new(file)),
            inspections: BTreeMap::new(),
            package: Some(package),
        }
    }

    /// The check `inspect` runs against: the document, or the document without its flaws.
    pub fn inspectable(&self) -> &Checked {
        self.blanked.as_ref().unwrap_or(&self.original)
    }

    fn inspect_named(&self, name: &str) -> Option<&Json> {
        if let Some(package) = &self.package {
            return package.inspect(name);
        }
        let checked = self.inspectable();
        checked.module.as_ref()?;
        Some(self.inspections.get(name)?.get_or_init(|| {
            let mut json = inspect(checked, name);
            if json["found"] == true
                && json["kind"] == "function"
                && let Some(value) = value_of_function(checked, name)
            {
                json["value"] = value;
            }
            json
        }))
    }
}

fn inspection_cache(checked: &Checked, decls: &[Decl]) -> BTreeMap<String, OnceLock<Json>> {
    let mut inspections: BTreeMap<_, _> = decls
        .iter()
        .map(|decl| (decl.name.clone(), OnceLock::new()))
        .collect();
    if let Some(module) = &checked.module {
        let file = module.checked();
        let names = file
            .aggregates
            .iter()
            .map(|aggregate| &aggregate.name)
            .chain(file.functions.iter().map(|function| &function.name))
            .chain(module.aliases().iter().map(|(name, _)| name))
            .chain(module.constants().iter().map(|(name, _)| name));
        for name in names {
            inspections.entry(name.clone()).or_default();
        }
    }
    inspections
}

fn module_path(file: &Path) -> String {
    let stem = || {
        file.file_stem()
            .map_or_else(|| "main".to_owned(), |s| s.to_string_lossy().into_owned())
    };
    let Some(root) = package_root(file) else {
        return stem();
    };
    let name = ::package::Package::open(&root).map_or_else(
        |_| {
            root.file_name()
                .map_or_else(stem, |n| n.to_string_lossy().into_owned())
        },
        |p| p.name().to_owned(),
    );
    let below = file
        .parent()
        .and_then(|dir| dir.strip_prefix(&root).ok())
        .into_iter()
        .flat_map(Path::components)
        .map(|c| c.as_os_str().to_string_lossy().into_owned());
    std::iter::once(name)
        .chain(below)
        .collect::<Vec<_>>()
        .join(".")
}

impl HoverState {
    /// The checker names a document checked on its own `main`; the hover names the module it is.
    fn home(&self, container: Option<String>) -> String {
        match container.as_deref() {
            None | Some("main") => self.module.clone(),
            Some(c) => c
                .strip_prefix("main.")
                .map_or_else(|| c.to_owned(), |rest| format!("{}.{rest}", self.module)),
        }
    }
}

/// The identifier containing byte `offset` (or ending at it).
pub fn word_at(text: &str, offset: usize) -> Option<(usize, usize)> {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let offset = offset.min(text.len());
    if !text.is_char_boundary(offset) {
        return None;
    }
    let start = text[..offset]
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_word(*c))
        .last()
        .map_or(offset, |(i, _)| i);
    let end = offset
        + text[offset..]
            .char_indices()
            .take_while(|(_, c)| is_word(*c))
            .last()
            .map_or(0, |(i, c)| i + c.len_utf8());
    let word = &text[start..end];
    (!word.is_empty() && !word.starts_with(|c: char| c.is_ascii_digit())).then_some((start, end))
}

fn in_comment(syntax: &SourceFile, offset: usize) -> bool {
    syntax.comments.iter().any(|c| {
        let span = syntax.span_table.get(c.span_id);
        span.start() <= offset && offset <= span.end()
    })
}

fn in_string(syntax: &SourceFile, offset: usize) -> bool {
    syntax.node_at_offset(offset).is_some_and(|found| {
        std::iter::once(found.node).chain(found.ancestors).any(|node| {
            matches!(node.kind, SyntaxNodeKind::Expression(e) if matches!(e.value(), Expr::Literal(LiteralKind::String, _)))
                && node.span.start() < offset
                && offset < node.span.end()
        })
    })
}

pub fn hover(state: &HoverState, text: &str, index: &LineIndex, offset: usize) -> Option<Hover> {
    if state
        .syntax
        .as_ref()
        .is_some_and(|s| in_comment(s, offset) || in_string(s, offset))
    {
        return None;
    }
    // A `#todo` hole: the type it stands for and what is known there.
    if let Some(hole) = state
        .original
        .holes
        .iter()
        .find(|h| h.span.byte_start <= offset && offset <= h.span.byte_end)
    {
        return Some(markup(
            hole_markdown(hole),
            index.range(text, hole.span.byte_start, hole.span.byte_end),
        ));
    }
    let word = word_at(text, offset);
    let marker = state
        .syntax
        .as_ref()
        .and_then(|syntax| marker_at(syntax, offset).or_else(|| marker_at(syntax, word?.0)));
    if let Some((marker, span)) = marker
        && let Some(body) = marker_markdown(marker, span.extract(text))
    {
        return Some(markup(body, index.range(text, span.start(), span.end())));
    }
    let (start, end) = word?;
    let written = &text[start..end];
    let range = index.range(text, start, end);
    if written == "when"
        && let Some(body) = choice_markdown(state, start)
    {
        return Some(markup(body, range));
    }
    // A package's name is no local's, so a path is read before any local could capture it.
    if let Some(package) = &state.package
        && let Some(syntax) = &state.syntax
        && let Some(path) = crate::paths::written_path(syntax, offset)
        && let Some(card) = package.path_card(&path)
    {
        return Some(markup(card.markdown(), range));
    }
    if let Some(body) = local_binding(state, written, offset) {
        return Some(markup(body, range));
    }
    let at_variant = state.unions.iter().find_map(|u| {
        u.variants
            .iter()
            .find(|v| v.name_start <= offset && offset <= v.name_end)
            .map(|v| (u, v))
    });
    if let Some((union, variant)) = at_variant {
        return Some(markup(
            variant_card(state, union, variant).markdown(),
            range,
        ));
    }
    if let Some((ty, member)) = method_declared_at(state, offset) {
        return Some(markup(method_card(state, ty, member).markdown(), range));
    }
    if let Some(qualifier) = state.syntax.as_ref().and_then(|s| after_dot(s, start)) {
        let qualified_variant = state
            .unions
            .iter()
            .filter(|u| Some(u.name.as_str()) == qualifier)
            .find_map(|u| {
                u.variants
                    .iter()
                    .find(|v| v.name == written)
                    .map(|v| (u, v))
            });
        if let Some((union, variant)) = qualified_variant {
            return Some(markup(
                variant_card(state, union, variant).markdown(),
                range,
            ));
        }
        if let Some((ty, member)) = method_named(state, written, owning_type(state, offset)) {
            return Some(markup(method_card(state, ty, member).markdown(), range));
        }
    }
    let word = match written {
        "Self" => owning_type(state, offset)?,
        word => word,
    };
    if let Some(card) = named(state, text, word, offset) {
        return Some(markup(card.markdown(), range));
    }
    if let Some((ty, member)) = method_named(state, word, owning_type(state, offset)) {
        return Some(markup(method_card(state, ty, member).markdown(), range));
    }
    let (union, variant) = state
        .unions
        .iter()
        .find_map(|u| u.variants.iter().find(|v| v.name == word).map(|v| (u, v)))?;
    Some(markup(
        variant_card(state, union, variant).markdown(),
        range,
    ))
}

/// A top-level type, alias, constant or function named `word`: the checker's view when the
/// document checks, else the declaration as written.
fn named(state: &HoverState, text: &str, word: &str, offset: usize) -> Option<Card> {
    let docs = state
        .decls
        .iter()
        .find(|d| d.name == word)
        .and_then(|d| doc_comment(state.syntax.as_ref()?, d.start));
    let union = state.unions.iter().find(|u| u.name == word);
    let mut card = None;
    if let Some(json) = state.inspect_named(word) {
        if json["found"] == true {
            let mut checked = inspect_card(json);
            let inside = state
                .decls
                .iter()
                .any(|d| d.name == word && d.start <= offset && offset <= d.end);
            if let Some(flaw) = flaw_in_declaration(state, offset).filter(|_| inside) {
                checked
                    .notes
                    .push(format!("This declaration has a flaw (`{flaw}`)."));
            }
            if let Some(union) = union.filter(|_| json["kind"] == "type") {
                checked.definition = union.definition(text);
            } else if json["shape"] == "record"
                && json["fields"]
                    .as_array()
                    .is_some_and(|fields| fields.is_empty())
                && let Some(definition) = written_type(&state.written(text), word)
            {
                checked.definition = definition;
            }
            card = Some(checked);
        }
    }
    let mut card = card
        .or_else(|| declared(&state.written(text), word))
        .or_else(|| state.package.as_ref()?.declared(word))?;
    card.container = Some(state.home(card.container.take()));
    let imported = || state.package.as_ref()?.declared(word)?.docs;
    card.docs = docs.or(card.docs.take()).or_else(imported);
    Some(card)
}

/// The checked name of the function or method whose declaration contains `offset`.
fn enclosing_function(state: &HoverState, offset: usize) -> Option<&str> {
    let inside = |start: usize, end: usize| start <= offset && offset <= end;
    let functions = state
        .decls
        .iter()
        .filter(|d| d.kind == "function" && inside(d.start, d.end))
        .map(|d| (d.end - d.start, d.name.as_str()));
    let methods = methods(state)
        .map(|(_, m)| m)
        .filter(|m| inside(m.start, m.end))
        .map(|m| (m.end - m.start, m.name.as_str()));
    functions
        .chain(methods)
        .min_by_key(|(size, _)| *size)
        .map(|(_, name)| name)
}

/// The choice written at `start` (its `when`) as the compiler lowers it: a branch or a select,
/// and how many of the values in range take its own arm.
fn choice_markdown(state: &HoverState, start: usize) -> Option<String> {
    let json = state.inspect_named(enclosing_function(state, start)?)?;
    let choice = json["overloads"]
        .as_array()?
        .iter()
        .flat_map(|o| o["body"]["choices"].as_array().into_iter().flatten())
        .find(|c| c["span"]["byte_start"].as_u64() == Some(start as u64))?;
    let mut lines = vec![match choice["branch"] == true {
        true => "**branch**: each arm runs only when it is taken (LLVM may still choose between cheap arms without a jump).".to_owned(),
        false => "**select**: both arms are computed and one is kept, with no jump.".to_owned(),
    }];
    if let Some(share) = choice["first_arm"].as_f64() {
        lines.push(format!(
            "Taken for {} of the values in range, each counted once; not how often it runs.",
            percent(share)
        ));
    }
    Some(lines.join("\n\n"))
}

fn percent(share: f64) -> String {
    let percent = share * 100.0;
    match (percent - percent.round()).abs() < 0.05 {
        true => format!("{percent:.0}%"),
        false => format!("{percent:.1}%"),
    }
}

/// How many of the choices of `overloads` the compiler lowers to branches, and how many to selects.
fn choice_note(overloads: &[&Json]) -> Option<String> {
    let choices: Vec<&Json> = overloads
        .iter()
        .flat_map(|o| o["body"]["choices"].as_array().into_iter().flatten())
        .collect();
    let branches = choices.iter().filter(|c| c["branch"] == true).count();
    let selects = choices.len() - branches;
    let count =
        |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    let mut parts = Vec::new();
    if branches > 0 {
        parts.push(count(branches, "branch", "branches"));
    }
    if selects > 0 {
        parts.push(count(selects, "select", "selects"));
    }
    (!parts.is_empty()).then(|| format!("{} as compiled", parts.join(", ")))
}

/// The type whose declaration (a `has` block's methods included) contains `offset`.
fn owning_type(state: &HoverState, offset: usize) -> Option<&str> {
    state
        .decls
        .iter()
        .filter(|d| d.kind == "type" && d.start <= offset && offset <= d.end)
        .min_by_key(|d| d.end - d.start)
        .map(|d| d.name.as_str())
}

fn methods(state: &HoverState) -> impl Iterator<Item = (&str, &Member)> {
    state
        .decls
        .iter()
        .filter(|d| d.kind == "type")
        .flat_map(|d| d.members.iter().map(move |m| (d.name.as_str(), m)))
}

fn short_name(member: &Member) -> &str {
    member
        .name
        .rsplit_once('.')
        .map_or(member.name.as_str(), |(_, short)| short)
}

/// The method whose own name, where it is declared, is at `offset`.
fn method_declared_at(state: &HoverState, offset: usize) -> Option<(&str, &Member)> {
    methods(state).find(|(_, method)| method.at.0 <= offset && offset <= method.at.1)
}

/// A method called `word`, preferring one of the type the cursor is inside.
fn method_named<'a>(
    state: &'a HoverState,
    word: &str,
    owner: Option<&str>,
) -> Option<(&'a str, &'a Member)> {
    let mut candidates = methods(state)
        .filter(|(_, m)| short_name(m) == word)
        .peekable();
    let first = *candidates.peek()?;
    Some(
        candidates
            .find(|(ty, _)| Some(*ty) == owner)
            .unwrap_or(first),
    )
}

/// A method, the way rust-analyzer shows one: its type above it and its signature.
fn method_card(state: &HoverState, ty: &str, member: &Member) -> Card {
    let checked = state
        .inspect_named(&member.name)
        .filter(|json| json["found"] == true && json["kind"] == "function");
    let mut card = checked.map_or_else(
        || {
            let params: Vec<String> = member.params.iter().map(written_param).collect();
            let mut card = Card::new(signature(
                short_name(member),
                &params,
                written_result(&member.binder, &member.result).as_deref(),
                member.contract.as_deref(),
                &member.alternatives,
            ));
            card.container = Some(format!("main.{ty}"));
            card
        },
        |json| function_card(json),
    );
    card.container = Some(state.home(card.container.take()));
    card.docs = state
        .syntax
        .as_ref()
        .and_then(|syntax| doc_comment(syntax, member.start));
    card
}

fn written_result(binder: &Option<String>, result: &Option<String>) -> Option<String> {
    match (binder, result) {
        (Some(binder), Some(result)) => Some(format!("{binder} {result}")),
        (_, result) => result.clone(),
    }
}

/// One file's text with what hover reads from it to show a declaration as written.
struct Written<'a> {
    text: &'a str,
    syntax: Option<&'a SourceFile>,
    decls: &'a [Decl],
    unions: &'a [Union],
}

impl HoverState {
    fn written<'a>(&'a self, text: &'a str) -> Written<'a> {
        Written {
            text,
            syntax: self.syntax.as_ref(),
            decls: &self.decls,
            unions: &self.unions,
        }
    }
}

/// A type as written: its `is` declaration, or fields/required methods from a `has` block.
fn written_type(source: &Written<'_>, name: &str) -> Option<String> {
    let text = source.text;
    if let Some(union) = source.unions.iter().find(|u| u.name == name) {
        return Some(union.definition(text));
    }
    let syntax = source.syntax?;
    let mut has_form = None;
    for item in &syntax.items {
        let Item::Type(declaration) = &item.value else {
            continue;
        };
        if declaration.name.value != name {
            continue;
        }
        let span = syntax.span_table.get(item.span_id);
        let start = source
            .decls
            .iter()
            .find(|d| d.kind == "type" && d.name == name && d.end == span.end())
            .map_or(span.start(), |d| d.start);
        let TypeBody::Has(members) = &declaration.body.value else {
            return text.get(start..span.end()).map(|t| t.trim_end().to_owned());
        };
        if has_form.is_some() {
            continue;
        }
        let name_end = syntax.span_table.get(declaration.name.span_id).end();
        let header_end = members
            .iter()
            .filter(|member| matches!(member.value, TypeMember::Binding(_)))
            .map(|member| member.span_id)
            .chain(syntax.comments.iter().map(|comment| comment.span_id))
            .map(|id| syntax.span_table.get(id).start())
            .filter(|&start| start >= name_end)
            .fold(span.end(), usize::min);
        let mut form = text[start..header_end].trim_end().to_owned();
        let declaration = source
            .decls
            .iter()
            .find(|d| d.kind == "type" && d.name == name && d.end == span.end());
        let mut fields = Vec::new();
        let mut methods = Vec::new();
        for member in members {
            let TypeMember::Binding(binding) = &member.value else {
                continue;
            };
            let member_span = syntax.span_table.get(member.span_id);
            if binding.parameters.is_none() {
                let field = member_span.extract(text);
                fields.push(field.split_whitespace().collect::<Vec<_>>().join(" "));
                continue;
            }
            if binding.value.is_some() {
                continue;
            }
            let Some(method) = declaration.and_then(|d| {
                d.members
                    .iter()
                    .find(|m| m.start == member_span.start() && m.end == member_span.end())
            }) else {
                continue;
            };
            let params: Vec<String> = method.params.iter().map(written_param).collect();
            methods.push(signature(
                short_name(method),
                &params,
                written_result(&method.binder, &method.result).as_deref(),
                method.contract.as_deref(),
                &method.alternatives,
            ));
        }
        if fields.is_empty() {
            for method in methods.into_iter().take(5) {
                form.push_str("\n    ");
                form.push_str(&method);
            }
        } else {
            for field in fields {
                form.push_str("\n    ");
                form.push_str(&field);
            }
        }
        has_form = Some(form);
    }
    has_form
}

/// What each `#marker` means, written like a Rust doc comment: one Markdown file per marker,
/// whose examples `tests/marker_docs.rs` checks.
pub const MARKERS: [(&str, &str); 6] = [
    ("entry", include_str!("markers/entry.md")),
    ("infix", include_str!("markers/infix.md")),
    ("inline", include_str!("markers/inline.md")),
    ("unchecked", include_str!("markers/unchecked.md")),
    ("unrestricted", include_str!("markers/unrestricted.md")),
    ("wrap", include_str!("markers/wrap.md")),
];

/// The marker written at `offset`: its name, and where it is, `#` and argument included.
fn marker_at(syntax: &SourceFile, offset: usize) -> Option<(&'static str, Span)> {
    let found = syntax.node_at_offset(offset)?;
    std::iter::once(found.node)
        .chain(found.ancestors)
        .find_map(|node| {
            let marker = match node.kind {
                SyntaxNodeKind::Item(item) => match item.value {
                    Item::Entry => "entry",
                    Item::Unchecked => "unchecked",
                    Item::Unrestricted => "unrestricted",
                    Item::Wrap => "wrap",
                    _ => return None,
                },
                SyntaxNodeKind::FieldAttribute(attribute) => match attribute.value {
                    FieldAttribute::Infix { .. } => "infix",
                    FieldAttribute::Inline { .. } => "inline",
                    FieldAttribute::Unchecked { .. } => "unchecked",
                },
                _ => return None,
            };
            Some((marker, node.span))
        })
}

fn marker_markdown(marker: &str, written: &str) -> Option<String> {
    let (_, docs) = MARKERS.iter().find(|(name, _)| *name == marker)?;
    let mut card = Card::new(written.to_owned());
    card.docs = Some((*docs).to_owned());
    Some(card.markdown())
}

/// `None` when the name at byte `start` follows no dot; else the last name of what is before
/// the dot, `Maybe` for `core.Maybe(Point).None`, when it is written with one.
fn after_dot(syntax: &SourceFile, start: usize) -> Option<Option<&str>> {
    let found = syntax.node_at_offset(start)?;
    let begins = |name: &Name| syntax.span_table.get(name.span_id).start() == start;
    found
        .ancestors
        .iter()
        .rev()
        .take(2)
        .find_map(|node| match node.kind {
            SyntaxNodeKind::Expression(expression) => match &expression.value {
                Expr::Member { base, name } if begins(name) => Some(head_name(base)),
                Expr::Case { name, .. } => {
                    (syntax.span_table.get(name.span_id).start() == start).then_some(None)
                }
                _ => None,
            },
            SyntaxNodeKind::VariantPattern(pattern) if begins(&pattern.constructor) => {
                match &pattern.qualifier {
                    Some(qualifier) => Some(head_name(qualifier)),
                    None => pattern.dot.map(|_| None),
                }
            }
            _ => None,
        })
}

fn head_name(expression: &Expression) -> Option<&str> {
    match &expression.value {
        Expr::Name(name) => Some(name),
        Expr::Member { name, .. } => Some(&name.value),
        Expr::Call { callee, .. } => head_name(callee),
        _ => None,
    }
}

/// A variant, the way rust-analyzer shows one: its union above it, the variant as written, and
/// its share of the union's registers when the checker has laid the union out.
fn variant_card(state: &HoverState, union: &Union, variant: &Variant) -> Card {
    let mut card = Card::new(variant.written.clone());
    card.container = Some(state.home(Some(format!("main.{}", union.name))));
    if let Some(json) = state.inspect_named(&union.name) {
        let qualified = format!("{}.{}", union.name, variant.name);
        let sum = &json["layout"]["registers"]["sum"];
        if let Some(member) = sum["members"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|m| m["name"] == qualified.as_str())
        {
            let mut note = format!(
                "payload registers = {}, padding = {}, tag registers = {}",
                member["payload_registers"], member["padding"], sum["tag_registers"]
            );
            if let Some(value) = member["niche_value"].as_i64() {
                note.push_str(&format!(
                    ", niche = {value} in register {}",
                    sum["niche_register"]
                ));
            }
            card.notes.push(note);
        }
    }
    card
}

fn flaw_in_declaration(state: &HoverState, offset: usize) -> Option<String> {
    state.original.flaws.iter().find_map(|f| {
        let span = f.span.as_ref()?;
        (span.byte_start <= offset && offset <= span.byte_end).then(|| f.code.clone())
    })
}

fn markup(value: String, range: lsp_types::Range) -> Hover {
    Hover {
        contents: HoverContents::Markup(MarkupContent {
            kind: MarkupKind::Markdown,
            value,
        }),
        range: Some(range),
    }
}

/// A hover laid out the way rust-analyzer lays one out: the module, the definition as source,
/// then sections of facts and the doc comment, each under a rule.
#[derive(Default)]
struct Card {
    container: Option<String>,
    definition: String,
    notes: Vec<String>,
    docs: Option<String>,
}

impl Card {
    fn new(definition: String) -> Self {
        Self {
            definition,
            ..Self::default()
        }
    }

    fn markdown(&self) -> String {
        let mut head = String::new();
        if let Some(container) = self.container.as_deref().filter(|c| !c.is_empty()) {
            head.push_str(&gin_block(container));
            head.push_str("\n\n");
        }
        head.push_str(&gin_block(&self.definition));
        let sections = std::iter::once(head)
            .chain(self.notes.iter().filter(|n| !n.is_empty()).cloned())
            .chain(self.docs.clone());
        sections.collect::<Vec<_>>().join("\n\n---\n\n")
    }
}

fn gin_block(code: &str) -> String {
    format!("```gin\n{code}\n```")
}

/// The `---` doc comment directly above the declaration that starts at byte `start`.
fn doc_comment(syntax: &SourceFile, start: usize) -> Option<String> {
    let text = &syntax.text;
    let before = syntax
        .comments
        .partition_point(|comment| syntax.span_table.get(comment.span_id).start() < start);
    let mut lines = Vec::new();
    let mut below = start;
    for comment in syntax.comments[..before].iter().rev() {
        let span = syntax.span_table.get(comment.span_id);
        let between = &text[span.end()..below];
        let line_start = text[..span.start()].rfind('\n').map_or(0, |at| at + 1);
        if comment.value != CommentKind::Documentation
            || !between.trim().is_empty()
            || between.matches('\n').count() != 1
            || !text[line_start..span.start()].trim().is_empty()
        {
            break;
        }
        let line = span.extract(text).trim_end();
        let line = line.strip_prefix("---").unwrap_or(line);
        // A rule, `----`, ends the doc.
        if line.starts_with('-') {
            break;
        }
        lines.push(line.strip_prefix(' ').unwrap_or(line));
        below = span.start();
    }
    lines.reverse();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// The annotation a checker type is written with: a range takes `in`, anything else is a name.
fn annotation(ty: &str) -> String {
    let range = ty.starts_with(|c: char| c.is_ascii_digit() || c == '-') && ty.contains(" to ");
    if range {
        format!("in {ty}")
    } else {
        ty.to_owned()
    }
}

fn written_param(p: &ParamInfo) -> String {
    let convention = p
        .convention
        .as_deref()
        .map(|c| format!("{c} "))
        .unwrap_or_default();
    match &p.ty {
        Some(ty) => format!("{convention}{} {ty}", p.name),
        None => format!("{convention}{}", p.name),
    }
}

fn signature(
    name: &str,
    params: &[String],
    result: Option<&str>,
    contract: Option<&str>,
    alternatives: &[String],
) -> String {
    let mut out = format!("{name}({})", params.join(", "));
    if let Some(result) = result {
        out.push_str(&format!(" {result}"));
    }
    for alternative in alternatives {
        out.push_str(&format!(
            " or {}",
            alternative.trim_start_matches("or ").trim()
        ));
    }
    if let Some(contract) = contract {
        out.push_str(&format!(" {contract}"));
    }
    out
}

/// The innermost function or method around `offset`: its name, parameters and locals.
pub(crate) type Scope<'a> = (&'a str, &'a [ParamInfo], &'a [(usize, LocalInfo)]);

pub(crate) fn enclosing_scope(decls: &[Decl], offset: usize) -> Option<Scope<'_>> {
    decls
        .iter()
        .flat_map(|d| {
            d.members
                .iter()
                .map(|m| (m.start, m.end, &m.name, &m.params, &m.locals))
                .chain(std::iter::once((
                    d.start, d.end, &d.name, &d.params, &d.locals,
                )))
        })
        .filter(|(start, end, ..)| *start <= offset && offset <= *end)
        .min_by_key(|(start, end, ..)| end - start)
        .map(|(_, _, owner, params, locals)| (owner.as_str(), &params[..], &locals[..]))
}

/// The local named `word` that is bound before `offset`, the latest first.
pub(crate) fn local_before<'a>(
    locals: &'a [(usize, LocalInfo)],
    word: &str,
    offset: usize,
) -> Option<&'a LocalInfo> {
    locals
        .iter()
        .rev()
        .find(|(end, l)| l.name == word && *end < offset)
        .map(|(_, l)| l)
}

/// A parameter, or a local whose statement ended before `offset`, as written.
fn local_binding(state: &HoverState, word: &str, offset: usize) -> Option<String> {
    let (owner, params, locals) = enclosing_scope(&state.decls, offset)?;
    if let Some(p) = params.iter().find(|p| p.name == word) {
        let receiver = owner
            .rsplit_once('.')
            .map(|(ty, _)| ty)
            .filter(|_| p.name == "self" && p.ty.is_none());
        if let Some(ty) = receiver {
            return Some(Card::new(format!("self {ty}")).markdown());
        }
        return Some(Card::new(written_param(p)).markdown());
    }
    local_before(locals, word, offset).map(|l| {
        Card::new(
            l.ty.as_ref()
                .map_or_else(|| l.name.clone(), |ty| format!("{} {ty}", l.name)),
        )
        .markdown()
    })
}

/// A top-level declaration, as written.
fn declared(source: &Written<'_>, word: &str) -> Option<Card> {
    let decl = source.decls.iter().find(|d| d.name == word)?;
    let definition = match decl.kind {
        "function" => {
            let params: Vec<String> = decl.params.iter().map(written_param).collect();
            signature(
                &decl.name,
                &params,
                written_result(&decl.binder, &decl.result).as_deref(),
                decl.contract.as_deref(),
                &decl.alternatives,
            )
        }
        "type" => written_type(source, word).unwrap_or_else(|| decl.name.clone()),
        _ => source
            .syntax
            .and_then(|syntax| written_constant(syntax, word))
            .unwrap_or_else(|| decl.name.clone()),
    };
    Some(Card::new(definition))
}

/// `limit in 0 to 9: 5`, or only `limit in 0 to 9` when the value takes several lines.
fn written_constant(syntax: &SourceFile, name: &str) -> Option<String> {
    let (binding, span) = syntax.items.iter().find_map(|item| match &item.value {
        Item::Binding(binding) if binding.name.value == name => {
            Some((binding, syntax.span_table.get(item.span_id)))
        }
        _ => None,
    })?;
    let whole = span.extract(&syntax.text).trim_end();
    if !whole.contains('\n') {
        return Some(whole.to_owned());
    }
    let header = binding
        .annotation
        .as_ref()
        .map_or(binding.name.span_id, |annotation| annotation.span_id);
    let end = syntax.span_table.get(header).end();
    Some(syntax.text[span.start()..end].to_owned())
}

fn hole_markdown(hole: &HoleInfo) -> String {
    let mut out = String::from("**`#todo` hole**");
    match &hole.expected {
        Some(expected) => out.push_str(&format!(" in `{}`: expected `{expected}`", hole.construct)),
        None => out.push_str(&format!(
            " in `{}`: {}",
            hole.construct,
            hole.expected_reason.unwrap_or("expected type unknown")
        )),
    }
    if !hole.facts.is_empty() {
        out.push_str("\n\nKnown here:\n");
        for fact in &hole.facts {
            out.push_str(&format!("- `{fact}`\n"));
        }
    }
    out
}

fn str_of<'a>(value: &'a Json, key: &str) -> &'a str {
    value[key].as_str().unwrap_or("")
}

fn bytes(value: &Json) -> Option<String> {
    (value["available"] == true).then(|| value["value"].to_string())
}

/// `size = 4, align = 2, registers = 2 of 16`: the parts that are known.
fn layout_note(layout: &Json) -> String {
    let mut parts = Vec::new();
    match (bytes(&layout["size"]), bytes(&layout["alignment"])) {
        (None, None) => {
            if let Some(detail) = layout["size"]["reason"]["detail"].as_str() {
                parts.push(format!("size unavailable ({detail})"));
            }
        }
        (size, alignment) => {
            parts.extend(size.map(|s| format!("size = {s}")));
            parts.extend(alignment.map(|a| format!("align = {a}")));
        }
    }
    if layout["registers"]["available"] == true {
        parts.push(format!(
            "registers = {} of {}",
            layout["registers"]["registers"], layout["registers"]["limit"]
        ));
    }
    parts.join(", ")
}

/// `inspect`'s JSON as a hover. Missing pieces are skipped, never guessed.
fn inspect_card(json: &Json) -> Card {
    match json["kind"].as_str() {
        Some("type") => type_card(json),
        Some("function") => function_card(json),
        Some("constant") => {
            let value = json["value"]["value"]
                .as_str()
                .map_or_else(|| json["value"]["value"].to_string(), str::to_owned);
            let mut card = Card::new(format!("{} := {value}", str_of(json, "name")));
            card.notes.push(format!("type = {}", str_of(json, "type")));
            card.container = json["defined_in"].as_str().map(str::to_owned);
            card
        }
        Some("alias") => {
            let mut card = Card::new(format!(
                "{} is {}",
                str_of(json, "name"),
                str_of(json, "target")
            ));
            card.notes.push(layout_note(&json["target_layout"]));
            card.container = json["defined_in"].as_str().map(str::to_owned);
            card
        }
        other => Card::new(format!(
            "{} -- {}",
            str_of(json, "name"),
            other.unwrap_or("unknown kind")
        )),
    }
}

fn type_card(json: &Json) -> Card {
    let mut out = String::new();
    if json["linearity"] == "unrestricted" {
        out.push_str("#unrestricted\n");
    }
    if json["domain"]["wraps"] == true {
        out.push_str("#wrap\n");
    }
    out.push_str(str_of(json, "name"));
    let parameters: Vec<&str> = json["parameters"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|p| str_of(p, "name"))
        .collect();
    if !parameters.is_empty() {
        out.push_str(&format!("({})", parameters.join(", ")));
    }
    match json["shape"].as_str() {
        Some("domain") => {
            let bounds = &json["domain"]["bounds"];
            out.push_str(&format!(
                " is in {} to {}",
                bounds["lower"].as_str().unwrap_or("?"),
                bounds["upper"].as_str().unwrap_or("?")
            ));
            for claim in json["domain"]["claims"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Json::as_str)
            {
                out.push_str(&format!(" and {claim}"));
            }
        }
        Some("sum") => {
            let variants: Vec<String> = json["variants"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|v| {
                    let payload: Vec<String> = v["payload"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|p| match str_of(p, "name") {
                            "" => annotation(str_of(p, "type")),
                            name => format!("{name} {}", annotation(str_of(p, "type"))),
                        })
                        .collect();
                    if payload.is_empty() {
                        str_of(v, "name").to_owned()
                    } else {
                        format!("{}({})", str_of(v, "name"), payload.join(", "))
                    }
                })
                .collect();
            out.push_str(" is ");
            out.push_str(&variants.join("\n    or "));
        }
        _ => {
            out.push_str(" has");
            let offsets = json["layout"]["field_offsets"]["fields"].as_array();
            let fields: Vec<(String, Option<String>)> = json["fields"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
                .map(|(i, f)| {
                    let at = offsets.and_then(|o| o.get(i)).map(|o| {
                        format!(
                            "-- size = {}, align = {}, offset = {}",
                            o["size"], o["alignment"], o["offset"]
                        )
                    });
                    (
                        format!("{} {}", str_of(f, "name"), annotation(str_of(f, "type"))),
                        at,
                    )
                })
                .collect();
            let width = fields.iter().map(|(f, _)| f.len()).max().unwrap_or(0);
            for (field, at) in fields {
                match at {
                    Some(at) => out.push_str(&format!("\n    {field:width$}  {at}")),
                    None => out.push_str(&format!("\n    {field}")),
                }
            }
        }
    }
    let mut card = Card::new(out);
    card.container = json["origin"].as_str().map(str::to_owned);
    card.notes.push(layout_note(&json["layout"]));
    card
}

fn function_card(json: &Json) -> Card {
    let (owner, short) = str_of(json, "name")
        .rsplit_once('.')
        .map_or((None, str_of(json, "name")), |(owner, short)| {
            (Some(owner), short)
        });
    let overloads: Vec<&Json> = json["overloads"].as_array().into_iter().flatten().collect();
    let signatures: Vec<String> = overloads
        .iter()
        .map(|o| {
            let params: Vec<String> = o["parameters"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|p| {
                    if p["name"] == "self" && p["written"].is_null() {
                        return "self".to_owned();
                    }
                    let ty = p["written"]
                        .as_str()
                        .map_or_else(|| annotation(str_of(p, "type")), str::to_owned);
                    let convention = p["convention"]
                        .as_str()
                        .map(|c| format!("{c} "))
                        .unwrap_or_default();
                    match p["name"].as_str() {
                        Some(name) => format!("{convention}{name} {ty}"),
                        None => format!("{convention}{ty}"),
                    }
                })
                .collect();
            let written = o["result"]["written"]
                .as_str()
                .map_or_else(|| annotation(str_of(&o["result"], "type")), str::to_owned);
            let result = o["result"]["binder"]
                .as_str()
                .map_or_else(|| written.clone(), |binder| format!("{binder} {written}"));
            let alternatives: Vec<String> = o["result_alternatives"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Json::as_str)
                .map(str::to_owned)
                .collect();
            let private = if o["private"] == true { "private " } else { "" };
            format!(
                "{private}{}",
                signature(
                    short,
                    &params,
                    Some(&result),
                    o["claims"].as_str(),
                    &alternatives
                )
            )
        })
        .collect();
    let mut card = Card::new(signatures.join("\n"));
    let home = overloads.first().and_then(|o| o["defined_in"].as_str());
    card.container = match (home, owner) {
        (Some(home), Some(owner)) => Some(format!("{home}.{owner}")),
        (home, owner) => home.or(owner).map(str::to_owned),
    };
    card.notes.extend(choice_note(&overloads));
    let value = &json["value"];
    if value["known"] == true {
        card.notes
            .push(format!("value = {}", str_of(value, "display")));
    }
    card
}
