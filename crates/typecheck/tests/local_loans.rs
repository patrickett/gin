//! Local loans: `v ref P: x` / `v mut P: x` borrow `x` for as long as the handle `v` is in scope,
//! instead of being a plain alias of `x`.
use typecheck::{CheckedSourceFile, Limits, SourceCheckError, check_file};

fn check(text: &str) -> Result<CheckedSourceFile, SourceCheckError> {
    let file = parser::parse_strict(text).expect("strict loan fixture");
    check_file(&file, Limits::default())
}

const BASE: &str = "\
P has x in 0 to 9
look(p ref P): return
pick(p ref P) ref P: p
poke(p mut P): return
eat(p P):
  p is P(x)
  return
";

/// `x` is a linear record. `body` runs in a block of its own, so every handle it makes is gone
/// when `x` is eaten afterwards. (`poke` first makes the block start and end in the same state,
/// which a one-sided `when` requires.)
fn go(body: &str) -> String {
    let inner: String = body.lines().map(|line| format!("    {line}\n")).collect();
    format!(
        "{BASE}go(flag in 0 to 1):\n  x: P(x: 3)\n  poke(x)\n  when flag = 0 then\n{inner}  eat(x)\n  return\n"
    )
}

fn accepts(body: &str) {
    let source = go(body);
    assert!(check(&source).is_ok(), "{body}: {:?}", check(&source));
}

fn rejects(body: &str, error: SourceCheckError) {
    assert_eq!(check(&go(body)), Err(error), "{body}");
}

#[test]
fn the_alias_hole_is_closed() {
    // `v` used to be another name for `x`, so eating `v` ended `x`, and `x` could be changed
    // while `v` was still looked at.
    rejects("v ref P := x\neat(v)\n", SourceCheckError::MoveOutOfBorrow);
    rejects(
        "v ref P := x\npoke(x)\nlook(v)\n",
        SourceCheckError::BorrowConflict,
    );
    rejects(
        "v mut P: x\npoke(x)\npoke(v)\n",
        SourceCheckError::BorrowConflict,
    );
}

#[test]
fn a_live_handle_forbids_moving_or_ending_its_source() {
    for kind in ["ref P :=", "mut P:"] {
        rejects(
            &format!("v {kind} x\neat(x)\nlook(v)\n"),
            SourceCheckError::BorrowConflict,
        );
    }
}

#[test]
fn a_live_handle_forbids_writing_its_source() {
    for kind in ["ref P :=", "mut P:"] {
        let source = go(&format!("v {kind} x\nx.x :: 4\nlook(v)\n"));
        assert_eq!(
            check(&source),
            Err(SourceCheckError::BorrowConflict),
            "{kind}"
        );
    }
}

#[test]
fn a_live_handle_forbids_lending_its_source_mut() {
    rejects(
        "v ref P := x\npoke(x)\nlook(v)\n",
        SourceCheckError::BorrowConflict,
    );
    rejects(
        "v mut P: x\npoke(x)\nlook(v)\n",
        SourceCheckError::BorrowConflict,
    );
}

#[test]
fn an_exclusive_handle_forbids_reading_its_source() {
    rejects(
        "v mut P: x\nlook(x)\nlook(v)\n",
        SourceCheckError::BorrowConflict,
    );
    // Reading `x` through its own handle is the point of the handle.
    accepts("v mut P: x\nlook(v)\npoke(v)\n");
}

#[test]
fn two_exclusive_handles_conflict() {
    rejects(
        "a mut P: x\nb mut P: x\nlook(a)\nlook(b)\n",
        SourceCheckError::BorrowConflict,
    );
}

#[test]
fn an_exclusive_and_a_shared_handle_conflict_in_either_order() {
    rejects(
        "a mut P: x\nb ref P := x\nlook(a)\nlook(b)\n",
        SourceCheckError::BorrowConflict,
    );
    rejects(
        "a ref P := x\nb mut P: x\nlook(a)\nlook(b)\n",
        SourceCheckError::BorrowConflict,
    );
}

#[test]
fn shared_handles_coexist_and_leave_the_source_readable() {
    accepts("a ref P := x\nb ref P := x\nlook(a)\nlook(b)\nlook(x)\nlook(a)\n");
}

#[test]
fn a_shared_handle_cannot_be_written_through_or_lent_exclusively() {
    assert_eq!(
        check(&go("v ref P := x\nv.x :: 4\n")),
        Err(SourceCheckError::Immutable)
    );
    rejects("v ref P := x\npoke(v)\n", SourceCheckError::BorrowConflict);
    // An exclusive handle can be written through and lent on.
    let through = go("v mut P: x\nv.x :: 4\npoke(v)\nlook(v)\n");
    assert!(check(&through).is_ok(), "{:?}", check(&through));
}

