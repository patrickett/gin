use diagnostic::code::SourceCheckCode;
use diagnostic::{Diagnostic, Evidence, RelatedSpan, Span, Support};

fn at(source: &str, text: &str) -> Span {
    let start = source.find(text).unwrap();
    Span::new(start, start + text.len())
}

fn flaw(message: &str) -> Diagnostic {
    Diagnostic::new(SourceCheckCode::ClaimNotShown, message, Support::Missing)
}

#[test]
fn a_failure_shows_what_is_wrong_why_and_what_to_do() {
    let source = "f(value) out > 0:\n\n\n\treturn value\n";
    let mut diagnostic = flaw("`out > 0` is not shown to always hold")
        .at_span(Span::new(28, 33))
        .with_evidence(Evidence::Here("may be 0".to_owned()))
        .with_evidence(Evidence::Known("0 <= value".to_owned()))
        .with_help("promise less");
    diagnostic.related_mut().push(RelatedSpan {
        span: at(source, "out > 0"),
        label: "claimed here".to_owned(),
    });
    assert_eq!(
        diagnostic.render(source, "a.gin"),
        "\
flaw: `out > 0` is not shown to always hold
 --> a.gin:4:9 [claim-not-shown]
  |
1 | f(value) out > 0:
  |          ------- claimed here
...
4 |     return value
  |            ^^^^^ may be 0
  = fact: 0 <= value
  = help: promise less
"
    );
}

#[test]
fn something_missing_at_the_end_is_marked_after_the_last_text() {
    let source = "a: (1 +\n";
    let end = Span::new(source.len(), source.len());
    assert_eq!(
        flaw("expected an expression")
            .at_span(end)
            .render(source, "a.gin"),
        "flaw: expected an expression\n --> a.gin:1:8 [claim-not-shown]\n  |\n1 | a: (1 +\n  |        ^\n"
    );
}

#[test]
fn wide_text_and_spans_over_lines_or_past_the_end_stay_aligned() {
    let source = "'名🦀' bad\nmore";
    let start = source.find("bad").unwrap();
    let text = flaw("m")
        .at_span(Span::new(start, 999))
        .render(source, "a.gin");
    assert!(text.ends_with("1 | '名🦀' bad\n  |        ^^^\n"), "{text}");
    let inside_a_character = flaw("m").at_span(Span::new(2, 3));
    assert!(inside_a_character.render(source, "a").contains('^'));
    assert!(flaw("m").render("", "a").contains('^'));
}

#[test]
fn a_diagnostic_is_supported_by_a_fix_or_by_evidence() {
    let place = RelatedSpan {
        span: Span::new(0, 1),
        label: "declared here".to_owned(),
    };
    for support in [
        Support::Fix("promise less".to_owned()),
        Support::Evidence(Evidence::Here("may be 0".to_owned())),
        Support::Evidence(Evidence::There(place)),
        Support::Evidence(Evidence::Known("0 <= n".to_owned())),
    ] {
        assert!(Diagnostic::new(SourceCheckCode::ClaimNotShown, "m", support).is_supported());
    }
    assert!(!flaw("m").is_supported());
}
