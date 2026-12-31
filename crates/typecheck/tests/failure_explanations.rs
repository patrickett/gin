//! A failure says which claim or name it is about, why, and what to change.
#[path = "support/said.rs"]
mod said;
use diagnostic::RelatedSpan;
use said::said;
use typecheck::{Limits, SourceCheckFailure, check_module_diagnostic};

fn fail(text: &str) -> SourceCheckFailure {
    let file = parser::parse_strict(text).expect("parses");
    let failure =
        check_module_diagnostic("explained", &file, &[], Limits::default()).expect_err("fails");
    assert!(
        said(&failure).is_supported(),
        "an error needs a fix or evidence: {failure:?}"
    );
    failure
}

fn message(failure: &SourceCheckFailure) -> String {
    said(failure).message
}

fn culprit<'a>(text: &'a str, failure: &SourceCheckFailure) -> &'a str {
    &text[failure.culprit.expect("a culprit").to_range()]
}

#[test]
fn an_unproved_claim_is_quoted_with_the_place_that_makes_it() {
    let text = "f(value in 0 to 16) out in 0 to 16 where out > 0:\n    return value\n";
    let failure = fail(text);
    assert_eq!(message(&failure), "`out > 0` is not shown to always hold");
    assert_eq!(
        said(&failure).help_on_span.as_deref(),
        Some("`out` is only known to be in 0 to 16")
    );
    let explained = said(&failure);
    let RelatedSpan { span, label } = &explained.related()[0];
    assert_eq!(
        (&text[span.to_range()], label.as_str()),
        ("out > 0", "claimed here")
    );
    assert!(said(&failure).help.unwrap().contains("`where value > 0`"));
}

#[test]
fn the_advice_an_unproved_claim_gives_is_accepted() {
    let text =
        "f(value in 0 to 16 where value > 0) out in 0 to 16 where out > 0:\n    return value\n";
    let file = parser::parse_strict(text).expect("parses");
    check_module_diagnostic("explained", &file, &[], Limits::default()).expect("checks");
}

#[test]
fn an_unmet_requirement_is_said_in_the_names_of_both_sides() {
    let text = "pick(a in 0 to 9, b in 0 to 9 where b > a) in 0 to 9:\n    return b\n\nmain(x in 0 to 9, y in 0 to 9) in 0 to 9:\n    return pick(x, y)\n";
    let failure = fail(text);
    assert_eq!(
        message(&failure),
        "`pick` requires `b > a`, which is not shown to hold here"
    );
    assert_eq!(
        said(&failure).help_on_span.as_deref(),
        Some("`a` is `x`, `b` is `y`")
    );
    assert_eq!(said(&failure).related()[0].label, "required here");
}

#[test]
fn an_unknown_name_is_named_and_a_near_one_is_suggested() {
    let text = "f(count in 0 to 9) in 0 to 9:\n    return cuont(count)\n";
    let failure = fail(text);
    assert_eq!(message(&failure), "there is no `cuont` in scope");
    assert_eq!(culprit(text, &failure), "cuont");
    assert_eq!(
        said(&failure).help.as_deref(),
        Some("`count` has a similar name")
    );

    let far = fail("f(count in 0 to 9) in 0 to 9:\n    return missing\n");
    assert_eq!(message(&far), "there is no `missing` in scope");
    assert_eq!(
        said(&far).help.as_deref(),
        Some("declare it, or import it from the module that has it")
    );
}

#[test]
fn an_unknown_type_is_only_compared_with_types() {
    let text = "f(a Countr, count in 0 to 9) in 0 to 9:\n    return 1\n\nCounter has n in 0 to 9\n";
    let failure = fail(text);
    assert_eq!(message(&failure), "there is no type `Countr` in scope");
    assert_eq!(culprit(text, &failure), "Countr");
    assert_eq!(
        said(&failure).help.as_deref(),
        Some("`Counter` has a similar name")
    );
}

/// `text` fails with `claim`, at `at`, and `related` are the other places it shows.
fn explained(text: &str, claim: &str, at: &str, related: &[(&str, &str)]) {
    let failure = fail(text);
    assert_eq!(message(&failure), claim, "{text}");
    assert_eq!(culprit(text, &failure), at, "{text}");
    let explained = said(&failure);
    let shown: Vec<_> = explained
        .related()
        .iter()
        .map(|place| (&text[place.span.to_range()], place.label.as_str()))
        .collect();
    assert_eq!(shown, related, "{text}");
}

