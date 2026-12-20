//! A binding that holds a loan is bound as its loan says: `h ref T := x` is never rebound and
//! nothing changes through it, `h mut T: x` is written through to `x`. A place is lent `mut` only
//! where `::` could assign it: its root is a `:` local or a `mut` parameter.
use typecheck::{Limits, SourceCheckError, SourceCheckFailure, check_file_diagnostic};

fn run(text: &str) -> Result<(), SourceCheckFailure> {
    let file = parser::parse_strict(text).expect("strict fixture");
    check_file_diagnostic(&file, Limits::default()).map(|_| ())
}

fn accepted(text: &str) {
    if let Err(failure) = run(text) {
        panic!("{text}: {failure:?}");
    }
}

fn refused(text: &str, error: SourceCheckError) -> String {
    let failure = run(text).expect_err(text);
    assert_eq!(failure.error, error, "{text}: {:?}", failure.detail);
    failure.detail.unwrap_or_default()
}

const BASE: &str = "\
#unrestricted
Count is in 0 to 9
#unrestricted
P has
  x Count
  y Count
#unrestricted
Address is in 0 to 4096
View has
  data mut Count
#unrestricted
Peek has
  data ref Count
look(p ref P): return
bump(p mut P): return
tick(c mut Count): return
first(p ref P) ref Count: p.x
pick(p mut P) mut Count: p.x
";

fn function(header: &str, body: &str) -> String {
    let body: String = body.lines().map(|line| format!("  {line}\n")).collect();
    format!("{BASE}{header}:\n{body}  return\n")
}

fn go(body: &str) -> String {
    function("go(n in 0 to 9)", &format!("x: P(x: 1, y: 2)\n{body}"))
}

#[test]
fn a_ref_binding_is_bound_with_colon_equals_and_nothing_changes_through_it() {
    accepted(&go("h ref P := x\nlook(h)\nlook(x)\n"));
    accepted(&go("h ref Count := x.y\nlook(x)\n"));
    refused(
        &go("h ref P := x\nh :: P(x: 3, y: 4)\n"),
        SourceCheckError::Immutable,
    );
    refused(&go("h ref P := x\nh.x :: 3\n"), SourceCheckError::Immutable);
    refused(
        &go("h ref P := x\nbump(h)\n"),
        SourceCheckError::BorrowConflict,
    );
}

#[test]
fn a_ref_binding_bound_with_colon_is_refused() {
    for body in ["h ref P: x\nlook(h)\n", "h ref Count: x.x\n"] {
        let message = refused(&go(body), SourceCheckError::Type);
        assert!(
            message.contains("`h` is a `ref` borrow")
                && message
                    .contains("write `h ref P := x` for the loan, or `h: deref x` for a copy")
                || message.contains(
                    "write `h ref Count := x.x` for the loan, or `h: deref x.x` for a copy"
                ),
            "{body}: {message}"
        );
    }
}

#[test]
fn a_mut_binding_is_bound_with_colon_and_written_through() {
    accepted(&go(
        "h mut P: x\nh.x :: 3\nh :: P(x: 4, y: 5)\nbump(h)\nlook(x)\n",
    ));
    accepted(&go("h mut Count: x.y\nh :: 3\ntick(h)\nlook(x)\n"));
}

#[test]
fn a_mut_binding_bound_with_colon_equals_is_refused() {
    for body in ["h mut P := x\nbump(h)\n", "h mut Count := x.x\n"] {
        let message = refused(&go(body), SourceCheckError::Type);
        assert!(
            message.contains("`h` is a `mut` borrow")
                && message.contains("given back unchanged it is a `ref` that also keeps others from reading: bind it with `:`, or write `h ref "),
            "{body}: {message}"
        );
    }
}

