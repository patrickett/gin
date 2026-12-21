//! A loan ends where the last local holding it is last read, on every path from there, not where
//! the local's block ends: the place it is lent from may be read, lent, moved or ended again, and
//! a place lent `mut` holds what the local held. A local read again later keeps its loan, through
//! a loop's later passes too, and a local that owes an ending holds its loans until it is ended.
//! What a loop forgets of a local never includes its loans, and what the loop may have written
//! through a `mut` one is forgotten in the place it is lent from.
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
Cell has n Count
#unrestricted
P has
  x Count
  y Count
#unrestricted
Peek has
  data ref Cell
Lent has
  data ref Cell
  kept Cell
View has
  data mut Cell
look(c ref Cell) in 0 to 9: c.n
eat(c Cell) in 0 to 9:
  c is Cell(n)
  n
first(c ref Cell) ref Count: c.n
pick(c mut Cell) mut Count: c.n
peek(p ref P) in 0 to 9: p.x
poke(p mut P): return
";

fn indented(body: &str) -> String {
    body.lines().map(|line| format!("  {line}\n")).collect()
}

/// `read` gives back the last line of `body`, with `y` a `Cell` holding `n`.
fn read(body: &str) -> String {
    format!(
        "{BASE}read(n in 0 to 9) in 0 to 45:\n  y: Cell(n: n)\n{}",
        indented(body)
    )
}

/// `go` gives back the last line of `body` in `result`, with `x` a `P` that may be copied.
fn go(result: &str, body: &str) -> String {
    format!(
        "{BASE}go(n in 0 to 9) in {result}:\n  x: P(x: n, y: 2)\n{}",
        indented(body)
    )
}

#[test]
fn a_place_lent_mut_is_free_again_after_the_holders_last_read() {
    accepted(&format!(
        "{BASE}read(n in 0 to 9) in 0 to 18:\n  y: Cell(n: n)\n  h mut Cell: y\n  a := look(h)\n  a + eat(y)\n"
    ));
    accepted(&read("h mut Cell: y\nh.n :: 3\na := look(y)\na + eat(y)\n"));
    let message = refused(
        &read("h mut Cell: y\na := look(h)\nb := eat(y)\na + b + look(h)\n"),
        SourceCheckError::BorrowConflict,
    );
    assert!(message.contains("`y`"), "{message}");
}

#[test]
fn a_mut_loan_then_a_ref_loan_then_a_move_each_wait_only_for_the_holders_before() {
    accepted(&read(
        "h mut Cell: y\nh.n :: 3\nr ref Cell := y\na := look(r)\na + eat(y)\n",
    ));
    refused(
        &read("h mut Cell: y\nr ref Cell := y\na := look(r)\na + look(h) + eat(y)\n"),
        SourceCheckError::BorrowConflict,
    );
    refused(
        &read("h mut Cell: y\nh.n :: 3\nr ref Cell := y\nb := eat(y)\nb + look(r)\n"),
        SourceCheckError::BorrowConflict,
    );
}

#[test]
fn several_ref_loans_then_a_mut_loan_wait_for_every_ref_holder() {
    accepted(&read(
        "r ref Cell := y\ns ref Cell := y\na := look(r) + look(s)\nh mut Cell: y\nh.n :: 4\na + eat(y)\n",
    ));
    refused(
        &read(
            "r ref Cell := y\ns ref Cell := y\na := look(r)\nh mut Cell: y\nh.n :: 4\na + look(s) + eat(y)\n",
        ),
        SourceCheckError::BorrowConflict,
    );
}

