//! Where a line break ends an expression and where it does not.
//!
//! Cases come from the survey of semicolon-free languages at
//! <https://terts.dev/blog/no-semicolons-needed/>: leading and trailing operators, a call or index
//! on the next line, whitespace-sensitive minus, line breaks inside delimiters, `return` followed
//! by a line break, an unclosed delimiter, and where a body's `:` may sit.
//!
//! The rule (D1): outside `(` and `[`, a line indented deeper than the line that began its
//! statement is part of that statement. After `:`, `do`, `then`, `else`, `is`, `has` or `when`
//! it is the body; after a `has` or `use` line it is a member unless it begins with or follows a
//! token that only joins expressions; otherwise it reads as if the two lines were one. A line at
//! the same indentation or shallower is never a continuation.
//!
//! The decisions (D1 to D4) are recorded in `docs/dev/line-breaks.md`.

use ast::{BinaryOperator, Expr, Item, SourceFile, UnaryOperator};

struct Parsed {
    file: SourceFile,
    flawed: bool,
}

fn parse(source: &str) -> Parsed {
    let output = parser::parse(source).unwrap_or_else(|failure| panic!("{source:?}: {failure:?}"));
    let flawed = output.has_errors();
    Parsed {
        file: output.file,
        flawed,
    }
}

fn text(file: &SourceFile, span: ast::SpanId) -> String {
    file.span_table.get(span).extract(&file.text).to_string()
}

/// The source text of each top-level item.
fn items(source: &str) -> (Vec<String>, bool) {
    let parsed = parse(source);
    let texts = parsed
        .file
        .items
        .iter()
        .map(|item| text(&parsed.file, item.span_id))
        .collect();
    (texts, parsed.flawed)
}

/// The value of the first top-level binding, from a source with no flaws.
fn value(source: &str) -> (SourceFile, Expr) {
    let file = parser::parse_strict(source).unwrap_or_else(|d| panic!("{source:?}: {d:?}"));
    let Item::Binding(binding) = &file.items[0].value else {
        panic!("{source:?}: binding")
    };
    let expression = binding
        .value
        .as_ref()
        .expect("value")
        .expression
        .value
        .clone();
    (file, expression)
}

/// The statements of the first top-level binding's body.
fn statements(source: &str) -> (Vec<String>, bool) {
    let parsed = parse(source);
    let Item::Binding(binding) = &parsed.file.items[0].value else {
        panic!("{source:?}: binding")
    };
    let Expr::Block(block) = &binding.value.as_ref().expect("body").expression.value else {
        panic!("{source:?}: block body")
    };
    let texts = block
        .statements
        .iter()
        .map(|s| text(&parsed.file, s.span_id))
        .collect();
    (texts, parsed.flawed)
}

/// The items of a source with SpanIds erased, so layout-only differences compare equal.
fn shape(source: &str) -> (bool, String) {
    let parsed = parse(source);
    let tree = format!("{:?}", parsed.file.items);
    let mut erased = String::with_capacity(tree.len());
    let mut rest = tree.as_str();
    while let Some(at) = rest.find("SpanId(") {
        erased.push_str(&rest[..at]);
        let tail = &rest[at + "SpanId(".len()..];
        rest = &tail[tail.find(')').expect("closing parenthesis") + 1..];
    }
    erased.push_str(rest);
    (parsed.flawed, erased)
}

fn same_as_one_line(broken: &str, single: &str) {
    assert_eq!(shape(broken), shape(single), "{broken:?} vs {single:?}");
}

fn flawed(source: &str) {
    assert!(parse(source).flawed, "must be a flaw: {source:?}");
}

fn subtraction(expression: &Expr) -> bool {
    matches!(expression, Expr::Binary { operator, .. } if operator.value == BinaryOperator::Subtract)
}

fn negation(expression: &Expr) -> bool {
    matches!(expression, Expr::Unary { operator, .. } if operator.value == UnaryOperator::Negate)
}

fn elements(expression: &Expr) -> Vec<Expr> {
    match expression {
        Expr::Array(array) => array.elements.iter().map(|e| e.value.clone()).collect(),
        Expr::Call { arguments, .. } => arguments
            .value
            .iter()
            .map(|argument| match &argument.value {
                ast::Argument::Positional(e) => e.value.clone(),
                other => panic!("positional argument: {other:?}"),
            })
            .collect(),
        other => panic!("array or call: {other:?}"),
    }
}

// Leading operator on the next line (Python, Go, Kotlin, R, Ruby, Julia, Swift, JS).

