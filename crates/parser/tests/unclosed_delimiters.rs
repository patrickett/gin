//! D4: an unclosed `(` or `[` is a flaw, reported at the opener, and it does not swallow the
//! line after it. See `docs/dev/line-breaks.md`.

use ast::{Expr, Item, SourceFile};

struct Case {
    source: &'static str,
    /// Text that begins at the delimiter left open.
    opener: &'static str,
    /// The line after the opener that must survive as its own item or statement.
    survivor: Option<&'static str>,
}

const TOP_LEVEL: &[Case] = &[
    Case {
        source: "y: (2 * x\nprint(y)\n",
        opener: "(2",
        survivor: Some("print(y)"),
    },
    Case {
        source: "y: (2 * x\nz: 1\n",
        opener: "(2",
        survivor: Some("z: 1"),
    },
    Case {
        source: "y: [1, 2\nprint(y)\n",
        opener: "[1",
        survivor: Some("print(y)"),
    },
    Case {
        source: "y: f(1, 2\nprint(y)\n",
        opener: "(1",
        survivor: Some("print(y)"),
    },
    Case {
        source: "y: ((2 * x)\nz: 1\n",
        opener: "((",
        survivor: Some("z: 1"),
    },
    Case {
        source: "y: (2 * x\n    - 3\nz: 1\n",
        opener: "(2",
        survivor: Some("z: 1"),
    },
    Case {
        source: "y: (2 * x\n",
        opener: "(2",
        survivor: None,
    },
    Case {
        source: "y: f(\n",
        opener: "(\n",
        survivor: None,
    },
];

const IN_A_BODY: &[Case] = &[
    Case {
        source: "f():\n    y: (2 * x\n    print(y)\n    return\n",
        opener: "(2",
        survivor: Some("print(y)"),
    },
    Case {
        source: "f():\n    y: (2 * x\n    return y\n",
        opener: "(2",
        survivor: Some("return y"),
    },
    Case {
        source: "f():\n    y: g(1\n    z: 2\n    return z\n",
        opener: "(1",
        survivor: Some("z: 2"),
    },
    Case {
        source: "f():\n    y: [1\n    return y\n",
        opener: "[1",
        survivor: Some("return y"),
    },
    Case {
        source: "f():\n    print((1)\n    print(2)\n    return\n",
        opener: "((1",
        survivor: Some("print(2)"),
    },
    Case {
        source: "f():\n    when (a\n        return 1\n    return 2\n",
        opener: "(a",
        survivor: Some("return 2"),
    },
];

fn all() -> impl Iterator<Item = &'static Case> {
    TOP_LEVEL.iter().chain(IN_A_BODY)
}

fn text(file: &SourceFile, span: ast::SpanId) -> String {
    file.span_table.get(span).extract(&file.text).to_string()
}

fn top_level_texts(file: &SourceFile) -> Vec<String> {
    file.items
        .iter()
        .map(|item| text(file, item.span_id))
        .collect()
}

fn body_texts(file: &SourceFile) -> Vec<String> {
    let Item::Binding(binding) = &file.items[0].value else {
        return Vec::new();
    };
    let Some(Expr::Block(block)) = binding.value.as_ref().map(|value| &value.expression.value)
    else {
        return Vec::new();
    };
    block
        .statements
        .iter()
        .map(|s| text(file, s.span_id))
        .collect()
}

fn outline(file: &SourceFile) -> Vec<&str> {
    file.items
        .iter()
        .filter_map(|item| match &item.value {
            Item::Binding(binding) => Some(binding.name.value.as_str()),
            Item::Type(declaration) => Some(declaration.name.value.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn every_unclosed_delimiter_is_a_flaw() {
    for case in all() {
        let output = parser::parse(case.source).unwrap();
        assert!(output.has_errors(), "must be a flaw: {:?}", case.source);
        assert!(
            parser::parse_strict(case.source).is_err(),
            "{:?}",
            case.source
        );
    }
}

#[test]
fn a_following_declaration_is_recovered_at_top_level() {
    for source in [
        "y: (2 * x\nz: 1\n",
        "y: ((2 * x)\nz: 1\n",
        "y: (2 * x\n    - 3\nz: 1\n",
    ] {
        let output = parser::parse(source).unwrap();
        assert_eq!(outline(&output.file), ["y", "z"], "{source:?}");
    }
}

#[test]
fn the_flaw_is_reported_at_the_unclosed_opener() {
    for case in all() {
        let output = parser::parse(case.source).unwrap();
        let opener = case.source.find(case.opener).expect("opener in source");
        let first = &output.diagnostics[0];
        assert_eq!(
            first.span.to_range().start,
            opener,
            "{:?}: reported {:?} at {:?}",
            case.source,
            first.message,
            &case.source[first.span.to_range()],
        );
        assert!(
            first.message.contains("unclosed"),
            "{:?}: {:?}",
            case.source,
            first.message
        );
    }
}

#[test]
fn the_line_after_an_unclosed_delimiter_is_not_swallowed() {
    for case in TOP_LEVEL {
        let Some(survivor) = case.survivor else {
            continue;
        };
        let file = parser::parse(case.source).unwrap().file;
        let texts = top_level_texts(&file);
        assert_eq!(
            texts.last().map(String::as_str),
            Some(survivor),
            "{:?}",
            case.source
        );
        assert_eq!(texts.len(), 2, "{:?}: {texts:?}", case.source);
    }
    for case in IN_A_BODY {
        let survivor = case.survivor.expect("a body case has a survivor");
        let file = parser::parse(case.source).unwrap().file;
        let texts = body_texts(&file);
        assert!(
            texts.iter().any(|text| text == survivor),
            "{:?}: {texts:?}",
            case.source
        );
    }
}

#[test]
fn the_binding_with_the_unclosed_delimiter_keeps_its_name() {
    for case in TOP_LEVEL {
        let output = parser::parse(case.source).unwrap();
        let names = outline(&output.file);
        assert_eq!(names.first(), Some(&"y"), "{:?}", case.source);
    }
}

#[test]
fn a_mismatched_closer_names_the_opener_it_does_not_match() {
    for (source, closer) in [("y: (2 * x]\n", "]"), ("y: [1, (2\n]\n", "]")] {
        let output = parser::parse(source).unwrap();
        assert!(output.has_errors());
        let first = &output.diagnostics[0];
        assert_eq!(&source[first.span.to_range()], closer, "{source:?}");
        assert!(
            first.message.contains("`(`"),
            "{source:?}: {:?}",
            first.message
        );
    }
}
