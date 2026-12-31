use super::*;
use std::path::{Path, PathBuf};

fn gin_files(directory: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            if path.file_name().is_some_and(|name| name != "target") {
                gin_files(&path, found);
            }
        } else if path.extension().is_some_and(|extension| extension == "gin") {
            found.push(path);
        }
    }
}

/// Every declaration of the repository's Gin files, a function as the only member of a trait.
fn declarations() -> Vec<TypeDeclaration> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut paths = Vec::new();
    for directory in ["core", "examples", "crates", "tools"] {
        gin_files(&root.join(directory), &mut paths);
    }
    let mut declarations = Vec::new();
    for path in paths {
        let Some(file) = std::fs::read_to_string(path)
            .ok()
            .and_then(|text| parser::parse_strict(&text).ok())
        else {
            continue;
        };
        for item in file.items {
            match item.value {
                Item::Type(declaration) => declarations.push(*declaration),
                Item::Binding(function) => declarations.push(TypeDeclaration {
                    name: Spanned::new("Holder".to_owned(), item.span_id),
                    parameters: None,
                    body: Spanned::new(
                        TypeBody::Has(vec![Spanned::new(
                            TypeMember::Binding(function),
                            item.span_id,
                        )]),
                        item.span_id,
                    ),
                }),
                _ => {}
            }
        }
    }
    declarations
}

fn without_places(declaration: &TypeDeclaration) -> String {
    let dump = format!("{declaration:?}");
    let mut parts = dump.split("SpanId(");
    let mut kept = parts.next().unwrap().to_owned();
    for part in parts {
        kept.push_str(part.split_once(')').unwrap().1);
    }
    kept
}

#[test]
fn a_declaration_read_back_is_the_one_written() {
    const DECLARATIONS_MIN: usize = 300;
    let declarations = declarations();
    assert!(
        declarations.len() >= DECLARATIONS_MIN,
        "{}",
        declarations.len()
    );
    for declaration in &declarations {
        let nodes = write(declaration, &mut |_| None);
        let file = read(&nodes, 3).unwrap();
        let Item::Type(again) = &file.items[0].value else {
            panic!("a declaration");
        };
        assert_eq!(without_places(again), without_places(declaration));
        assert_eq!(file.items[0].span_id.file(), 3);
        let whole = file.span_table.get(file.items[0].span_id);
        for (node, parent) in file.syntax_nodes().into_iter().skip(1) {
            assert!(!node.span.is_empty());
            assert!(whole.start() <= node.span.start() && node.span.end() <= whole.end());
            assert!(parent.is_some());
        }
    }
}

#[test]
fn nodes_cut_short_or_added_to_are_no_declaration() {
    let file = parser::parse_strict("Next has\n    next(self mut) in 0 to 9: return (1, 2)\n");
    let Item::Type(declaration) = &file.as_ref().unwrap().items[0].value else {
        panic!("a declaration");
    };
    let nodes = write(declaration, &mut |_| None);
    for length in 0..nodes.len() {
        assert!(read(&nodes[..length], 0).is_none(), "{length}");
    }
    let mut longer = nodes.clone();
    longer.push(Node::Bool(false));
    assert!(read(&longer, 0).is_none());
    for index in 0..nodes.len() {
        let mut damaged = nodes.clone();
        damaged[index] = Node::Absent;
        assert!(read(&damaged, 0).is_none(), "{index}");
        damaged[index] = Node::Uint(u64::MAX);
        assert!(read(&damaged, 0).is_none(), "{index}");
    }
}

#[test]
fn syntax_deeper_than_a_reader_follows_is_refused() {
    let group = |depth: usize| {
        let at = SpanId::INVALID;
        let mut value = Spanned::new(Expr::Missing, at);
        for _ in 0..depth {
            value = Spanned::new(Expr::Group(Box::new(value)), at);
        }
        let declaration = TypeDeclaration {
            name: Spanned::new("Deep".to_owned(), at),
            parameters: None,
            body: Spanned::new(TypeBody::Is(value), at),
        };
        read(&write(&declaration, &mut |_| None), 0)
    };
    assert!(group(DEPTH_MAX as usize / 2).is_some());
    assert!(group(DEPTH_MAX as usize).is_none());
}
