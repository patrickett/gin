use diagnostic::code::LexCode;
use diagnostic::{Diagnostic, Span};
use ginlsp::analysis::{Analysis, Unit};
use ginlsp::diagnostics::{convert, diagnostic};
use ginterpreter::check::Checked;
use ginterpreter::flaw::{Flaw, Located, from_diagnostic};
use lsp_types::Url;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn flaw(file: &str, source: &Arc<str>, span: Span) -> Flaw {
    let diagnostic = Diagnostic::new(
        LexCode::UnclosedString,
        "unclosed string",
        diagnostic::Support::Missing,
    )
    .at_span(span);
    from_diagnostic("parse", &diagnostic, file, source, &[])
}

fn analysis(flaws: Vec<Flaw>, warnings: Vec<Flaw>) -> Analysis {
    Analysis {
        unit: Unit::File("root".into()),
        checked: Checked {
            file: "root".into(),
            source: Arc::from(""),
            decls: Vec::new(),
            names: Vec::new(),
            flaws,
            warnings,
            module: None,
            recovered: None,
            holes: Vec::new(),
        },
        loaded: Vec::new(),
    }
}

fn assert_individual_conversion(analysis: &Analysis) {
    let trigger = Path::new("trigger.gin");
    let uri_of = |_: &Path| Some(Url::parse("file:///batch.gin").unwrap());
    let mut expected: BTreeMap<PathBuf, Vec<_>> = BTreeMap::new();
    for flaw in analysis.checked.all() {
        let path = if flaw.file == "root" {
            trigger.to_owned()
        } else {
            PathBuf::from(&flaw.file)
        };
        expected
            .entry(path)
            .or_default()
            .push(diagnostic(flaw, None, &uri_of));
    }
    for diagnostics in expected.values_mut() {
        diagnostics.sort_by_key(|diagnostic| {
            let range = diagnostic.range;
            (
                range.start.line,
                range.start.character,
                range.end.line,
                range.end.character,
            )
        });
    }
    assert_eq!(convert(analysis, trigger, &uri_of), expected);
}

#[test]
fn batch_indexes_follow_source_snapshots_including_equal_length_edits() {
    let original: Arc<str> = Arc::from("😀a\nz");
    let edited: Arc<str> = Arc::from("a\n😀z");
    let copied: Arc<str> = Arc::from(original.as_ref());
    assert_eq!(original.len(), edited.len());
    assert!(!Arc::ptr_eq(&original, &copied));
    let mut related = flaw("root", &original, Span::new(0, original.len()));
    related.culprit = Some(Located::new("root", &original, Span::new(2, 6)));
    let warning = flaw("root", &original, Span::new(6, 7));
    let batch = analysis(
        vec![
            flaw("root", &original, Span::new(4, 5)),
            flaw("root", &edited, Span::new(4, 5)),
            flaw("other.gin", &copied, Span::new(5, 6)),
            related,
        ],
        vec![warning],
    );
    assert_individual_conversion(&batch);
    let edited_batch = analysis(vec![flaw("root", &edited, Span::new(4, 5))], Vec::new());
    assert_individual_conversion(&edited_batch);
}

#[test]
fn batches_preserve_unlocated_empty_and_clamped_ranges() {
    let text: Arc<str> = Arc::from("a😀\r\nβ\n");
    let empty: Arc<str> = Arc::from("");
    let batch = analysis(
        vec![
            flaw("root", &text, Span::new(2, 4)),
            flaw("root", &text, Span::new(text.len(), text.len() + 10)),
            flaw("empty.gin", &empty, Span::new(0, 0)),
            flaw("root", &text, Span::new(0, 0)),
        ],
        Vec::new(),
    );
    assert_individual_conversion(&batch);
    assert!(
        convert(
            &analysis(Vec::new(), Vec::new()),
            Path::new("root"),
            &|_| None
        )
        .is_empty()
    );
}