const POINT: &str = "Point has\n    x in 0 to 9\n    y in 0 to 9\n\n";
const BOX: &str =
    "Box has\n    n in 0 to 9\n    drop(self):\n        self is Box(n)\n        return\n\n";

#[test]
fn a_value_that_does_not_fit_shows_where_its_type_is_declared() {
    explained(
        "f(n in 0 to 9) in 0 to 5:\n    n\n",
        "a number in 0 to 5 is expected here, but this is a number in 0 to 9",
        "n",
        &[("in 0 to 5", "the result is declared here")],
    );
    explained(
        "f(n in 0 to 9) in 0 to 9:\n    k in 0 to 5: 1\n    k :: 9\n    k\n",
        "a number in 0 to 5 is expected here, but this is the number 9",
        "9",
        &[("in 0 to 5", "`k` is declared here")],
    );
    explained(
        "g(a in 0 to 3) in 0 to 3: a\n\nf(n in 0 to 9) in 0 to 3:\n    g(n)\n",
        "a number in 0 to 3 is expected here, but this is a number in 0 to 9",
        "n",
        &[("a in 0 to 3", "`g` declares it here")],
    );
    explained(
        &format!("{POINT}f(n in 0 to 20) Point:\n    Point(x: n, y: 1)\n"),
        "a number in 0 to 9 is expected here, but this is a number in 0 to 20",
        "n",
        &[("x in 0 to 9", "the field is declared here")],
    );
}

#[test]
fn a_local_that_does_not_fit_is_not_blamed_on_the_result() {
    explained(
        "f(n in 0 to 9) in 0 to 5:\n    k in 0 to 5: n\n    k\n",
        "a number in 0 to 5 is expected here, but this is a number in 0 to 9",
        "n",
        &[("in 0 to 5", "`k` is declared here")],
    );
}

#[test]
fn a_call_with_the_wrong_number_of_arguments_counts_them() {
    let declared = "g(a in 0 to 9, b in 0 to 9) in 0 to 9: a\n\nf(n in 0 to 9) in 0 to 9:\n    ";
    let place = [("(a in 0 to 9, b in 0 to 9)", "declared here")];
    for (call, given) in [
        ("g", "none is given"),
        ("g(n)", "1 is given"),
        ("g(n, n, n)", "3 are given"),
    ] {
        explained(
            &format!("{declared}{call}\n"),
            &format!("`g` takes 2 arguments, but {given}"),
            call,
            &place,
        );
    }
}

#[test]
fn a_record_made_with_the_wrong_fields_names_them() {
    let place = [("Point", "declared here")];
    for (made, claim, at) in [
        (
            "Point(x: n)",
            "`Point` is made without a value for `y`",
            "Point(x: n)",
        ),
        ("Point(x: n, z: n)", "`Point` has no field `z`", "z: n"),
        ("Point(x: n, x: n)", "the field `x` is given twice", "x: n"),
        ("Point(n, n)", "`Point` has no field `n`", "n"),
    ] {
        let text = format!("{POINT}f(n in 0 to 9) Point:\n    {made}\n");
        explained(&text, claim, at, &place);
    }
}

#[test]
fn a_missing_member_is_not_reported_as_a_missing_name() {
    let text = format!("{POINT}f(q Point) in 0 to 9:\n    q.go(1)\n");
    let place = [("q Point", "`q` is `Point`")];
    explained(&text, "`Point` has no method `go`", "q.go(1)", &place);
    let text = format!("{POINT}f(q Point) in 0 to 9:\n    q.z\n");
    explained(&text, "`Point` has no field `z`", "q.z", &[]);
    assert_eq!(
        said(&fail(&text)).help.as_deref(),
        Some("its fields are `x`, `y`")
    );
}

#[test]
fn a_condition_and_an_operator_say_what_they_need() {
    let text = "f(n in 0 to 9) in 0 to 9:\n    when n then 1 else 2\n";
    let claim = "this is not a condition";
    explained(text, claim, "n", &[]);
    let text = format!("{POINT}f(q Point) in 0 to 9:\n    q + 1\n");
    explained(&text, "`Point` has no `+`", "q + 1", &[]);
}

