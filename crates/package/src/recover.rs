//! Blank-and-retry recovery over one module's files. A failure is located in a file and span;
//! the top-level declaration holding it is blanked (newlines kept, so byte offsets hold) and the
//! module is checked again, until it checks, the failure cannot be located, or the removal limit
//! is reached. Every failure on the way is kept, with the declarations set aside before it.

use ast::{Item, SourceFile};
use std::borrow::Cow;
use typecheck::{CheckedSourceModule, Limits, SourceCheckFailure, check_module_files_diagnostic};

/// The most declarations one module may have set aside.
pub const REMOVALS_MODULE_MAX: usize = 32;
/// The most declarations set aside across one package.
pub const REMOVALS_PACKAGE_MAX: usize = 256;

/// A declaration set aside, qualified by the module it was in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removal {
    pub module: String,
    pub name: String,
}

impl Removal {
    pub fn qualified(&self) -> String {
        format!("{}.{}", self.module, self.name)
    }
}

/// A top-level declaration by name and byte range, its leading markers included.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeclRange {
    pub name: String,
    pub start: usize,
    pub end: usize,
}

/// A failure found while checking, with the declarations set aside before it surfaced.
#[derive(Debug)]
pub struct Recovered {
    /// Index into the module's files, when the failure is located in one.
    pub file: Option<usize>,
    pub failure: SourceCheckFailure,
    /// Declarations set aside before this failure: it may be a knock-on of theirs.
    pub knock_on_of: Vec<Removal>,
}

/// What checking a module with recovery produced.
#[derive(Debug)]
pub struct ModuleRecovery {
    /// Present when the module checked, with whatever was set aside left out.
    pub checked: Option<CheckedSourceModule>,
    pub failures: Vec<Recovered>,
    pub removed: Vec<Removal>,
    /// Why the module did not check, when it did not.
    pub stopped: Option<String>,
    /// The files as last checked, when something was set aside from them.
    pub blanked: Option<Vec<SourceFile>>,
}

/// Check the module `name` made of `files`, setting aside failing declarations as described in
/// the module documentation. `base` lists declarations set aside in the modules this one
/// imports, so failures here can be marked as possible knock-ons of them.
pub fn check_recovering(
    name: &str,
    files: &[SourceFile],
    dependencies: &[&CheckedSourceModule],
    roots: &[&str],
    limits: Limits,
    removals_max: usize,
    base: &[Removal],
) -> ModuleRecovery {
    assert!(removals_max <= REMOVALS_PACKAGE_MAX);
    let mut parsed = Cow::Borrowed(files);
    let mut removed: Vec<Removal> = Vec::new();
    let mut failures: Vec<Recovered> = Vec::new();
    loop {
        let failure =
            match check_module_files_diagnostic(name, &parsed, dependencies, roots, limits.clone())
            {
                Ok(checked) => {
                    return ModuleRecovery {
                        checked: Some(checked),
                        failures,
                        blanked: (!removed.is_empty()).then(|| parsed.into_owned()),
                        removed,
                        stopped: None,
                    };
                }
                Err(failure) => failure,
            };
        let culprit = culprit(&parsed, &failure);
        let knock_on_of = base.iter().chain(&removed).cloned().collect();
        let file = failure.file;
        failures.push(Recovered {
            file,
            failure,
            knock_on_of,
        });
        let Some((file, decl)) = culprit else {
            return stopped(
                failures,
                removed,
                "the failure is not inside a declaration".to_owned(),
            );
        };
        if removed.len() == removals_max {
            let reason = format!("more than {removals_max} declarations would need setting aside");
            return stopped(failures, removed, reason);
        }
        removed.push(Removal {
            module: name.to_owned(),
            name: decl.name,
        });
        assert!(removed.len() <= removals_max);
        let text = blank_source_range(&parsed[file].text, decl.start, decl.end);
        match parser::parse_strict_file(&text, file as u32) {
            Ok(reparsed) => {
                let name = parsed[file].name.clone();
                parsed.to_mut()[file] = SourceFile { name, ..reparsed };
            }
            Err(_) => {
                return stopped(
                    failures,
                    removed,
                    "a file stopped parsing once a declaration was set aside".to_owned(),
                );
            }
        }
    }
}

fn stopped(failures: Vec<Recovered>, removed: Vec<Removal>, reason: String) -> ModuleRecovery {
    ModuleRecovery {
        checked: None,
        failures,
        removed,
        stopped: Some(reason),
        blanked: None,
    }
}

/// The file and top-level declaration whose range holds the failure's span.
fn culprit(files: &[SourceFile], failure: &SourceCheckFailure) -> Option<(usize, DeclRange)> {
    let file = failure.file?;
    let span = failure.span?;
    let decl = declaration_ranges(files.get(file)?)
        .into_iter()
        .find(|decl| decl.start <= span.start() && span.end() <= decl.end)?;
    Some((file, decl))
}

/// The top-level bindings, types and imports of `file`, in order. Markers that precede a
/// declaration (`#entry`, `#unrestricted`, ...) belong to its range.
pub fn declaration_ranges(file: &SourceFile) -> Vec<DeclRange> {
    let mut out = Vec::new();
    let mut marker: Option<usize> = None;
    for item in &file.items {
        let span = file.span_table.get(item.span_id);
        let (start, end) = (span.start(), span.end());
        let name = match &item.value {
            Item::Entry | Item::Unchecked | Item::Wrap | Item::Unrestricted => {
                marker.get_or_insert(start);
                continue;
            }
            Item::Binding(binding) => binding.name.value.clone(),
            Item::Type(declaration) => declaration.name.value.clone(),
            Item::Destructure(_) => {
                format!("import {}", file.text.get(start..end).unwrap_or("").trim())
            }
            Item::Expression(_) | Item::Error => {
                marker = None;
                continue;
            }
        };
        let decl_start = marker.take().unwrap_or(start);
        out.push(DeclRange {
            name,
            start: decl_start,
            end,
        });
    }
    out
}

/// Blank `start..end` with spaces, keeping every newline, so later spans keep their offsets.
pub fn blank_source_range(text: &str, start: usize, end: usize) -> String {
    assert!(start <= end);
    assert!(end <= text.len());
    assert!(text.is_char_boundary(start));
    assert!(text.is_char_boundary(end));
    let mut out = text.as_bytes().to_vec();
    for byte in &mut out[start..end] {
        if *byte != b'\n' {
            *byte = b' ';
        }
    }
    let out = String::from_utf8(out).expect("replacing UTF-8 bytes with ASCII preserves UTF-8");
    assert_eq!(out.len(), text.len());
    assert_eq!(out.matches('\n').count(), text.matches('\n').count());
    out
}