#[test]
fn an_indented_leading_operator_continues_the_line() {
    for line in [
        "- 3", "-3", "+ 3", "* 3", "/ 3", "< 3", "and b", "or b", "to 9", "as Int", ".field",
    ] {
        same_as_one_line(
            &format!("y: 2 * x\n    {line}\n"),
            &format!("y: 2 * x {line}\n"),
        );
        same_as_one_line(
            &format!("run:\n    y: 2 * x\n        {line}\n    return y\n"),
            &format!("run:\n    y: 2 * x {line}\n    return y\n"),
        );
    }
    assert!(subtraction(&value("y: 2 * x\n    - 3\n").1));
}

#[test]
fn every_deeper_line_continues_the_statement_that_began_above_it() {
    same_as_one_line("y: 2 * x\n    - 3\n    + 4\n", "y: 2 * x - 3 + 4\n");
    same_as_one_line("y: 2 * x\n        - 3\n    + 4\n", "y: 2 * x - 3 + 4\n");
    same_as_one_line(
        "run:\n    y: 2 * x\n        - 3\n    z: y\n    return z\n",
        "run:\n    y: 2 * x - 3\n    z: y\n    return z\n",
    );
}

/// D2: the article's Python/R/Ruby trap. The second line is a fresh statement `-3`. The parser
/// accepts it; the checker warns that its value is unused (`typecheck/tests/line_break_discards.rs`).
#[test]
fn a_leading_minus_at_the_same_indentation_is_a_second_statement() {
    assert_eq!(
        items("y: 2 * x\n- 3\n"),
        (vec!["y: 2 * x".into(), "- 3".into()], false)
    );
    assert_eq!(
        statements("run:\n    y: 2 * x\n    - 3\n    return y\n"),
        (
            vec!["y: 2 * x".into(), "- 3".into(), "return y".into()],
            false
        )
    );
    assert_eq!(
        statements("run:\n    y: 2 * x\n    -3\n    return y\n"),
        (
            vec!["y: 2 * x".into(), "-3".into(), "return y".into()],
            false
        )
    );
}

#[test]
fn a_leading_binary_only_operator_at_the_same_indentation_is_a_flaw() {
    // No prefix form exists for these, so the split cannot pass silently.
    for line in [
        "* 3", "/ 3", "< 3", "and b", "or b", "to 9", ".field", "as Int",
    ] {
        flawed(&format!("run:\n    y: 2 * x\n    {line}\n    return y\n"));
    }
}

// Trailing operator (R, Ruby, Julia continue; Python and Go do not outside delimiters).

#[test]
fn a_trailing_operator_continues_only_onto_a_deeper_line() {
    for operator in ["-", "+", "*", "and", "or", "<"] {
        same_as_one_line(
            &format!("y: a {operator}\n    b\n"),
            &format!("y: a {operator} b\n"),
        );
        flawed(&format!("y: a {operator}\nb\n"));
    }
}

#[test]
fn a_backslash_does_not_continue_the_line() {
    flawed("y: 2 * x \\\n    - 3\n");
}

// A call or index on the next line (Go, JS, Lua, Kotlin, Gleam, Swift).

#[test]
fn a_parenthesis_on_the_next_line_is_a_call_only_when_indented() {
    assert_eq!(
        items("y: f\n(1)\n"),
        (vec!["y: f".into(), "(1)".into()], false)
    );
    assert_eq!(
        items("f()\n(g())\n"),
        (vec!["f()".into(), "(g())".into()], false)
    );
    same_as_one_line("y: f\n    (1)\n", "y: f(1)\n".replace("f(", "f (").as_str());
    assert!(matches!(value("y: f\n    (1)\n").1, Expr::Call { .. }));
}

#[test]
fn a_bracket_on_the_next_line_is_not_an_index() {
    assert_eq!(
        items("y: x\n[1, 2]\n"),
        (vec!["y: x".into(), "[1, 2]".into()], false)
    );
    same_as_one_line("y: x\n    [1, 2]\n", "y: x [1, 2]\n");
}

// Whitespace-sensitive minus (Swift, Gleam).

#[test]
fn spacing_around_minus_never_changes_its_meaning() {
    for source in [
        "y: a - 1\n",
        "y: a -1\n",
        "y: a-1\n",
        "y: a- 1\n",
        "y: f -1\n",
    ] {
        assert!(subtraction(&value(source).1), "{source:?}");
    }
    for source in ["y: [1 - 2]\n", "y: [1 -2]\n", "y: [1-2]\n"] {
        let list = elements(&value(source).1);
        assert_eq!(list.len(), 1, "{source:?}");
        assert!(subtraction(&list[0]), "{source:?}");
    }
}

