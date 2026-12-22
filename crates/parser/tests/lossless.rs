use std::path::{Path, PathBuf};

fn gin_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        if name == "target" || name.to_string_lossy().starts_with('.') {
            continue;
        }
        if path.is_dir() {
            gin_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "gin") {
            out.push(path);
        }
    }
}

fn assert_prints_itself(source: &str) {
    let output = parser::parse(source).expect("parse completed");
    assert_eq!(output.file.print().as_deref(), Some(source), "{source:?}");
}

#[test]
fn awkward_sources_print_as_written() {
    for source in [
        "",
        "answer := 42\n",
        "answer :=   42   \n\n\n",
        "a := 1 -- trailing\n--- doc\nb := 2\n--| module\n",
        "x := \"a ' b \\\" c\"\n",
        "x := \"unclosed\n",
        "x := 'unterminated\n",
        "x := 1__0 + 1.5__\n",
        "x := ¿ ☃\n",
        "x := 1\r\ny := 2\r\n",
        "\t\tx := 1\t\n",
        "f(a in 0 to 9) in 0 to 9:\n    when a < 3 then return 0\n    a\n",
    ] {
        assert_prints_itself(source);
    }
}

#[test]
fn every_gin_file_of_the_repository_prints_as_written() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    gin_files(&root, &mut files);
    assert!(files.len() > 10, "found {} files", files.len());
    for path in files {
        let source = std::fs::read_to_string(&path).expect("a readable file");
        let output = parser::parse(&source).expect("parse completed");
        assert_eq!(
            output.file.print().as_deref(),
            Some(source.as_str()),
            "{}",
            path.display()
        );
    }
}

#[test]
fn a_spans_written_form_is_its_text() {
    let output = parser::parse("answer := 42\n").expect("parse completed");
    let file = output.file;
    let hit = file.node_at_offset(2).expect("a node");
    assert_eq!(file.text_of(hit.node.span), "answer");
}

fn leaves(source: &str) -> (ast::SourceFile, ast::Leaves) {
    let file = parser::parse(source).expect("parse completed").file;
    let leaves = file.leaves().expect("the tokens are the file");
    (file, leaves)
}

fn spelled(file: &ast::SourceFile, trivia: &[ast::Trivia]) -> Vec<String> {
    trivia
        .iter()
        .map(|t| file.text_of(t.span).to_owned())
        .collect()
}

#[test]
fn a_comment_after_code_trails_the_last_token_of_its_line() {
    let (file, leaves) = leaves("x := 1 -- note\ny := 2\n");
    let one = leaves
        .iter()
        .find(|l| file.text_of(l.token.span) == "1")
        .unwrap();
    assert_eq!(spelled(&file, leaves.trailing(one)), [" ", "-- note"]);
    let newline = leaves
        .iter()
        .find(|l| l.token.kind == ast::SourceTokenKind::Newline)
        .unwrap();
    assert!(leaves.leading(newline).is_empty());
}

#[test]
fn a_comment_on_its_own_line_leads_the_newline_ending_it() {
    let (file, leaves) = leaves("--- doc\nb := 2\n");
    let first = leaves.get(0).unwrap();
    assert_eq!(first.token.kind, ast::SourceTokenKind::Newline);
    assert_eq!(spelled(&file, leaves.leading(first)), ["--- doc"]);
    assert!(matches!(
        leaves.leading(first)[0].kind,
        ast::TriviaKind::Comment(ast::CommentKind::Documentation)
    ));
}

#[test]
fn a_skipped_character_is_trivia_and_blanks_lead_the_next_token() {
    let (file, leaves) = leaves("x  :=\t1\r\n");
    let assign = leaves
        .iter()
        .find(|l| file.text_of(l.token.span) == ":=")
        .unwrap();
    assert_eq!(spelled(&file, leaves.leading(assign)), ["  "]);
    let one = leaves
        .iter()
        .find(|l| file.text_of(l.token.span) == "1")
        .unwrap();
    assert!(matches!(
        leaves.trailing(one)[0].kind,
        ast::TriviaKind::Skipped
    ));
}

