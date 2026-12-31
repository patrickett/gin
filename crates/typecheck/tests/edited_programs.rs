//! Programs with small mistakes in them: the checker never panics on one, and says why a type is
//! wrong or something is not supported.
use std::collections::BTreeMap;
use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use typecheck::{Limits, check_module_diagnostic};

const EDITED_COUNT: usize = 60_000;
const WORK_MAX_DIVISOR: u32 = 4;
const FOLDERS: [&str; 4] = [
    "crates/typecheck/examples",
    "core",
    "tools/ginc/tests",
    "tools/ginlsp/tests/lsp",
];
const WORDS: [&str; 36] = [
    "1",
    "0",
    "-1",
    "x",
    "self",
    "return",
    "'text'",
    "1 to 3",
    "in 0 to 9",
    "Missing",
    "mut",
    "ref",
    "and",
    "or",
    "not",
    "+",
    "-",
    "*",
    "/",
    "%",
    "<",
    "=",
    "()",
    "(1, 2)",
    "[1, 2]",
    "[1; 3]",
    ".[0]",
    ".x",
    "#size",
    "when",
    "is",
    "then",
    "else",
    "where",
    "for",
    "while",
];

struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit as u64) as usize
    }
}

fn programs(folder: &Path, found: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(folder)
        .expect("a folder of programs")
        .map(|entry| entry.expect("an entry").path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            programs(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "gin") {
            found.push(path);
        }
    }
}

/// Where the words and signs of `text` stand.
fn pieces(text: &str) -> Vec<Range<usize>> {
    let is_word = |found: char| found.is_alphanumeric() || found == '_';
    let mut pieces: Vec<Range<usize>> = Vec::new();
    let mut in_word = false;
    for (at, found) in text
        .char_indices()
        .filter(|(_, found)| !found.is_whitespace())
    {
        let end = at + found.len_utf8();
        match pieces.last_mut() {
            Some(last) if in_word && is_word(found) && last.end == at => last.end = end,
            _ => pieces.push(at..end),
        }
        in_word = is_word(found);
    }
    pieces
}

fn edit(text: &mut String, random: &mut Random) {
    let pieces = pieces(text);
    if pieces.is_empty() {
        return;
    }
    let here = pieces[random.below(pieces.len())].clone();
    let other = text[pieces[random.below(pieces.len())].clone()].to_owned();
    let word = WORDS[random.below(WORDS.len())];
    match random.below(5) {
        0 => text.replace_range(here, ""),
        1 => text.replace_range(here, &other),
        2 => text.replace_range(here, word),
        3 => text.insert_str(here.end, &format!(" {word}")),
        _ => {
            let mut lines: Vec<&str> = text.lines().collect();
            let line = lines[random.below(lines.len())];
            let at = random.below(lines.len());
            match random.below(2) {
                0 => drop(lines.remove(at)),
                _ => lines.insert(at, line),
            }
            *text = lines.join("\n") + "\n";
        }
    }
}

#[test]
fn a_mistake_is_explained_and_never_a_crash() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut paths = Vec::new();
    for folder in FOLDERS {
        programs(&root.join(folder), &mut paths);
    }
    let texts: Vec<String> = paths
        .iter()
        .map(|path| std::fs::read_to_string(path).expect("a program"))
        .filter(|text| parser::parse_strict(text).is_ok())
        .collect();
    assert!(texts.len() > 50, "only {} programs", texts.len());

    let mut limits = Limits::default();
    limits.work_max /= WORK_MAX_DIVISOR;
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    let mut checked = 0;
    let mut bad: BTreeMap<String, String> = BTreeMap::new();
    for _ in 0..EDITED_COUNT {
        let mut text = texts[random.below(texts.len())].clone();
        for _ in 0..=random.below(2) {
            edit(&mut text, &mut random);
        }
        let Ok(file) = parser::parse_strict(&text) else {
            continue;
        };
        checked += 1;
        let check = || check_module_diagnostic("edited", &file, &[], limits.clone());
        let problem = match catch_unwind(AssertUnwindSafe(check)) {
            Err(_) => "the checker panicked".to_owned(),
            Ok(Err(failure)) => {
                if failure.explanation.is_some() {
                    continue;
                }
                format!("{:?} is not explained", failure.error)
            }
            Ok(Ok(_)) => continue,
        };
        let shortest = bad.entry(problem).or_insert_with(|| text.clone());
        if text.len() < shortest.len() {
            *shortest = text;
        }
    }
    assert!(checked > EDITED_COUNT / 10, "only {checked} parsed");
    let shown: Vec<String> = bad
        .iter()
        .map(|(problem, text)| format!("{problem}:\n{text}"))
        .collect();
    assert!(bad.is_empty(), "{}", shown.join("\n"));
}