#[test]
fn a_holder_read_in_one_branch_frees_the_place_where_no_path_reads_it_again() {
    accepted(&read(
        "h ref Cell := y\na in 0 to 9: 0\nwhen n > 3 then\n  a :: look(h)\na + eat(y)\n",
    ));
    accepted(&read(
        "h ref Cell := y\na in 0 to 18: 0\nwhen n > 3 then\n  b := look(h)\n  a :: b + eat(y)\nelse\n  a :: eat(y)\na\n",
    ));
    refused(
        &read(
            "h ref Cell := y\na in 0 to 18: 0\nwhen n > 3 then\n  b := look(h)\n  a :: b + eat(y)\nelse\n  a :: eat(y)\na + look(h)\n",
        ),
        SourceCheckError::BorrowConflict,
    );
    refused(
        &read("h ref Cell := y\nwhen n > 3 then\n  b := eat(y)\nlook(h)\n"),
        SourceCheckError::BorrowConflict,
    );
}

#[test]
fn a_holder_read_in_a_loop_keeps_its_loan_for_every_pass_and_frees_the_place_after() {
    accepted(&read(
        "h ref Cell := y\na in 0 to 9: 0\nfor i in 0 to 2 do\n  a :: look(h)\na + eat(y)\n",
    ));
    accepted(&go(
        "0 to 9",
        "h ref P := x\na in 0 to 9: 0\nfor i in 0 to n do\n  a :: peek(h)\npoke(x)\na\n",
    ));
    refused(
        &go(
            "0 to 9",
            "h ref P := x\na in 0 to 9: 0\nfor i in 0 to 2 do\n  a :: peek(h)\n  poke(x)\na\n",
        ),
        SourceCheckError::BorrowConflict,
    );
    refused(
        &go(
            "0 to 9",
            "h ref P := x\na in 0 to 9: 0\nfor i in 0 to n do\n  a :: peek(h)\n  poke(x)\na\n",
        ),
        SourceCheckError::BorrowConflict,
    );
    accepted(&go(
        "0 to 9",
        "h ref P := x\na in 0 to 9: 0\nwhile a < 5 do\n  a :: peek(h)\npoke(x)\na\n",
    ));
}

#[test]
fn a_holder_read_after_its_place_is_moved_is_refused() {
    refused(
        &read("h ref Cell := y\nb := eat(y)\nb + look(h)\n"),
        SourceCheckError::BorrowConflict,
    );
    refused(
        &read("h mut Cell: y\nb := eat(y)\nb + look(h)\n"),
        SourceCheckError::BorrowConflict,
    );
    refused(
        &go("0 to 9", "h mut P: x\npoke(x)\npeek(h)\n"),
        SourceCheckError::BorrowConflict,
    );
}

#[test]
fn a_record_holding_a_loan_frees_the_place_after_its_last_read() {
    accepted(&read("w: Peek(data: y)\na := look(w.data)\na + eat(y)\n"));
    refused(
        &read("w: Peek(data: y)\nb := eat(y)\nb + look(w.data)\n"),
        SourceCheckError::BorrowConflict,
    );
    accepted(&read(
        "w: Lent(data: y, kept: Cell(n: 1))\nw is Lent(data, kept)\na := look(data) + eat(kept)\na + eat(y)\n",
    ));
    refused(
        &read("w: Lent(data: y, kept: Cell(n: 1))\na := look(w.data)\na + eat(y)\n"),
        SourceCheckError::BorrowConflict,
    );
}

#[test]
fn a_call_result_holding_a_loan_frees_the_place_after_its_last_read() {
    accepted(&read("r := first(y)\na := deref r\na + eat(y)\n"));
    refused(
        &read("r := first(y)\nb := eat(y)\nb + deref r\n"),
        SourceCheckError::BorrowConflict,
    );
    accepted(&read("r: pick(y)\nr :: 5\nlook(y) + eat(y)\n"));
    accepted(&format!(
        "{BASE}read(n in 0 to 9) in 0 to 0:\n  y: Cell(n: n)\n  eat(y) - n\n"
    ));
    refused(
        &format!(
            "{BASE}read(n in 0 to 9) in 0 to 0:\n  y: Cell(n: n)\n  r: pick(y)\n  r :: 5\n  eat(y) - n\n"
        ),
        SourceCheckError::Type,
    );
}

