mod support;

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

use ast::Item;
use serde_json::Value;
use syn::visit::{self, Visit};

fn is_test_file(path: &Path) -> bool {
    path.components().any(|part| {
        matches!(
            part.as_os_str().to_str(),
            Some("tests" | "benches" | "examples")
        )
    }) || path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .is_some_and(|stem| stem == "tests" || stem.ends_with("_tests"))
}

struct CoreNames<'a> {
    names: &'a BTreeSet<String>,
    path: &'a Path,
    found: Vec<String>,
}

fn only_for_tests(attributes: &[syn::Attribute]) -> bool {
    attributes.iter().any(|attribute| {
        attribute.path().is_ident("cfg")
            && attribute
                .parse_args::<syn::Path>()
                .is_ok_and(|condition| condition.is_ident("test"))
    })
}

impl<'ast> Visit<'ast> for CoreNames<'_> {
    fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
        if !only_for_tests(&module.attrs) {
            visit::visit_item_mod(self, module);
        }
    }

    fn visit_attribute(&mut self, _: &'ast syn::Attribute) {}

    fn visit_macro(&mut self, invocation: &'ast syn::Macro) {
        self.tokens(invocation.tokens.clone());
    }

    fn visit_lit_str(&mut self, literal: &'ast syn::LitStr) {
        self.check(&literal.value(), literal.span());
    }
}

impl CoreNames<'_> {
    fn tokens(&mut self, tokens: proc_macro2::TokenStream) {
        for token in tokens {
            match token {
                proc_macro2::TokenTree::Group(group) => self.tokens(group.stream()),
                proc_macro2::TokenTree::Literal(literal) => {
                    if let Ok(text) = syn::parse_str::<syn::LitStr>(&literal.to_string()) {
                        self.check(&text.value(), literal.span());
                    }
                }
                _ => {}
            }
        }
    }

    fn check(&mut self, text: &str, span: proc_macro2::Span) {
        if self.names.contains(text) || text.starts_with("core.") {
            let line = span.start().line;
            self.found
                .push(format!("{}:{line}: {text:?}", self.path.display()));
        }
    }
}

fn core_types() -> BTreeSet<String> {
    support::files("gin")
        .iter()
        .filter(|path| path.starts_with("core"))
        .flat_map(|path| parser::parse_strict(&support::read(path)).unwrap().items)
        .filter_map(|item| match item.value {
            Item::Type(declaration) => Some(declaration.name.value.to_string()),
            _ => None,
        })
        .collect()
}

fn core_names_in(path: &Path, source: &str, names: &BTreeSet<String>) -> Vec<String> {
    let mut visitor = CoreNames {
        names,
        path,
        found: Vec::new(),
    };
    visitor.visit_file(&syn::parse_file(source).unwrap());
    visitor.found
}

#[test]
fn the_compiler_knows_nothing_in_core_by_name() {
    let names = core_types();
    assert!(names.contains("Maybe"), "core's types were not read");
    let found: Vec<String> = support::files("rs")
        .iter()
        .filter(|path| path.starts_with("crates") || path.starts_with("tools"))
        .filter(|path| !is_test_file(path))
        .flat_map(|path| core_names_in(path, &support::read(path), &names))
        .collect();
    support::assert_none(
        "The compiler and its tools may not recognize a core declaration by name. Find the general \
         mechanism it needs, or write it in Gin:",
        &found,
    );
}

#[test]
fn a_core_name_is_found_in_code_and_macros_but_not_in_tests() {
    let names = BTreeSet::from(["Maybe".to_owned()]);
    let count = |source: &str| core_names_in(Path::new("a.rs"), source, &names).len();
    assert_eq!(count("fn f(n: &str) -> bool { n == \"Maybe\" }"), 1);
    assert_eq!(count("fn f(n: &str) -> bool { matches!(n, \"Maybe\") }"), 1);
    assert_eq!(count("const P: &str = \"core.maybe\";"), 1);
    assert_eq!(
        count("#[cfg(test)] mod t { const P: &str = \"Maybe\"; }"),
        0
    );
    assert_eq!(count("fn f() { g(\"Perhaps\") }"), 0);
}

#[test]
fn only_the_backend_side_links_llvm() {
    let output = Command::new(env!("CARGO"))
        .args(["metadata", "--offline", "--format-version", "1"])
        .current_dir(support::root())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata: Value = serde_json::from_slice(&output.stdout).unwrap();
    let nodes = metadata["resolve"]["nodes"].as_array().unwrap();
    let mut linked: BTreeSet<&str> = metadata["packages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|package| package["name"] == "melior")
        .map(|package| package["id"].as_str().unwrap())
        .collect();
    assert!(!linked.is_empty(), "melior is no longer the LLVM binding");
    loop {
        let before = linked.len();
        for node in nodes {
            let links = node["deps"].as_array().unwrap().iter().any(|dependency| {
                linked.contains(dependency["pkg"].as_str().unwrap())
                    && dependency["dep_kinds"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|kind| kind["kind"].is_null())
            });
            if links {
                linked.insert(node["id"].as_str().unwrap());
            }
        }
        if linked.len() == before {
            break;
        }
    }
    let members: BTreeSet<&str> = metadata["packages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|package| {
            package["source"].is_null() && linked.contains(package["id"].as_str().unwrap())
        })
        .map(|package| package["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        members,
        BTreeSet::from(["backend", "begin", "ginc", "lower"]),
        "checking and editor tools must build and start without LLVM"
    );
}

fn is_divider(line: &str) -> bool {
    line.trim_start().strip_prefix("//").is_some_and(|comment| {
        ["---", "===", "───", "***"].iter().any(|rule| {
            comment
                .trim_start_matches(['/', '!'])
                .trim()
                .starts_with(rule)
        })
    })
}

#[test]
fn no_comment_is_a_divider() {
    assert!(is_divider("    // ---- hover ----"));
    assert!(!is_divider("// a - b"));
    let found: Vec<String> = support::files("rs")
        .iter()
        .flat_map(|path| {
            support::read(path)
                .lines()
                .enumerate()
                .filter(|(_, line)| is_divider(line))
                .map(|(index, _)| format!("{}:{}", path.display(), index + 1))
                .collect::<Vec<_>>()
        })
        .collect();
    support::assert_none(
        "Divider comments: use a module or a blank line instead:",
        &found,
    );
}