#[test]
fn a_moved_value_shows_where_it_went() {
    for (body, moved, used) in [
        ("    q: p\n    p.drop\n    q.drop\n    1\n", "p", "p"),
        ("    p is Box(n)\n    p.drop\n    n\n", "p", "p"),
        (
            "    when n > 3\n        p.drop\n    else\n        p.drop\n    p.drop\n    1\n",
            "p",
            "p",
        ),
        ("    p.drop\n    p.n\n", "p", "p.n"),
    ] {
        let given = if body.contains("Box(n)") {
            ""
        } else {
            ", n in 0 to 9"
        };
        let text = format!("{BOX}f(p Box{given}) in 0 to 9:\n{body}");
        explained(
            &text,
            "`p` was already moved",
            used,
            &[(moved, "moved here")],
        );
        let failure = fail(&text);
        let (to, from) = (failure.culprit.unwrap(), said(&failure).related()[0].span);
        assert!(from.to_range().start < to.to_range().start, "{text}");
    }
}

#[test]
fn a_moved_slot_shows_where_it_went() {
    let text = format!(
        "{BOX}f(p Box, q Box):\n    a: [p, q]\n    x: a.[0]\n    y: a.[0]\n    x.drop\n    y.drop\n    return\n"
    );
    let place = [("a.[0]", "moved here")];
    explained(&text, "slot 0 of `a` was already moved", "a.[0]", &place);
}

#[test]
fn a_move_in_a_loop_is_said_to_happen_again() {
    let text = format!("{BOX}f(p Box) in 0 to 9:\n    for i in 0 to 3 do\n        p.drop\n    1\n");
    let claim = "a loop runs this again, and by then the value is gone";
    explained(&text, claim, "p", &[]);
}

#[test]
fn a_linear_value_left_over_is_named() {
    let text = format!("{BOX}f(p Box) in 0 to 9:\n    1\n");
    let claim = "`p` is linear, and still here when the function returns";
    explained(&text, claim, "1", &[("p Box", "it takes `Box` here")]);
}

#[test]
fn a_method_without_self_is_not_called_on_a_value() {
    let text = "Point has\n    x in 0 to 9\n    origin() Point: Point(x: 0)\n\nf(q Point) Point:\n    q.origin()\n";
    let claim = "`Point.origin` takes no `self`, so it is not called on a value";
    assert_eq!(message(&fail(text)), claim);
}

#[test]
fn a_value_left_over_in_a_loop_or_a_branch_is_named() {
    let bound = [("b", "bound here")];
    for (body, last, place) in [
        (
            "    for i in 0 to 3 do\n        b: Box(n: 1)\n        i + 1\n    1\n",
            "i + 1",
            "a pass of this loop",
        ),
        (
            "    when n > 3\n        b: Box(n: 1)\n    1\n",
            "Box(n: 1)",
            "a branch of this `when`",
        ),
    ] {
        let text = format!("{BOX}f(n in 0 to 9) in 0 to 9:\n{body}");
        let said = format!("`b` is linear, and still here when {place} ends");
        explained(&text, &said, last, &bound);
    }
}

#[test]
fn a_requirement_nothing_can_meet_is_said_of_its_parameter() {
    let text = "f(n in 0 to 9 where > 9) in 0 to 9:\n    n\n";
    let claim = "no value of `n` can meet everything required of it here";
    explained(text, claim, "in 0 to 9 where > 9", &[]);
    let label = said(&fail(text)).help_on_span;
    assert_eq!(label.as_deref(), Some("it is at most a number in 0 to 9"));
}

#[test]
fn a_name_declared_again_shows_the_first() {
    explained(
        "f(n in 0 to 9, n in 0 to 9) in 0 to 9:\n    1\n",
        "`n` is declared twice",
        "n",
        &[("n", "first declared here")],
    );
    explained(
        "f(n in 0 to 9) in 0 to 9:\n    n: 3\n    n\n",
        "`n` is already declared",
        "n",
        &[("n in 0 to 9", "first declared here")],
    );
}

#[test]
fn a_place_that_cannot_be_written_or_taken_says_why() {
    explained(
        "f(n in 0 to 9) in 0 to 9:\n    k := 3\n    k :: 4\n    k\n",
        "`k` cannot be changed",
        "k",
        &[("k", "bound here")],
    );
    explained(
        &format!("{BOX}f(p ref Box) Box:\n    p\n"),
        "`p` is only lent to this function, so it cannot be moved or ended here",
        "p",
        &[("p ref Box", "lent here")],
    );
    let text =
        format!("{BOX}f(p Box) in 0 to 9:\n    q: p\n    q :: Box(n: 1)\n    q.drop\n    1\n");
    assert_eq!(
        said(&fail(&text)).help.as_deref(),
        Some("end or move `q` first")
    );
}

