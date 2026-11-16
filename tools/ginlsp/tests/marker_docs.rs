//! The `#marker` docs hover shows are checked like rustdoc examples: every `gin` block in them
//! is a program the checker accepts, so the docs cannot drift from the language.
use ginlsp::hover::MARKERS;

fn examples(docs: &str) -> Vec<&str> {
    docs.split("```gin\n")
        .skip(1)
        .filter_map(|block| block.split_once("```").map(|(code, _)| code))
        .collect()
}

#[test]
fn every_marker_doc_has_a_summary_and_an_example() {
    for (marker, docs) in MARKERS {
        let summary = docs.lines().next().unwrap_or("");
        assert!(
            summary.ends_with('.') && !summary.starts_with('#'),
            "#{marker}: the first line is a one-sentence summary"
        );
        assert!(
            docs.contains("# Examples"),
            "#{marker}: no `# Examples` section"
        );
        assert!(!examples(docs).is_empty(), "#{marker}: no gin example");
    }
}

#[test]
fn every_marker_example_checks() {
    let mut failures = Vec::new();
    for (marker, docs) in MARKERS {
        for (i, code) in examples(docs).into_iter().enumerate() {
            let checked = ginterpreter::check::check_text(&format!("{marker}-{i}.gin"), code);
            for flaw in &checked.flaws {
                failures.push(format!(
                    "#{marker} example {}: {} ({})\n{code}",
                    i + 1,
                    flaw.message,
                    flaw.code
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

#[test]
fn the_example_extractor_finds_each_block() {
    let docs = "Summary.\n\n# Examples\n\n```gin\na := 1\n```\n\ntext\n\n```gin\nb := 2\n```\n";
    assert_eq!(examples(docs), ["a := 1\n", "b := 2\n"]);
}