// Line breaks inside delimiters (Odin, Kotlin, Julia, Lua).
//
// The rule (D3): inside `( )` and `[ ]` a line break ends a value, as it ends a statement. A list
// or argument list takes the next line as its next item; a group holds one value, so a second
// line in it is a flaw. A trailing operator still carries the value onto the next line.

#[test]
fn inside_a_group_a_second_line_is_a_flaw() {
    for source in [
        "y: (2 * x\n    - 3)\n",
        "y: (2 * x\n- 3)\n",
        "y: (2 * x\n    -3)\n",
        "y: (2 * x\n    + 3)\n",
        "y: (a\n    and b)\n",
        "f():\n    y: (2 * x\n        - 3)\n    return\n",
    ] {
        flawed(source);
        assert!(parser::parse_strict(source).is_err(), "{source:?}");
    }
}

#[test]
fn the_group_flaw_names_the_second_line() {
    let source = "y: (2 * x\n    - 3)\n";
    let output = parser::parse(source).unwrap();
    let first = &output.diagnostics[0];
    assert_eq!(&source[first.span.to_range()], "-");
    assert!(first.message.contains("line break"), "{:?}", first.message);
}

#[test]
fn a_group_may_still_span_lines_around_its_one_value() {
    for (broken, single) in [
        ("y: (2 * x -\n    3)\n", "y: (2 * x - 3)\n"),
        ("y: (\n    2 * x - 3\n)\n", "y: (2 * x - 3)\n"),
        ("y: (2 * x - 3\n)\n", "y: (2 * x - 3)\n"),
        ("y: (a and\n    b)\n", "y: (a and b)\n"),
    ] {
        assert!(!parse(broken).flawed, "{broken:?}");
        same_as_one_line(broken, single);
    }
}

#[test]
fn inside_a_list_or_argument_list_a_line_break_separates_items() {
    for source in [
        "y: [2 * x\n    - 3]\n",
        "y: f(2 * x\n    - 3)\n",
        "y: [2 * x\n    -3]\n",
    ] {
        let list = elements(&value(source).1);
        assert_eq!(list.len(), 2, "{source:?}");
        assert!(negation(&list[1]), "{source:?}");
    }
    let list = elements(&value("y: f(2 * x -\n    3)\n").1);
    assert_eq!(
        list.len(),
        1,
        "a trailing operator still joins inside arguments"
    );
}

#[test]
fn a_leading_dot_continues_the_value_inside_a_delimiter() {
    for (broken, single) in [
        ("y: (a\n    .b)\n", "y: (a.b)\n"),
        ("y: (a\n    .b()\n    .c(1)\n)\n", "y: (a.b().c(1))\n"),
        ("y: f(\n    a\n        .b\n    c\n)\n", "y: f(a.b, c)\n"),
        ("y: f(\n    a\n    .b\n    c\n)\n", "y: f(a.b, c)\n"),
        ("y: f(n: a\n    .b)\n", "y: f(n: a.b)\n"),
        ("y: f(g(a\n    .b)\n    .c)\n", "y: f(g(a.b).c)\n"),
        ("y: [a\n    .b, c]\n", "y: [a.b, c]\n"),
        ("y: (a\n    .0)\n", "y: (a.0)\n"),
        ("y: (a\n    .[i])\n", "y: (a.[i])\n"),
        ("y: (not a\n    .b)\n", "y: (not a.b)\n"),
        ("y: (1 + a\n    .b)\n", "y: (1 + a.b)\n"),
        ("y: (a -- why\n\n    -- and\n    .b)\n", "y: (a.b)\n"),
        (
            "f():\n    y: g(a\n        .b)\n    return\n",
            "f():\n    y: g(a.b)\n    return\n",
        ),
    ] {
        assert!(!parse(single).flawed, "{single:?}");
        same_as_one_line(broken, single);
    }
}

#[test]
fn a_dot_case_on_its_own_line_is_the_next_item() {
    for source in ["y: f(a\n    .B)\n", "y: [a\n    .B]\n"] {
        let list = elements(&value(source).1);
        assert_eq!(list.len(), 2, "{source:?}");
        assert!(matches!(list[1], Expr::Case { .. }), "{source:?}");
    }
    flawed("y: (a\n    .B)\n");
}

#[test]
fn a_leading_dot_needs_a_value_before_it() {
    for source in [
        "y: (\n    .b)\n",
        "y: f(a,\n    .b)\n",
        "y: (a +\n    .b)\n",
    ] {
        flawed(source);
    }
}

