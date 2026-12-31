mod support;

use std::path::Path;

use ginterpreter::check::check_package;

/// The landing page, and the hover text built into the language server. Documentation lives outside
/// this repository.
const PROSE: &[&str] = &["README.md", "tools/ginlsp/src/markers/"];

fn is_listed(path: &Path) -> bool {
    PROSE.iter().any(|listed| path.starts_with(listed))
}

#[test]
fn markdown_is_only_for_users() {
    let found: Vec<String> = support::files("md")
        .iter()
        .filter(|path| !is_listed(path))
        .map(|path| path.display().to_string())
        .collect();
    support::assert_none(
        "Documentation lives outside this repository. Put what these say into types, tests or \
         error messages, or move them there:",
        &found,
    );
}

#[test]
fn every_relative_link_leads_somewhere() {
    let mut found = Vec::new();
    for path in support::files("md") {
        let text = support::read(&path);
        for link in text.split("](").skip(1) {
            let target = link.split([')', '#', ' ']).next().unwrap();
            let missing = !target.is_empty()
                && !target.contains("://")
                && !support::root()
                    .join(path.parent().unwrap())
                    .join(target)
                    .exists();
            if missing {
                found.push(format!("{}: {target}", path.display()));
            }
        }
    }
    support::assert_none("Links to files that do not exist:", &found);
}

#[test]
fn every_document_a_source_file_cites_exists() {
    let mut found = Vec::new();
    for path in support::files("rs") {
        for (index, line) in support::read(&path).lines().enumerate() {
            if !line.trim_start().starts_with("//") {
                continue;
            }
            for word in line.split(|c: char| c.is_whitespace() || "`()<>,;".contains(c)) {
                let word = word.trim_end_matches(['.', ':']);
                let cited = word.contains('/')
                    && !word.contains("://")
                    && (word.ends_with(".md") || word.ends_with(".ebnf"));
                if cited && !support::root().join(word).exists() {
                    found.push(format!("{}:{}: {word}", path.display(), index + 1));
                }
            }
        }
    }
    support::assert_none("Comments that cite documents that do not exist:", &found);
}

fn gin_examples(text: &str) -> Vec<&str> {
    text.split("```gin\n")
        .skip(1)
        .map(|block| {
            block
                .split_once("```")
                .expect("a gin block is never closed")
                .0
        })
        .collect()
}

#[test]
fn every_example_in_the_readme_checks() {
    let readme = support::read(Path::new("README.md"));
    let examples = gin_examples(&readme);
    assert!(!examples.is_empty());
    for example in examples {
        let package = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(support::root().join("core"), package.path().join("core"))
            .unwrap();
        std::fs::write(
            package.path().join("mod.flask"),
            "#settings\nmodule: 'readme'\nversion: 0.1.0\n\n#dependencies\ncore: './core'\n",
        )
        .unwrap();
        std::fs::write(package.path().join("main.gin"), example).unwrap();
        let flaws: Vec<String> = check_package(package.path())
            .flaws
            .iter()
            .map(|flaw| format!("{} ({})", flaw.message, flaw.code))
            .collect();
        support::assert_none(example, &flaws);
    }
}