#[test]
fn a_number_no_arm_takes_is_named() {
    let text = "f(n in 0 to 2) in 0 to 9:\n    when n is\n        0 then 1\n        1 then 2\n";
    let failure = fail(text);
    assert_eq!(
        message(&failure),
        "the number is in 0 to 2, and no arm takes 2"
    );
    let advised = format!("{text}        2 then 3\n");
    let file = parser::parse_strict(&advised).expect("parses");
    check_module_diagnostic("explained", &file, &[], Limits::default()).expect("checks");
}

#[test]
fn a_number_outside_a_named_range_says_what_the_type_holds() {
    let small = "#unrestricted\nSmall is in 0 to 9\n\n";
    let declared = ("Small", "`Small` is declared here");
    explained(
        &format!("{small}f() Small: 99\n"),
        "`Small` holds a number in 0 to 9, but this is the number 99",
        "99",
        &[declared, ("Small", "the result is declared here")],
    );
    explained(
        &format!("{small}g(s Small) in 0 to 9: 1\n\nf(n in 0 to 20) in 0 to 9:\n    g(n)\n"),
        "`Small` holds a number in 0 to 9, but this is a number in 0 to 20",
        "n",
        &[declared, ("s Small", "`g` declares it here")],
    );
}

#[test]
fn a_record_whose_claim_is_not_met_quotes_the_claim() {
    let text = "Pair has\n    a in 0 to 9\n    b in 0 to 9 where > a\n\nf(n in 0 to 9) Pair:\n    Pair(a: n, b: 3)\n";
    explained(
        text,
        "`Pair` requires `b > a` of its fields, which is not shown to hold here",
        "Pair(a: n, b: 3)",
        &[("Pair", "required here")],
    );
    assert_eq!(
        said(&fail(text)).help_on_span.as_deref(),
        Some("`a` is a number in 0 to 9, `b` is the number 3")
    );
}

#[test]
fn a_type_without_its_arguments_counts_them() {
    let failure = fail("Held(t) has x t\n\nf(p Held) in 0 to 9: 1\n");
    assert_eq!(
        message(&failure),
        "`Held` takes 1 type argument, but none is given"
    );
}

#[test]
fn a_body_that_ends_in_a_binding_gives_no_result() {
    let text = "f(value in 0 to 16) in 0 to 16:\n    alias := value\n";
    let claim = "the body of `f` ends without giving its result";
    let place = [("in 0 to 16", "the result is declared here")];
    explained(text, claim, "value", &place);
}

fn accepted(text: &str) {
    let file = parser::parse_strict(text).expect("parses");
    check_module_diagnostic("explained", &file, &[], Limits::default())
        .unwrap_or_else(|failure| panic!("{text}: {failure:?}"));
}

#[test]
fn a_program_that_follows_the_advice_is_accepted() {
    let point = "P has\n    x in 0 to 9\n    y in 0 to 9\n";
    let cases = [
        (
            "f(a ref [0 to 9; 4], i in 0 to 9) in 0 to 9:\n    a.[i]\n",
            "test it first, as in `when index < length`",
            "f(a ref [0 to 9; 4], i in 0 to 9) in 0 to 9:\n    when i < 4 then a.[i] else 0\n",
        ),
        (
            "f(a in 0 to 9, b in 0 to 9) in 0 to 9:\n    a / b\n",
            "test it first, as in `when b > 0`",
            "f(a in 0 to 9, b in 0 to 9) in 0 to 9:\n    when b > 0 then a / b else 0\n",
        ),
        (
            "f(n in 0 to 9) in 0 to 9:\n    g(x in 0 to 9) in 0 to 9: x\n    g(n)\n",
            "declare it outside this function",
            "g(x in 0 to 9) in 0 to 9: x\nf(n in 0 to 9) in 0 to 9:\n    g(n)\n",
        ),
        (
            "f(a ref [0 to 9; 4]) in 0 to 9:\n    for x in a do\n        when x > 3 return x\n    0\n",
            "loop over the numbers of its slots instead, which may `return`",
            "f(a ref [0 to 9; 4]) in 0 to 9:\n    for i in 0 to 3 do\n        when a.[i] > 3 return a.[i]\n    0\n",
        ),
        (
            "f(n in 0 to 9, m in 0 to 9) in 0 to 9:\n    when n > 1 and m > 1 or n > 5 then 1 else 0\n",
            "put one of the conditions in a `when` inside the other",
            "f(n in 0 to 9, m in 0 to 9) in 0 to 9:\n    when n > 5 then 1 else when n > 1 and m > 1 then 1 else 0\n",
        ),
    ];
    for (refused, advice, followed) in cases {
        assert_eq!(
            said(&fail(refused)).help.as_deref(),
            Some(advice),
            "{refused}"
        );
        accepted(followed);
    }
    let few = fail(&format!("{point}f(p P) in 0 to 9:\n    p is (x)\n    x\n"));
    assert_eq!(message(&few), "`P` has x, y");
    assert_eq!(
        said(&few).help.as_deref(),
        Some("name every field, or end with `...`")
    );
    accepted(&format!(
        "{point}f(p P) in 0 to 9:\n    p is (x, ...)\n    x\n"
    ));
}