/// The Lua case. A parenthesis on the next line is never a call inside a delimiter: in a group
/// it is a flaw, in an argument list the next argument, at the same indentation the next
/// statement. Only an indented line outside delimiters (D1) makes it a call.
#[test]
fn a_parenthesis_on_the_next_line_is_never_a_call_inside_a_delimiter() {
    flawed("y: (f\n    (1))\n");

    let arguments = elements(&value("y: g(f\n    (1))\n").1);
    assert_eq!(arguments.len(), 2, "arguments: f, (1)");

    assert_eq!(items("y: f\n(1)\n").0.len(), 2, "statements: f; (1)");
    same_as_one_line("y: f\n    (1)\n", "y: f(1)\n");
}

// `return` followed by a line break (JS restricted productions).

#[test]
fn a_return_value_may_continue_onto_a_deeper_line() {
    same_as_one_line(
        "f() Int:\n    return\n        1\n",
        "f() Int:\n    return 1\n",
    );
    // A dedent ends the body, so the value becomes the next top-level item.
    assert_eq!(
        items("f() Int:\n    return\n1\n").0,
        ["f() Int:\n    return", "1"]
    );
}

// Two expressions on one line (Gleam accepts `1 + 1 1 + 1`).

#[test]
fn two_expressions_on_one_line_are_a_flaw() {
    flawed("run:\n    1 + 1 1 + 1\n    return\n");
    flawed("y: 1 + 1 1 + 1\n");
}

// Unclosed delimiter (Swift reports a missing `,` and a circular reference): see
// `unclosed_delimiters.rs`.

// Where a body may begin (Go's brace rule, Odin's blank line before `{`).

#[test]
fn a_blank_line_between_header_and_body_is_allowed() {
    assert_eq!(
        items("f():\n\n    return\n"),
        (vec!["f():\n\n    return".into()], false)
    );
    assert_eq!(items("f():\n\n\n    x: 1\n\n    return\n").0.len(), 1);
}

#[test]
fn the_body_colon_may_not_start_a_line_at_the_header_indentation() {
    flawed("f()\n:\n    return\n");
    same_as_one_line("f()\n    :\n    return\n", "f() :\n    return\n");
}

// What a deeper line is when it is not a continuation.

#[test]
fn after_a_token_that_introduces_a_body_a_deeper_line_is_the_body() {
    let body = |source: &str| statements(source).0;
    assert_eq!(body("f():\n    -3\n    return\n"), ["-3", "return"]);
    assert_eq!(body("f():\n    (g())\n    return\n"), ["(g())", "return"]);
    assert_eq!(
        body("f():\n    for i in 0 to 4 do\n        -i\n    return\n").len(),
        2
    );
    assert_eq!(body("f():\n    when a\n        -1\n    return\n").len(), 2);
}

#[test]
fn members_after_has_stay_members() {
    let file = parser::parse_strict("T has Copy\n    x Int\n    y Int\n").unwrap();
    let Item::Type(declaration) = &file.items[0].value else {
        panic!("type")
    };
    let ast::TypeBody::Has(members) = &declaration.body.value else {
        panic!("has")
    };
    let fields = members
        .iter()
        .filter(|member| matches!(member.value, ast::TypeMember::Binding(_)));
    assert_eq!(fields.count(), 2);
    assert!(!parse("T has Copy\n    x Int\n    _y Int\n").flawed);
    same_as_one_line(
        "T has Copy\n    and Numeric\n    x Int\n",
        "T has Copy and Numeric\n    x Int\n",
    );
    same_as_one_line(
        "T has Copy and\n    Numeric\n    x Int\n",
        "T has Copy and Numeric\n    x Int\n",
    );
}

#[test]
fn match_arms_parse_alike_whether_or_not_they_continue() {
    same_as_one_line(
        "r: when x is A then 1\n    or B then 2\n    else 3\n",
        "r: when x is\n    A then 1\n    or B then 2\n    else 3\n",
    );
    assert!(!parse("r: when x\n    is A then 1\n    else 3\n").flawed);
    assert!(!parse("r: when x is A or\n    .B then 1\n    else 3\n").flawed);
}

// Gin's earlier continuations, now instances of the one rule.

#[test]
fn an_else_continues_only_when_indented_under_its_conditional() {
    assert!(matches!(
        value("y: when a then 1\n    else 2\n").1,
        Expr::Conditional(_)
    ));
    assert!(matches!(
        value("y: when a\n    then 1 else 2\n").1,
        Expr::Conditional(_)
    ));
    flawed("y: when a then 1\nelse 2\n");
}