#[test]
fn a_nodes_leaves_and_their_full_extent() {
    let source = "a := 1 -- one\nb := 2\n";
    let (file, leaves) = leaves(source);
    let second = file.items[1].span_id;
    let span = file.span_table.get(second);
    let range = leaves.within(span);
    assert_eq!(range.len(), 3);
    let full = leaves.full_span(range).unwrap();
    assert_eq!(file.text_of(full), "b := 2");
    let first = file.span_table.get(file.items[0].span_id);
    let full = leaves.full_span(leaves.within(first)).unwrap();
    assert_eq!(file.text_of(full), "a := 1 -- one");
}

#[test]
fn removing_a_token_takes_the_blanks_after_it() {
    let source = "f() in 0 to 9: return   n\n";
    let (file, leaves) = leaves(source);
    let at = leaves.leaf_at(source.find("return").unwrap()).unwrap();
    let edit = leaves.remove_token(at).unwrap();
    assert_eq!(file.edited(&[edit]).unwrap(), "f() in 0 to 9: n\n");
}

#[test]
fn a_token_followed_by_nothing_or_a_comment_is_not_removable() {
    for source in ["x := return\n", "x := return -- c\n", "x := return"] {
        let (_, leaves) = leaves(source);
        let at = leaves.leaf_at(source.find("return").unwrap()).unwrap();
        assert_eq!(leaves.remove_token(at), None, "{source:?}");
    }
}

#[test]
fn replacing_leaves_keeps_the_trivia_around_them() {
    let source = "x   :=  1 + 2   -- sum\n";
    let (file, leaves) = leaves(source);
    let range = leaves.within(ast::Span::new(
        source.find('1').unwrap(),
        source.find('2').unwrap() + 1,
    ));
    let edit = leaves.replace(range, "3").unwrap();
    assert_eq!(file.edited(&[edit]).unwrap(), "x   :=  3   -- sum\n");
}

#[test]
fn overlapping_edits_are_refused() {
    let source = "x := 1 + 2\n";
    let (file, leaves) = leaves(source);
    let all = leaves.replace(0..leaves.len(), "y").unwrap();
    let inner = leaves.replace(2..3, "z").unwrap();
    assert_eq!(file.edited(&[all, inner]), None);
}

#[test]
fn indentation_is_the_blanks_leading_the_first_token_of_the_line() {
    let source = "f():\n    a := 1 + 2\n    b\nc\n";
    let (file, leaves) = leaves(source);
    let at = |text: &str| leaves.leaf_at(source.find(text).unwrap()).unwrap();
    assert_eq!(file.text_of(leaves.indentation(at("2")).unwrap()), "    ");
    assert_eq!(file.text_of(leaves.indentation(at("b")).unwrap()), "    ");
    assert_eq!(file.text_of(leaves.indentation(at("c")).unwrap()), "");
    let source = "g():\n\tx := 1\n";
    let (file, leaves) = self::leaves(source);
    let at = leaves.leaf_at(source.find('x').unwrap()).unwrap();
    assert_eq!(file.text_of(leaves.indentation(at).unwrap()), "\t");
}

#[test]
fn comments_inside_a_node_are_found_and_those_around_it_are_not() {
    let source = "x := 1 + -- mid\n  2 -- end\n";
    let (file, leaves) = leaves(source);
    let item = file.span_table.get(file.items[0].span_id);
    assert!(leaves.has_comment_within(leaves.within(item)));
    let (file, other) = self::leaves("x := 1 + 2 -- end\n");
    let item = file.span_table.get(file.items[0].span_id);
    assert!(!other.has_comment_within(other.within(item)));
}

#[test]
fn documentation_above_a_leaf_stops_at_a_blank_line() {
    let source = "--- far\n\n--- near one\n--- near two\nb := 2\n";
    let (file, leaves) = leaves(source);
    let at = leaves.leaf_at(source.find("b :=").unwrap()).unwrap();
    let docs: Vec<&str> = leaves
        .documentation_above(at)
        .into_iter()
        .map(|span| file.text_of(span))
        .collect();
    assert_eq!(docs, ["--- near one", "--- near two"]);
}

#[test]
fn a_comment_only_lines_indentation_is_the_blanks_before_its_comment() {
    let source = "f():\n    -- note\n    x\n";
    let (file, leaves) = leaves(source);
    let newline = leaves
        .iter()
        .position(|l| {
            l.token.kind == ast::SourceTokenKind::Newline && !leaves.leading(l).is_empty()
        })
        .unwrap();
    assert_eq!(file.text_of(leaves.indentation(newline).unwrap()), "    ");
}
