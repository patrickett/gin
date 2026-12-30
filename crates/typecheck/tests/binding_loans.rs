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
                && message.contains("write `h ref P := x` for the loan, or `h P: x` for a copy")
                || message.contains(
                    "write `h ref Count := x.x` for the loan, or `h Count: x.x` for a copy"
                ),
            "{body}: {message}"
        );
    }
    accepted(&go("h P: x\nlook(h)\nlook(x)\n"));
    accepted(&go("h Count: x.x\n"));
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
            && message.contains(
                "write `c := first(x)` for the loan, or give `c` its type without `ref` for a copy"
            ),
        "{message}"
    );
    accepted(&go("c := first(x)\nlook(x)\n"));
    accepted(&go("c Count: first(x)\nlook(x)\n"));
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
        "y: 3 as Count\nz: 4 as Count\nw: View(data: y)\nw is View(...)\nw :: View(data: z)\nw is View(...)",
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

fn left_empty(body: &str, name: &str) {
    let failure = emptied(body).expect_err(body);
    assert_eq!(failure.error, SourceCheckError::MoveOutOfBorrow, "{body}");
    let message = failure.detail.unwrap_or_default();
    let expected = format!(
        "`{name}` was moved out of and is still empty here: put a value back with `{name} :: ...` before leaving"
    );
    assert_eq!(message, expected, "{body}");
}