#[test]
fn a_binding_with_no_written_type_is_bound_as_the_loan_it_is_given() {
    let message = refused(&go("c: first(x)\n"), SourceCheckError::Type);
    assert!(
        message.contains("`c` is given a `ref` borrow by `first(x)`")
            && message
                .contains("write `c := first(x)` for the loan, or `c: deref first(x)` for a copy"),
        "{message}"
    );
    accepted(&go("c := first(x)\nlook(x)\n"));
    let message = refused(&go("c := pick(x)\n"), SourceCheckError::Type);
    assert!(
        message.contains("`c` is given a `mut` borrow by `pick(x)`")
            && message.contains("bind it with `:`"),
        "{message}"
    );
    accepted(&go("c: pick(x)\nc :: 4\nlook(x)\n"));
}

#[test]
fn an_address_viewed_is_bound_as_its_view() {
    let view = |operator: &str, kind: &str| {
        format!(
            "{BASE}#unchecked\ngo(address Address):\n  view{operator}address as {kind} [Count; 1]\n  return\n"
        )
    };
    accepted(&view(" := ", "ref"));
    accepted(&view(": ", "mut"));
    let message = refused(&view(" := ", "mut"), SourceCheckError::Type);
    assert!(
        message.contains("`view` is given a `mut` borrow") && message.contains("bind it with `:`"),
        "{message}"
    );
    let message = refused(&view(": ", "ref"), SourceCheckError::Type);
    assert!(
        message.contains("`view` is given a `ref` borrow")
            && message.contains("write `view := address as ref [Count; 1]`"),
        "{message}"
    );
}

#[test]
fn a_place_is_lent_mut_where_it_could_be_assigned() {
    accepted(&go("bump(x)\ntick(x.y)\n"));
    accepted(&function("go(p mut P)", "bump(p)\ntick(p.x)"));
    for (header, body, said) in [
        (
            "go(n in 0 to 9)",
            "x := P(x: 1, y: 2)\nbump(x)",
            "`x` is bound with `:=`, so it cannot be lent where `mut` is declared: bind `x` with `:`",
        ),
        (
            "go(n in 0 to 9)",
            "x := P(x: 1, y: 2)\ntick(x.y)",
            "`x.y` is part of `x`, and `x` is bound with `:=`",
        ),
        (
            "go(p P)",
            "bump(p)",
            "`p` is a parameter that is not `mut`, so it cannot be lent where `mut` is declared",
        ),
        (
            "go(p P)",
            "tick(p.x)",
            "`p.x` is part of `p`, and `p` is a parameter that is not `mut`",
        ),
        (
            "go(n in 0 to 9)",
            "y: 3 as Count\nw := View(data: y)\ntick(w.data)",
            "`w.data` is part of `w`, and `w` is bound with `:=`",
        ),
    ] {
        let text = function(header, body);
        let message = refused(&text, SourceCheckError::Immutable);
        assert!(message.contains(said), "{text}: {message}");
    }
    refused(
        &function("go(p ref P)", "bump(p)"),
        SourceCheckError::BorrowConflict,
    );
}

#[test]
fn a_place_is_lent_mut_through_a_result_a_binding_or_a_field_only_where_it_could_be_assigned() {
    let fixed = "x := P(x: 1, y: 2)\n";
    for body in ["h mut P: x\n", "h mut Count: x.y\n", "w: View(data: x.y)\n"] {
        let message = refused(
            &function("go(n in 0 to 9)", &format!("{fixed}{body}")),
            SourceCheckError::Immutable,
        );
        assert!(message.contains("bound with `:=`"), "{body}: {message}");
    }
    let lent = format!("{BASE}give(p P) mut Count: p.x\n");
    let message = refused(&lent, SourceCheckError::Immutable);
    assert!(message.contains("`p.x` is part of `p`"), "{message}");
    accepted(&format!("{BASE}give(p mut P) mut Count: p.x\n"));
}