#[test]
fn a_type_that_holds_itself_is_located_and_named() {
    let nodes = "Node has\n    next Node\n    n in 0 to 9\n";
    for text in [nodes, "A is B\nB is A\n"] {
        let failure = fail(text);
        assert!(message(&failure).contains("holds itself, directly or through other types"));
        assert!(["Node", "A"].contains(&culprit(text, &failure)), "{text}");
    }
    accepted("#unrestricted\nNode has\n    next in 0 to 9\n    n in 0 to 9\n");
}

#[test]
fn a_repeated_mark_is_not_called_a_repeated_name() {
    let entries = "#entry\na() in 0 to 1: 0\n#entry\nb() in 0 to 1: 0\n";
    assert_eq!(
        said(&fail(entries)).help.as_deref(),
        Some("mark only one of them")
    );
    let twice = "#unrestricted\n#unrestricted\nByte is in 0 to 255\n";
    assert_eq!(
        said(&fail(twice)).help.as_deref(),
        Some("remove one of the two")
    );
}

#[test]
fn an_unknown_type_is_named_wherever_a_type_is_written() {
    for text in [
        "f(a ref Missing) in 0 to 1: 1\n",
        "f(a ref [Missing; 2]) in 0 to 1: 1\n",
        "P has\n    x Missing\n",
        "f() in 0 to 9: #size(Missing)\n",
    ] {
        let failure = fail(text);
        assert_eq!(
            message(&failure),
            "there is no type `Missing` in scope",
            "{text}"
        );
        assert_eq!(culprit(text, &failure), "Missing", "{text}");
    }
}

#[test]
fn what_is_said_of_a_failure_recovered_from_is_not_said_of_the_next() {
    let text =
        "f(a ref [0 to 9; 4], n in 0 to 9) in 0 to 9:\n    when missing(n) > 2 then a.[n] else 0\n";
    let failure = fail(text);
    assert_eq!(message(&failure), "there is no `missing` in scope");
    assert_eq!(culprit(text, &failure), "missing");
}

#[test]
fn what_needs_itself_says_so_where_it_is_declared() {
    let text = "b: b\n";
    explained(text, "`b` is worked out from itself", "b", &[]);
    let text = "down(n in 0 to 9) in 0 to 9: down(n)\n";
    let claim = "`down` calls itself, which is not supported";
    explained(text, claim, "down", &[]);
    let text = "even(n in 0 to 9) in 0 to 1: odd(n)\nodd(n in 0 to 9) in 0 to 1: even(n)\n";
    let claim = "`even` needs `odd`, which leads back to `even`";
    explained(text, claim, "even", &[("odd", "part of the same circle")]);
}