#[test]
fn a_holder_that_returns_early_frees_the_place_on_that_path() {
    accepted(&read(
        "h ref Cell := y\nwhen n > 5 then\n  return eat(y)\na := look(h)\na + eat(y)\n",
    ));
    refused(
        &read(
            "h ref Cell := y\nwhen n > 5 then\n  return eat(y) + look(h)\na := look(h)\na + eat(y)\n",
        ),
        SourceCheckError::BorrowConflict,
    );
}

#[test]
fn a_mut_binding_whose_last_use_moves_out_of_it_is_refused_unless_it_is_filled_again() {
    let message = refused(
        &read("h mut Cell: y\na := eat(h)\nb := a + 1\nb\n"),
        SourceCheckError::MoveOutOfBorrow,
    );
    assert!(
        message.contains("`h` was moved out of and is still empty here"),
        "{message}"
    );
    accepted(&read(
        "h mut Cell: y\na := eat(h)\nh :: Cell(n: 4)\na + eat(y)\n",
    ));
}

#[test]
fn a_place_lent_mut_holds_what_its_holder_left_when_the_holder_is_last_read() {
    accepted(&go("5 to 5", "h mut P: x\nh :: P(x: 5, y: 5)\nx.x\n"));
    accepted(&go("5 to 5", "h mut P: x\nh.x :: 5\nx.x\n"));
    accepted(&go("5 to 5", "h mut Count: x.y\nh :: 5\nx.y\n"));
    refused(
        &go(
            "0 to 0",
            "h mut P: x\nk := h.x\nh :: P(x: 5, y: 5)\nx.x - k\n",
        ),
        SourceCheckError::Type,
    );
    refused(
        &go("0 to 0", "h mut P: x\nk := h.x\nh.x :: 5\nx.x - k\n"),
        SourceCheckError::Type,
    );
}

/// `viewed` gives back the last line of `after` in `result`, run after a loop that may write the
/// `Cell` `y` holds through the view `w` any number of times.
fn viewed(result: &str, after: &str) -> String {
    format!(
        "{BASE}read(n in 0 to 9) in {result}:\n  y: Cell(n: 0)\n  w: View(data: y)\n  for i in 1 to n * 11 do\n    w.data.n :: 5\n{}",
        indented(after)
    )
}

#[test]
fn a_view_written_in_a_loop_keeps_its_loan_and_its_place_forgets_what_was_written() {
    refused(&viewed("0 to 0", "eat(y)\n"), SourceCheckError::Type);
    accepted(&viewed("0 to 9", "eat(y)\n"));
    accepted(&viewed("1 to 1", "w.data.n :: 1\neat(y)\n"));
    accepted(&viewed("0 to 9", "w is View(_)\neat(y)\n"));
    let message = refused(
        &viewed("1 to 1", "y.n :: 1\nw.data.n :: 9\neat(y)\n"),
        SourceCheckError::BorrowConflict,
    );
    assert!(message.contains("`y`"), "{message}");
    let counted = format!(
        "{BASE}read(n in 0 to 9) in 0 to 0:\n  y: Cell(n: 0)\n  w: View(data: y)\n  i: 0 as Count\n  while i < n do\n    w.data.n :: 5\n    i :: i + 1\n  eat(y)\n"
    );
    refused(&counted, SourceCheckError::Type);
    let peeked = format!(
        "{BASE}read(n in 0 to 9) in 0 to 18:\n  y: Cell(n: n)\n  p: Peek(data: y)\n  for i in 1 to n * 11 do\n    p :: Peek(data: y)\n  b := eat(y)\n  b + look(p.data)\n"
    );
    refused(&peeked, SourceCheckError::BorrowConflict);
    accepted(&peeked.replace(
        "  b := eat(y)\n  b + look(p.data)\n",
        "  a := look(p.data)\n  a + eat(y)\n",
    ));
}

