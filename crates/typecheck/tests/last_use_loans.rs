//! A loan ends where the last local holding it is last read, on every path from there, not where
//! the local's block ends: the place it is lent from may be read, lent, moved or ended again, and
//! a place lent `mut` holds what the local held. A local read again later keeps its loan, through
//! a loop's later passes too, and a local that owes an ending holds its loans until it is ended.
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