// The binding left empty is named, not the place it borrows; a `mut` parameter emptied itself
// is named as before.
#[test]
fn a_mut_binding_left_empty_is_refused_on_every_exit() {
    for body in [
        "h mut Cell: x.a\neat(h)\n",
        "h mut Pair: x\nh is Pair(a, b)\neat(a)\neat(b)\n",
        "h mut Cell: x.a\neat(h)\nwhen f = 0 return\nh :: Cell(n: 1)\n",
    ] {
        left_empty(body, "h");
    }
    left_empty("x is Pair(a, b)\neat(a)\neat(b)\n", "x");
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

// A local given a copy of what a `ref` parameter holds owns that copy: as a `:` local it may be
// lent `mut`, while the parameter itself and its fields never are.
#[test]
fn a_copy_of_what_a_ref_parameter_holds_is_a_local_of_its_own() {
    accepted(&function("go(p ref P)", "x P: p\nbump(x)\ny: p.x\ntick(y)"));
    accepted(&function("go(p ref P)", "x: p\nbump(x)\ntick(x.y)"));
    refused(
        &function("go(p ref P)", "x := p\nbump(x)"),
        SourceCheckError::Immutable,
    );
    refused(
        &function("go(p ref P)", "tick(p.x)"),
        SourceCheckError::BorrowConflict,
    );
}

// A `mut` binding holds a value whenever it ends, however the place it borrows is used after.
#[test]
fn a_mut_binding_left_empty_is_refused_when_what_it_borrows_is_never_used_again() {
    for body in [
        "y: Cell(n: 2)\nh mut Cell: y\neat(h)\n",
        "y: Pair(a: Cell(n: 1), b: Cell(n: 2))\nh mut Cell: y.a\neat(h)\n",
        "when f = 0\n  y: Cell(n: 2)\n  h mut Cell: y\n  eat(h)\n",
    ] {
        left_empty(body, "h");
    }
}

// A `mut` binding emptied and filled again inside one branch, or emptied before a `when` and
// filled in each of its branches, holds a value after the `when`. Filled on one path only, it is
// still empty on the other.
#[test]
fn a_mut_binding_is_filled_again_in_a_branch() {
    for body in [
        "when f = 0\n  h mut Cell: x.a\n  eat(h)\n  h :: Cell(n: 1)\n",
        "h mut Cell: x.a\nwhen f = 0\n  eat(h)\n  h :: Cell(n: 1)\nlook(h)\n",
        "h mut Pair: x\nwhen f = 0\n  h is Pair(a, b)\n  eat(a)\n  eat(b)\n  h :: Pair(a: Cell(n: 1), b: Cell(n: 2))\n",
        "h mut Cell: x.a\neat(h)\nwhen f = 0\n  h :: Cell(n: 1)\nelse\n  h :: Cell(n: 2)\nlook(h)\n",
        "h mut Pair: x\nh is Pair(a, b)\neat(a)\neat(b)\nwhen f = 0\n  h :: Pair(a: Cell(n: 1), b: Cell(n: 2))\nelse\n  h :: Pair(a: Cell(n: 3), b: Cell(n: 4))\n",
        "y: Cell(n: 2)\nwhen f = 0\n  h mut Cell: y\n  eat(h)\n  h :: Cell(n: 3)\neat(y)\n",
    ] {
        if let Err(failure) = emptied(body) {
            panic!("{body}: {failure:?}");
        }
    }
    for body in [
        "h mut Cell: x.a\neat(h)\nwhen f = 0\n  h :: Cell(n: 1)\n",
        "h mut Cell: x.a\neat(h)\nwhen f = 0\n  k: 1\nelse\n  h :: Cell(n: 1)\n",
        "h mut Cell: x.a\nwhen f = 0\n  eat(h)\n",
        "when f = 0\n  h mut Cell: x.a\n  eat(h)\n",
    ] {
        left_empty(body, "h");
    }
}

// A pass of a loop ends what it bound, so a `mut` binding it made holds a value by then.
#[test]
fn a_mut_binding_made_in_a_loop_pass_is_filled_before_the_pass_ends() {
    for bound in ["2", "100"] {
        let pass = |body: &str| {
            let body: String = body.lines().map(|line| format!("    {line}\n")).collect();
            run(&format!(
                "{CELLS}go(x mut Pair, n in 0 to {bound}):\n  for i in 0 to n do\n{body}  return\n"
            ))
        };
        if let Err(failure) = pass("h mut Cell: x.a\neat(h)\nh :: Cell(n: 1)\n") {
            panic!("{bound}: {failure:?}");
        }
        let failure = pass("h mut Cell: x.a\neat(h)\n").expect_err(bound);
        assert_eq!(failure.error, SourceCheckError::MoveOutOfBorrow, "{bound}");
        assert!(
            failure
                .detail
                .unwrap_or_default()
                .starts_with("`h` was moved out of"),
            "{bound}"
        );
    }
}

// A place filled whole through a `mut` binding holds a new value, which is lent to the binding
// as the old one was; and a place given a value another way while the binding was empty is not
// filled again through it.
#[test]
fn a_place_filled_whole_through_a_mut_binding_stays_lent_to_it() {
    for (body, error) in [
        (
            "y: Cell(n: 2)\nh mut Cell: y\neat(h)\nh :: Cell(n: 3)\nlook(y)\nlook(h)\neat(y)\n",
            SourceCheckError::BorrowConflict,
        ),
        (
            "y: Cell(n: 2)\nh mut Cell: y\neat(h)\nh :: Cell(n: 3)\neat(y)\nlook(h)\n",
            SourceCheckError::BorrowConflict,
        ),
        (
            "y: Cell(n: 2)\nwhen f = 0\n  h mut Cell: y\n  eat(h)\n  y :: Cell(n: 4)\n  h :: Cell(n: 3)\neat(y)\n",
            SourceCheckError::OverwriteLinear,
        ),
    ] {
        let failure = emptied(body).expect_err(body);
        assert_eq!(failure.error, error, "{body}: {:?}", failure.detail);
    }
}

const HOLDERS: &str = "\
poke(c mut Cell): return
#unrestricted
Peek has data ref Cell
View has data mut Cell
Both has
  r ref Cell
  m mut Cell
done(b Both):
  b is Both(r, m)
  return
";

/// `go`, whose `y` and `z` are lent inside a branch, `inner`, by a record that ends with the
/// branch, and used again after it, `after`.
fn lent_inside(result: &str, inner: &str, after: &str) -> String {
    let inner: String = inner.lines().map(|line| format!("    {line}\n")).collect();
    let after: String = after.lines().map(|line| format!("  {line}\n")).collect();
    format!(
        "{CELLS}{HOLDERS}go(n in 0 to 1, m in 0 to 1){result}:\n  y: Cell(n: 1)\n  z: Cell(n: 2)\n  when m = 0\n{inner}{after}"
    )
}

// A record given a new loan in one branch holds either loan after the `when`: each place either
// end lends stays lent to it until it is last read, as the stronger kind where the ends lend a
// place differently, and a place a `mut` loan may have written is not known after it.
#[test]
fn a_record_given_a_new_loan_in_a_branch_keeps_every_place_lent() {
    let after = "eat(y)\neat(z)";
    for lent in [
        "w: Peek(data: y)\nwhen n = 0\n    w :: Peek(data: z)\n",
        "w: Peek(data: y)\nwhen n = 0\n  look(y)\nelse\n  w :: Peek(data: z)\n",
    ] {
        accepted(&lent_inside(
            "",
            &format!("{lent}look(y)\nlook(z)\nlook(w.data)"),
            after,
        ));
        for (inner, rest) in [
            ("eat(y)", "eat(z)"),
            ("eat(z)", "eat(y)"),
            ("poke(y)", after),
            ("poke(z)", after),
        ] {
            refused(
                &lent_inside("", &format!("{lent}{inner}\nlook(w.data)"), rest),
                SourceCheckError::BorrowConflict,
            );
        }
        for inner in ["poke(y)", "poke(z)"] {
            accepted(&lent_inside("", &format!("{lent}{inner}"), after));
        }
        accepted(&lent_inside(" in 1 to 1", lent, "y is Cell(k)\neat(z)\nk"));
    }
    let view = "w: View(data: y)\nwhen n = 0\n  w is View(d)\n  w :: View(data: z)\n";
    accepted(&lent_inside("", view, after));
    for inner in ["look(y)", "look(z)"] {
        refused(
            &lent_inside("", &format!("{view}{inner}\nlook(w.data)"), after),
            SourceCheckError::BorrowConflict,
        );
        accepted(&lent_inside("", &format!("{view}{inner}"), after));
    }
    let unknown = lent_inside(
        " in 1 to 1",
        &format!("{view}look(w.data)"),
        "y is Cell(k)\neat(z)\nk",
    );
    refused(&unknown, SourceCheckError::Type);
    accepted(&lent_inside(" in 1 to 1", view, "y is Cell(k)\neat(z)\nk"));
    accepted(&lent_inside(" in 0 to 9", view, "y is Cell(k)\neat(z)\nk"));
    let both = "w: Both(r: y, m: z)\nwhen n = 0\n  done(w)\n  w :: Both(r: z, m: y)\n";
    accepted(&lent_inside(
        "",
        &format!("{both}done(w)\nlook(y)\nlook(z)"),
        after,
    ));
    for inner in ["look(y)", "look(z)"] {
        refused(
            &lent_inside("", &format!("{both}{inner}\ndone(w)"), after),
            SourceCheckError::BorrowConflict,
        );
    }
}

const PARTS: &str = "\
#unrestricted
Byte is in 0 to 255
Bytes has
  n in 0 to 1000
  data mut [Byte; n]
Two has
  a mut [Byte; 4]
  b mut [Byte; 4]
Look has
  data ref [Byte; 4]
Own has
  t Token
  k in 0 to 9
Token has
  n in 0 to 9
  end(self):
    self is Token(n)
    return
fill(d mut [Byte; 4]):
  d.[0] :: 1
  return
poke(t mut Token): return
";

#[test]
fn a_mut_field_taken_out_by_a_pattern_is_lent_on() {
    for tail in [
        "f(o Two):\n  o is Two(a, b)\n  fill(a)\n  fill(b)\n  return\n",
        "f(o Two) Two:\n  o is Two(a, b)\n  Two(a: b, b: a)\n",
        "#unrestricted\nShort has ()\nf(o Bytes) Two or Short:\n  o is Bytes(n, data)\n  when n >= 9 return Two(a: data.[0; 4], b: data.[4; 4])\n  Short()\n",
        "f(x mut [Byte; 9]):\n  o := Two(a: x.[0; 4], b: x.[4; 4])\n  o is Two(a, b)\n  fill(a)\n  return\n",
    ] {
        accepted(&format!("{PARTS}{tail}"));
    }
}

#[test]
fn a_field_that_is_not_mut_or_is_still_lent_is_not_lent_mut_from_a_pattern() {
    for (tail, error) in [
        (
            "f(o Own):\n  o is Own(t, k)\n  poke(t)\n  t.end\n",
            SourceCheckError::Immutable,
        ),
        (
            "f(l Look):\n  l is Look(data)\n  fill(data)\n  return\n",
            SourceCheckError::BorrowConflict,
        ),
        (
            "f(o Two, y mut [Byte; 4]):\n  o is Two(a, b)\n  a :: y\n  return\n",
            SourceCheckError::Immutable,
        ),
        (
            "f(o Two) Two:\n  o is Two(a, b)\n  Two(a: a, b: a)\n",
            SourceCheckError::BorrowConflict,
        ),
        (
            "#unrestricted\nShort has ()\nf(o Bytes) Two or Short:\n  o is Bytes(n, data)\n  when n >= 9 return Two(a: data.[0; 4], b: data.[3; 4])\n  Short()\n",
            SourceCheckError::BorrowConflict,
        ),
    ] {
        refused(&format!("{PARTS}{tail}"), error);
    }
}

const CASES: &str = "\
#unrestricted
Byte is in 0 to 255
Lent is .Some(mut [Byte; 4]) or .None
Read is .Some(ref [Byte; 4]) or .None
";

#[test]
fn a_union_case_holds_a_borrow() {
    for body in [
        "keep(b mut [Byte; 4]) Lent: Lent.Some(b)\n",
        "set(m Lent):\n    when m is .Some(v)\n        v.[1] :: 9\n    return\n",
        "get(m Read) in 0 to 255:\n    when m is .Some(v) return v.[1]\n    0\n",
    ] {
        accepted(&format!("{CASES}{body}"));
    }
}

#[test]
fn a_borrow_in_a_union_case_is_kept_as_any_other() {
    for (body, error) in [
        (
            "keep(n in 0 to 9) Lent:\n    x [Byte; 4]: [0; 4]\n    Lent.Some(x)\n",
            SourceCheckError::BorrowEscape,
        ),
        (
            "keep(b ref [Byte; 4]) Lent: Lent.Some(b)\n",
            SourceCheckError::BorrowConflict,
        ),
        (
            "set(m Read):\n    when m is .Some(v)\n        v.[1] :: 9\n    return\n",
            SourceCheckError::Immutable,
        ),
        (
            "twice(b mut [Byte; 4]):\n    m: Lent.Some(b)\n    k: Lent.Some(b)\n    when m is .Some(v)\n        v.[1] :: 9\n    when k is .Some(v)\n        v.[1] :: 9\n    return\n",
            SourceCheckError::BorrowConflict,
        ),
        (
            "copy(m Lent):\n    k: m\n    j: m\n    when k is .Some(v)\n        v.[1] :: 9\n    when j is .Some(v)\n        v.[1] :: 9\n    return\n",
            SourceCheckError::UseAfterMove,
        ),
    ] {
        refused(&format!("{CASES}{body}"), error);
    }
}

#[test]
fn a_record_written_through_still_borrows_the_place_it_was_lent() {
    use typecheck::SourceCheckError::{BorrowConflict, Unproved};
    let base = "#unrestricted\nCount is in 0 to 200\nView has\n    count mut Count\n\
        set(count mut Count):\n    count :: 9\n    return\n\
        end(view View):\n    view is View(count)\n    return\n\
        small(count Count where count <= 5): return\n\
        run() in 0 to 255:\n    x Count: 0\n    m: View(count: x)\n";
    for (body, expected) in [
        ("    m.count :: 5\n    m.count :: 9\n    x\n", Ok(())),
        (
            "    m.count :: 5\n    end(m)\n    x :: 3\n    small(x)\n    x\n",
            Ok(()),
        ),
        (
            "    m.count :: 5\n    x :: 3\n    m.count :: 9\n    small(x)\n    x\n",
            Err(BorrowConflict),
        ),
        (
            "    set(m.count)\n    x :: 3\n    m.count :: 9\n    small(x)\n    x\n",
            Err(BorrowConflict),
        ),
        (
            "    m.count :: 5\n    y: x\n    m.count :: 9\n    y\n",
            Err(BorrowConflict),
        ),
        (
            "    m.count :: 9\n    end(m)\n    small(x)\n    x\n",
            Err(Unproved),
        ),
    ] {
        let file = parser::parse_strict(&format!("{base}{body}")).unwrap();
        let checked = typecheck::check_file(&file, typecheck::Limits::default()).map(|_| ());
        assert_eq!(checked, expected, "{body}");
    }
}

#[test]
fn a_lent_element_is_held_and_what_was_known_of_it_is_forgotten() {
    use typecheck::SourceCheckError::{BorrowConflict, Unproved};
    let base = "#unrestricted\nCount is in 0 to 200\n\
        small(count Count where count <= 5): return\n\
        run() in 0 to 255:\n    q [Count; 3]: [1; 3]\n    e mut Count: q.[1]\n";
    for (body, expected) in [
        (
            "    e :: 9\n    q.[1] :: 3\n    small(q.[1])\n    0\n",
            Ok(()),
        ),
        ("    e :: 9\n    small(q.[1])\n    0\n", Err(Unproved)),
        ("    q.[1] :: 3\n    e :: 9\n    0\n", Err(BorrowConflict)),
        ("    y: q.[1]\n    e :: y\n    0\n", Err(BorrowConflict)),
    ] {
        let file = parser::parse_strict(&format!("{base}{body}")).unwrap();
        let checked = typecheck::check_file(&file, typecheck::Limits::default()).map(|_| ());
        assert_eq!(checked, expected, "{body}");
    }
}