#[test]
fn a_record_that_holds_a_loan_is_a_value_replaced_whole() {
    accepted(&function(
        "go(n in 0 to 9)",
        "y := 3 as Count\nz := 4 as Count\nw: Peek(data: y)\nw :: Peek(data: z)",
    ));
    let text = function(
        "go(n in 0 to 9)",
        "y := 3 as Count\nz := 4 as Count\nw: Peek(data: y)\nw.data :: z",
    );
    refused(&text, SourceCheckError::Immutable);
    let text = function(
        "go(n in 0 to 9)",
        "y: 3 as Count\nz: 4 as Count\nw: View(data: y)\nw is View(_)\nw :: View(data: z)\nw is View(_)",
    );
    accepted(&text);
}

const CELLS: &str = "\
Cell has n in 0 to 9
Pair has
  a Cell
  b Cell
eat(c Cell):
  c is Cell(n)
  return
look(c ref Cell): return
";

#[test]
fn a_mut_parameter_is_a_colon_local_and_every_other_parameter_a_colon_equals_one() {
    for convention in ["", " ref", " end"] {
        for body in [
            "p :: Pair(a: Cell(n: 1), b: Cell(n: 2))",
            "p.a :: Cell(n: 1)",
        ] {
            let text = format!("{CELLS}go(p{convention} Pair):\n  {body}\n  return\n");
            refused(&text, SourceCheckError::Immutable);
        }
    }
    let count = "#unrestricted\nCount is in 0 to 9\n#unrestricted\nP has\n  x Count\n";
    accepted(&format!(
        "{count}go(p mut P):\n  p :: P(x: 1)\n  p.x :: 2\n  return\n"
    ));
    for convention in ["", " ref"] {
        for body in ["p :: P(x: 1)", "p.x :: 2"] {
            let text = format!("{count}go(p{convention} P):\n  {body}\n  return\n");
            refused(&text, SourceCheckError::Immutable);
        }
    }
}

fn emptied(body: &str) -> Result<(), SourceCheckFailure> {
    let body: String = body.lines().map(|line| format!("  {line}\n")).collect();
    run(&format!(
        "{CELLS}go(x mut Pair, f in 0 to 1):\n{body}  return\n"
    ))
}

#[test]
fn a_value_moved_out_of_a_mut_binding_is_put_back_before_the_binding_ends() {
    for body in [
        "h mut Pair: x\nh is Pair(a, b)\neat(a)\neat(b)\nh :: Pair(a: Cell(n: 1), b: Cell(n: 2))\n",
        "h mut Cell: x.a\neat(h)\nh :: Cell(n: 1)\nlook(h)\n",
        "h mut Cell: x.b\nh is Cell(n)\nh :: Cell(n: n)\n",
    ] {
        if let Err(failure) = emptied(body) {
            panic!("{body}: {failure:?}");
        }
    }
}

#[test]
fn a_mut_binding_left_empty_is_refused_on_every_exit() {
    for body in [
        "h mut Cell: x.a\neat(h)\n",
        "h mut Pair: x\nh is Pair(a, b)\neat(a)\neat(b)\n",
        "h mut Cell: x.a\neat(h)\nwhen f = 0 then return\nh :: Cell(n: 1)\n",
    ] {
        let failure = emptied(body).expect_err(body);
        assert_eq!(failure.error, SourceCheckError::MoveOutOfBorrow, "{body}");
        let message = failure.detail.unwrap_or_default();
        assert!(message.contains("still empty here"), "{body}: {message}");
    }
    for body in [
        "h mut Cell: x.a\neat(h)\nlook(h)\nh :: Cell(n: 1)\n",
        "h mut Cell: x.a\neat(h)\nlook(x.a)\nh :: Cell(n: 1)\n",
    ] {
        let failure = emptied(body).expect_err(body);
        assert!(
            matches!(
                failure.error,
                SourceCheckError::UseAfterMove | SourceCheckError::BorrowConflict
            ),
            "{body}: {failure:?}"
        );
    }
}
