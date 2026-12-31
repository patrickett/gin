use diagnostic::code::SourceCheckCode;
use diagnostic::{
    CARD_WIDTH, Diagnostic, Evidence, Output, RelatedSpan, ReportedFile, Span, Support,
};
use unicode_width::UnicodeWidthStr;

const CARD: Output = Output::Card {
    width: CARD_WIDTH,
    color: false,
};

fn file() -> ReportedFile<'static> {
    ReportedFile {
        name: "a.gin",
        dependency: false,
    }
}

fn at(source: &str, text: &str) -> Span {
    let start = source.find(text).unwrap();
    Span::new(start, start + text.len())
}

fn flaw(message: &str, span: Span) -> Diagnostic {
    Diagnostic::new(SourceCheckCode::ClaimNotShown, message, Support::Missing).at_span(span)
}

fn also(mut diagnostic: Diagnostic, span: Span, label: &str) -> Diagnostic {
    diagnostic.related_mut().push(RelatedSpan {
        span,
        label: label.to_owned(),
    });
    diagnostic
}

fn without_escapes(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('\x1b') {
        out.push_str(before);
        rest = if after.starts_with(']') {
            after.split_once("\x1b\\").unwrap().1
        } else {
            after.split_once('m').unwrap().1
        };
    }
    out + rest
}

fn keeps_width(text: &str, width: usize) {
    for line in text.lines() {
        if line.starts_with(['┌', '│', '└', '─']) {
            assert_eq!(line.width(), width, "{text}");
        } else {
            assert!(line.width() <= width, "{text}");
        }
    }
}

fn card(diagnostic: &Diagnostic, source: &str) -> String {
    let text = without_escapes(&CARD.report(diagnostic, source, file()));
    keeps_width(&text, CARD_WIDTH);
    text
}

#[test]
fn a_card_shows_the_source_then_what_is_wrong() {
    let source = "f(value) out > 0:\n    value\n\n\n\treturn value\n";
    let start = source.rfind("value").unwrap();
    let diagnostic = flaw("`out > 0` is not shown", Span::new(start, start + 5))
        .with_evidence(Evidence::Here("may be 0".to_owned()))
        .with_evidence(Evidence::Known("0 <= value".to_owned()))
        .with_help("promise less");
    let diagnostic = also(diagnostic, at(source, "out > 0"), "claimed here");
    assert_eq!(
        card(&diagnostic, source),
        "\
┌FLAW───────────────────────────────────────────────────────────────{a.gin:5:9}┐
│1│ f(value) out > 0:                                                          │
│ │          ------- claimed here                                              │
│2│     value                                                                  │
│3│                                                                            │
│4│                                                                            │
│5│     return value                                                           │
│ │            ^^^^^ may be 0                                                  │
└─┴─────────────────────────────────────────────────────────────claim-not-shown┘
info: `out > 0` is not shown
fact: 0 <= value
help: promise less

"
    );
}

#[test]
fn marks_on_one_line_share_a_row() {
    let source = "swap(c, d)\n";
    let diagnostic = flaw("m", at(source, "d")).with_evidence(Evidence::Here("again".to_owned()));
    let text = card(&also(diagnostic, at(source, "c"), "first"), source);
    assert!(text.contains("│ │      -  ^ again "), "{text}");
    assert!(text.contains("│ │      first "), "{text}");
}

#[test]
fn marks_that_overlap_have_a_row_each() {
    let source = "swap(c, d)\n";
    let diagnostic = flaw("m", at(source, "c, d"));
    let text = card(&also(diagnostic, at(source, "d"), "here"), source);
    assert!(text.contains("│ │      ^^^^ "), "{text}");
    assert!(text.contains("│ │         - here "), "{text}");
}

#[test]
fn a_long_line_is_cut_around_its_mark() {
    let source = format!("{}bad{}", "a + ".repeat(40), " + b".repeat(40));
    let diagnostic =
        flaw("m", at(&source, "bad")).with_evidence(Evidence::Here("a label ".repeat(20)));
    let text = card(&diagnostic, &source);
    let row = text.lines().nth(1).unwrap();
    assert!(row.contains("│1│ <") && row.ends_with(">│"), "{text}");
    let marked = text.lines().nth(2).unwrap();
    let column = |line: &str, text: &str| line[..line.find(text).unwrap()].width();
    assert_eq!(column(row, "bad"), column(marked, "^^^"), "{text}");
}

#[test]
fn every_card_keeps_its_width() {
    let sources = [
        "",
        "\n\n",
        "'名🦀' bad\nmore",
        "\t\tx\u{7}y\r\n\tz",
        &"名".repeat(90),
        &"x".repeat(300),
    ];
    for source in sources {
        for start in 0..=source.len().min(60) {
            for end in [start, start + 1, start + 7, 999] {
                let diagnostic = flaw(&"long`word".repeat(12), Span::new(start, end))
                    .with_evidence(Evidence::Here("two\nlines".to_owned()))
                    .with_help("名".repeat(70));
                let diagnostic = also(diagnostic, Span::new(0, 3), &"why ".repeat(30));
                card(&diagnostic, source);
            }
        }
    }
    let name = "deep/".repeat(40);
    let long = ReportedFile {
        name: &name,
        dependency: true,
        ..file()
    };
    for width in 40..=CARD_WIDTH {
        let output = Output::Card { width, color: true };
        let located = output.report(&flaw("m", Span::new(0, 1)), "abc", long);
        let code = SourceCheckCode::ClaimNotShown.into();
        let unlocated = output.unlocated(code, "it cannot be read", long);
        keeps_width(&without_escapes(&(located + &unlocated)), width);
    }
}

#[test]
fn color_takes_the_place_of_backticks() {
    let output = Output::Card {
        width: CARD_WIDTH,
        color: true,
    };
    let text = output.report(&flaw("`a` is wrong", Span::new(0, 1)), "a\n", file());
    assert!(
        text.contains("\x1b[1;36ma\x1b[0m\x1b[1;31m is wrong"),
        "{text:?}"
    );
    assert!(text.contains("\x1b[1;97;41ma\x1b[0m"), "{text:?}");
}

#[test]
fn the_place_links_to_the_file() {
    let path = std::env::temp_dir().join(format!("card {}.gin", std::process::id()));
    std::fs::write(&path, "a\n").unwrap();
    let real = ReportedFile {
        name: path.to_str().unwrap(),
        ..file()
    };
    let diagnostic = flaw("m", Span::new(0, 1));
    let text = CARD.report(&diagnostic, "a\n", real);
    std::fs::remove_file(&path).unwrap();
    assert!(!CARD.report(&diagnostic, "a\n", file()).contains("file://"));
    let target = format!("/card%20{}.gin#1\x1b\\", std::process::id());
    assert!(text.contains("\x1b]8;;file://"), "{text:?}");
    assert!(text.contains(&target), "{text:?}");
}

#[test]
fn a_message_stands_at_the_mark_when_nothing_else_does() {
    let diagnostic = flaw("`b` is not here", Span::new(4, 5)).with_help("write `a`");
    let text = card(&diagnostic, "a + b\n");
    assert!(text.contains("│ │     ^ `b` is not here "), "{text}");
    assert_eq!(text.matches("is not here").count(), 1, "{text}");
    assert!(text.ends_with("┘\nhelp: write `a`\n\n"), "{text}");
}
