//! Only the parser's own tests write Gin as text. A test of a stage after it builds its tree with
//! `ast_build`, so a change of syntax changes the builder and not every test.
//!
//! `still_from_source.txt` lists the files written before that was the rule. It only gets shorter.
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

/// The stages that take a tree: none depends on the parser, so what names it is a test.
const STAGES: [&str; 4] = ["analysis", "backend", "lower", "typecheck"];
const STILL_FROM_SOURCE: &str = include_str!("still_from_source.txt");

fn parsing(directory: &Path, crates: &Path, found: &mut BTreeSet<String>) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries {
        let path = entry.expect("a directory entry").path();
        if path.is_dir() {
            parsing(&path, crates, found);
        } else if path.extension().is_some_and(|extension| extension == "rs")
            && fs::read_to_string(&path)
                .expect("a source file")
                .contains("parser::")
        {
            let path = path.strip_prefix(crates).expect("under crates");
            found.insert(path.display().to_string());
        }
    }
}

#[test]
fn stages_after_the_parser_are_tested_from_trees() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut found = BTreeSet::new();
    for stage in STAGES {
        for part in ["src", "tests"] {
            parsing(&crates.join(stage).join(part), &crates, &mut found);
        }
    }
    let listed: BTreeSet<String> = STILL_FROM_SOURCE.lines().map(str::to_owned).collect();
    let new: Vec<_> = found.difference(&listed).collect();
    assert!(
        new.is_empty(),
        "these tests parse Gin text: {new:#?}\nBuild the tree with `ast_build` instead, as \
         crates/typecheck/tests/traits.rs does, and add to `ast_build` what it cannot write yet."
    );
    let done: Vec<_> = listed.difference(&found).collect();
    assert!(
        done.is_empty(),
        "these no longer parse Gin text, so take them out of still_from_source.txt: {done:#?}"
    );
}