#[test]
fn a_handle_to_a_field_keeps_the_whole_root_from_being_taken_apart() {
    // `look(x.b)` is fine (a different field: see `field_loans.rs`); destructuring `x` while
    // `v` still borrows `x.a` is not.
    let source = format!(
        "{BASE}Pair has\n  a P\n  b P\n\
         go():\n  x: Pair(a: P(x: 1), b: P(x: 2))\n  v mut P: x.a\n  look(x.b)\n  poke(v)\n  x is Pair(a, b)\n  look(v)\n  eat(a)\n  eat(b)\n  return\n"
    );
    assert_eq!(check(&source), Err(SourceCheckError::BorrowConflict));
    let unread = source.replace("  look(v)\n", "");
    assert!(check(&unread).is_ok(), "{:?}", check(&unread));
}

#[test]
fn the_loan_ends_with_the_scope_that_holds_the_handle() {
    for kind in ["ref P :=", "mut P:"] {
        let source = format!(
            "{BASE}go(flag in 0 to 1):\n  x: P(x: 3)\n  poke(x)\n  when flag = 0 then\n    v {kind} x\n    look(v)\n  poke(x)\n  eat(x)\n  return\n"
        );
        assert!(check(&source).is_ok(), "{kind}: {:?}", check(&source));
        // Inside the scope the loan is still held.
        let inside = format!(
            "{BASE}go(flag in 0 to 1):\n  x: P(x: 3)\n  poke(x)\n  when flag = 0 then\n    v {kind} x\n    poke(x)\n    look(v)\n  eat(x)\n  return\n"
        );
        assert_eq!(
            check(&inside),
            Err(SourceCheckError::BorrowConflict),
            "{kind}"
        );
    }
}

#[test]
fn a_borrow_of_a_local_cannot_be_returned() {
    let escaped = format!("{BASE}bad() ref P:\n  x: P(x: 1)\n  x\n");
    assert_eq!(check(&escaped), Err(SourceCheckError::BorrowEscape));
    // A handle held in a name is a borrow too; it cannot be moved out as the result.
    let named = format!("{BASE}bad() P:\n  x: P(x: 1)\n  v ref P := x\n  v\n");
    assert!(check(&named).is_err());
}

// A `ref` binding is never given another place, so no borrow outlives its source through one;
// a view record replaced whole can be (`borrowing_types.rs`).
#[test]
fn a_ref_binding_is_never_given_another_place() {
    let source = format!(
        "{BASE}go(flag in 0 to 1):\n  a: P(x: 1)\n  outer ref P := a\n  when flag = 0 then\n    inner: P(x: 2)\n    outer :: pick(inner)\n    eat(inner)\n  eat(a)\n  return\n"
    );
    assert_eq!(check(&source), Err(SourceCheckError::Immutable));
}

#[test]
fn a_borrow_cannot_be_stored_in_a_parameter() {
    // The parameter is declared to hold a `P`, so it is given a value and a handle is not one.
    // A view of a local stored there escapes instead (`borrowing_types.rs`).
    let source = format!(
        "{BASE}go(slot mut P):\n  x: P(x: 1)\n  v ref P := x\n  slot :: v\n  eat(x)\n  return\n"
    );
    assert_eq!(check(&source), Err(SourceCheckError::MoveOutOfBorrow));
}

#[test]
fn a_borrowed_parameter_can_be_lent_again_through_a_handle() {
    let source = format!(
        "{BASE}pass(p ref P):\n  v ref P := p\n  look(v)\n  look(p)\n  return\nexclusive(p mut P):\n  v mut P: p\n  poke(v)\n  return\n"
    );
    assert!(check(&source).is_ok(), "{:?}", check(&source));
    let shared_to_exclusive = format!("{BASE}bad(p ref P):\n  v mut P: p\n  poke(v)\n  return\n");
    assert_eq!(
        check(&shared_to_exclusive),
        Err(SourceCheckError::BorrowConflict)
    );
}

#[test]
fn a_handle_of_a_number_is_a_copy_with_no_owner_to_lend() {
    let source = "\
#unrestricted
Count is in 0 to 9
Stats has count Count
count_of(value ref Stats) Count:
  seen ref Count := value.count
  deref seen
";
    assert!(check(source).is_ok(), "{:?}", check(source));
}