#[test]
fn what_is_written_in_the_wrong_place_says_what_goes_there() {
    let body = |line: &str| format!("f(n in 0 to 9) in 0 to 9:\n    {line}\n    n\n");
    for (text, claim, at) in [
        (
            "n\n".to_owned(),
            "only declarations stand at the top of a file",
            "n",
        ),
        (
            body("1(n)"),
            "this is neither a function nor a type, so it is not called",
            "1",
        ),
        (
            body("for i in n do\n        ()"),
            "a loop goes over a range, an array or a sequence, and this is a number in 0 to 9",
            "n",
        ),
        (
            body("a: [1, ()]"),
            "an array holds one type, not both the number 1 and nothing (`()`)",
            "[1, ()]",
        ),
        (body("a: #size()"), "`#size` takes one type", "#size"),
        (
            body("a: when n is .Some then 1 else 2"),
            "a number in 0 to 9 has no cases to tell apart",
            "n",
        ),
        (
            "R is in 9 to 0 or .None\n".to_owned(),
            "9 to 0 holds no number: it ends before it starts",
            "9 to 0",
        ),
        (
            "g(a in 0 to 9) in 0 to 9: a\nf(n in 0 to 9) in 0 to 9: g(a: n)\n".to_owned(),
            "a function takes its arguments in order, without names",
            "a: n",
        ),
        (
            "f(n in 0 to 9 where n) in 0 to 9: n\n".to_owned(),
            "a comparison is expected here",
            "n",
        ),
    ] {
        let failure = fail(&text);
        assert_eq!(message(&failure), claim, "{text}");
        assert_eq!(culprit(&text, &failure), at, "{text}");
        assert!(said(&failure).help.is_some(), "{text}");
    }
}

#[test]
fn an_element_changed_in_place_is_told_the_form_that_works() {
    let text = |line: &str| format!("f(n in 0 to 9):\n    a: [1, 2, 3]\n    {line}\n");
    let failure = fail(&text("a.[0] +: 1"));
    assert_eq!(message(&failure), "an element is not changed in place yet");
    let file = parser::parse_strict(&text("a.[0] :: a.[0] + 1")).expect("parses");
    check_module_diagnostic("explained", &file, &[], Limits::default()).expect("checks");
}

#[test]
fn an_entry_mark_above_a_value_never_marks_the_function_before_it() {
    let text = "first(n in 0 to 9) in 0 to 9: n\n\n#entry\nlimit := 4\n";
    let claim = "`#entry` marks a function, and `limit` is a value";
    explained(text, claim, "limit", &[]);
}

#[test]
fn a_claim_that_reads_through_a_type_that_holds_itself_says_so() {
    let failure = fail("Holder has\n    cell Holder where cell.cell._used = 1\n");
    assert_eq!(
        message(&failure),
        "this claim reads into a type that is not worked out yet"
    );
}

#[test]
fn only_the_numbers_an_error_is_about_are_told() {
    let known = |text: &str| said(&fail(text)).known;
    assert_eq!(
        known("f(a in 0 to 9, b in 0 to 8, c in 0 to 7) in 0 to 9:\n    d: b\n    a / d\n")
            .as_deref(),
        Some("0 <= b <= 8; 0 <= d <= 8; d = b")
    );
    assert_eq!(known("f(a in 0 to 9) in 0 to 1: 5\n"), None);
    assert_eq!(known("f(a in 0 to 9) in 0 to 1: a\n"), None);
    assert_eq!(
        known("f(a in 0 to 9, b in 0 to 9) r in 0 to 9 where r > 0:\n    a\n").as_deref(),
        Some("r = a")
    );
}

#[test]
fn what_had_only_general_advice_now_says_what_is_true_of_it() {
    let about = |text: &str| {
        let said = said(&fail(text));
        (said.message, said.help_on_span, said.help)
    };
    let id = "FileId is in 0 to 255\nFileId has\n    close(self): return\n\n";
    assert_eq!(
        about(&format!("{id}peek(id ref FileId) in 0 to 255: id.value\n")),
        (
            "the number a `FileId` holds is private to it".to_owned(),
            Some("only the methods of `FileId` use it".to_owned()),
            None
        )
    );
    assert_eq!(
        about("five() in 0 to 9: 5\n#entry\n"),
        (
            "`#entry` marks the function after it, and none follows".to_owned(),
            None,
            Some("put `#entry` on the line before a function".to_owned())
        )
    );
    let held = "Token has\n    n in 0 to 9\n    end(self):\n        self is Token(n)\n\nL is .Held(Token) or .None\n\n";
    let lost = about(&format!(
        "{held}f(l L) in 0 to 1: when l is\n    .None then 1\n    else 0\n"
    ));
    assert_eq!(lost.2.as_deref(), Some("end it or move it before then"));
}