#[test]
fn a_number_lent_mut_in_a_loop_stays_lent_while_its_holder_is_read_and_then_holds_what_it_left() {
    let counted = |result: &str, after: &str| {
        format!(
            "{BASE}read(n in 0 to 9) in {result}:\n  c: 0 as Count\n  h mut Count: c\n  for i in 1 to n * 11 do\n    h :: 5\n{}",
            indented(after)
        )
    };
    let message = refused(
        &counted("1 to 1", "c :: 1\nh :: 9\nc\n"),
        SourceCheckError::BorrowConflict,
    );
    assert!(message.contains("`c`"), "{message}");
    refused(&counted("0 to 0", "c\n"), SourceCheckError::Type);
    accepted(&counted("0 to 9", "c\n"));
    accepted(&counted("9 to 9", "h :: 9\nc\n"));
}

const DRAIN: &str = "\
Release has
  release(self)
#unrestricted
Byte is in 0 to 255
Byte has Release
  release(self): return
";

#[test]
fn a_view_held_across_a_loop_that_ends_an_array_keeps_its_loan() {
    let drained = |after: &str| {
        let after: String = after.lines().map(|line| format!("    {line}\n")).collect();
        format!(
            "{BASE}{DRAIN}Store(element has Release, count in 1 to 100) has\n  items [element; count]\n  drain(self) in 1 to 1:\n    y: Cell(n: 0)\n    w: View(data: y)\n    self is Store(items)\n    for item in items do\n      item.release\n{after}"
        )
    };
    accepted(&drained("w.data.n :: 1\neat(y)\n"));
    refused(
        &drained("y.n :: 1\nw.data.n :: 9\neat(y)\n"),
        SourceCheckError::BorrowConflict,
    );
}

#[test]
fn a_loop_pass_leaves_each_holder_lending_only_the_places_it_lent_when_the_pass_began() {
    let relent = |place: &str| {
        format!(
            "{BASE}read(n in 0 to 9) in 0 to 18:\n  y: Cell(n: 0)\n  z: Cell(n: 1)\n  w: View(data: y)\n  for i in 1 to n * 11 do\n    w is View(d)\n    w :: View(data: {place})\n  a := eat(z)\n  w.data.n :: 7\n  a + eat(y)\n"
        )
    };
    let message = refused(&relent("z"), SourceCheckError::BorrowConflict);
    assert!(
        message.contains("`w`") && message.contains("`z`"),
        "{message}"
    );
    accepted(&relent("y"));
    let counted = relent("z").replace(
        "  for i in 1 to n * 11 do\n",
        "  i: 0 as Count\n  while i < n do\n    i :: i + 1\n",
    );
    refused(&counted, SourceCheckError::BorrowConflict);
}

#[test]
fn a_record_written_while_a_field_of_it_is_lent_keeps_that_field_lent() {
    let message = refused(
        &go(
            "0 to 9",
            "r ref Count := x.y\nx.x :: 5\nx.y :: 7\nderef r\n",
        ),
        SourceCheckError::BorrowConflict,
    );
    assert!(message.contains("`x`"), "{message}");
    accepted(&go(
        "2 to 2",
        "r ref Count := x.y\nx.x :: 5\na := deref r\nx.y :: 7\na\n",
    ));
    accepted(&go("7 to 7", "q mut Count: x.y\nx.x :: 5\nq :: 7\nx.y\n"));
}

#[test]
fn a_record_a_loop_forgets_stays_lent_to_a_holder_read_in_a_later_pass_or_after_the_loop() {
    for head in ["while a < 5 do", "for i in 1 to n * 11 do"] {
        refused(
            &go(
                "0 to 18",
                &format!(
                    "h ref P := x\na in 0 to 9: 0\n{head}\n  a :: peek(h)\n  poke(x)\na + peek(h)\n"
                ),
            ),
            SourceCheckError::BorrowConflict,
        );
        accepted(&go(
            "0 to 9",
            &format!("h ref P := x\na in 0 to 9: 0\n{head}\n  a :: peek(h)\npoke(x)\na\n"),
        ));
    }
}
