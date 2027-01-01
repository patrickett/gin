//! Loans are on places, not whole roots: a loan on `x.a` does not block `x.b`, and two places
//! overlap exactly when one path is a prefix of the other.
use typecheck::{CheckedSourceFile, Limits, SourceCheckError, check_file};

fn check(text: &str) -> Result<CheckedSourceFile, SourceCheckError> {
    let file = parser::parse_strict(text).expect("strict loan fixture");
    check_file(&file, Limits::default())
}

const BASE: &str = "\
Cell has n in 0 to 9
Pair has
  a Cell
  b Cell
look(c ref Cell): return
poke(c mut Cell): return
eat(c Cell):
  c is Cell(n)
  return
";

/// `p` is a linear pair. `body` runs in a block of its own, so every handle it makes is gone when
/// `p` is taken apart afterwards.
fn go(body: &str) -> String {
    let inner: String = body.lines().map(|line| format!("    {line}\n")).collect();
    format!(
        "{BASE}go(flag in 0 to 1):\n  p: Pair(a: Cell(n: 1), b: Cell(n: 2))\n  when flag = 0\n{inner}  p is Pair(a, b)\n  eat(a)\n  eat(b)\n  return\n"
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
fn disjoint_fields_can_be_borrowed_exclusively_at_once() {
    accepts("h mut Cell: p.a\nk mut Cell: p.b\npoke(h)\npoke(k)\n");
}

#[test]
fn a_shared_and_an_exclusive_loan_on_different_fields_coexist() {
    accepts("h mut Cell: p.a\nk ref Cell := p.b\npoke(h)\nlook(k)\n");
    accepts("h ref Cell := p.a\nk mut Cell: p.b\nlook(h)\npoke(k)\n");
}

#[test]
fn a_call_can_lend_one_field_while_another_is_borrowed() {
    accepts("h mut Cell: p.a\nlook(p.b)\npoke(h)\n");
    accepts("h ref Cell := p.a\npoke(p.b)\nlook(h)\n");
}

#[test]
fn overlapping_places_still_conflict() {
    // The same field.
    rejects(
        "h mut Cell: p.a\nk ref Cell := p.a\npoke(h)\nlook(k)\n",
        SourceCheckError::BorrowConflict,
    );
    rejects(
        "h mut Cell: p.a\nk mut Cell: p.a\npoke(h)\npoke(k)\n",
        SourceCheckError::BorrowConflict,
    );
    rejects(
        "h ref Cell := p.a\nk mut Cell: p.a\nlook(h)\npoke(k)\n",
        SourceCheckError::BorrowConflict,
    );
}

#[test]
fn a_field_overlaps_the_whole_and_the_parts_inside_it() {
    // The whole against a part, either way round.
    rejects(
        "h mut Pair: p\nk ref Cell := p.b\npoke(h)\nlook(k)\n",
        SourceCheckError::BorrowConflict,
    );
    rejects(
        "h mut Cell: p.b\nk ref Pair := p\npoke(h)\nlook(k)\n",
        SourceCheckError::BorrowConflict,
    );
    // A part inside a field.
    for body in [
        "h mut Cell: p.a\nk ref Count := p.a.n\npoke(h)\nlook_count(k)\n",
        "h mut Count: p.a.n\nk ref Cell := p.a\nlook_count(h)\nlook(k)\n",
    ] {
        let source = go(body)
            .replacen("Cell has n in 0 to 9\n", COUNTED, 1)
            .replace(
                "look(c ref Cell): return\n",
                "look(c ref Cell): return\nlook_count(c ref Count): return\n",
            );
        assert_eq!(
            check(&source),
            Err(SourceCheckError::BorrowConflict),
            "{body}"
        );
    }
}

/// A cell whose number is a domain, so a binding can be declared to borrow it.
const COUNTED: &str = "#unrestricted\nCount is in 0 to 9\nCell has n Count\n";

#[test]
fn a_field_loan_still_forbids_moving_the_whole() {
    rejects(
        "h ref Cell := p.a\np is Pair(a, b)\nlook(h)\n",
        SourceCheckError::BorrowConflict,
    );
    rejects(
        "h mut Cell: p.a\np is Pair(a, b)\npoke(h)\n",
        SourceCheckError::BorrowConflict,
    );
}

#[test]
fn a_write_to_a_field_is_blocked_only_by_a_loan_that_overlaps_it() {
    accepts("h ref Cell := p.a\np.b.n :: 4\nlook(h)\n");
    rejects(
        "h ref Cell := p.a\np.a.n :: 4\nlook(h)\n",
        SourceCheckError::BorrowConflict,
    );
}

#[test]
fn reading_a_field_is_blocked_only_by_an_exclusive_loan_that_overlaps_it() {
    accepts("h mut Cell: p.a\nlook(p.b)\npoke(h)\n");
    rejects(
        "h mut Cell: p.a\nlook(p.a)\npoke(h)\n",
        SourceCheckError::BorrowConflict,
    );
}

#[test]
fn a_loan_ends_when_its_handle_is_gone() {
    // No later use of `h`, and it is out of scope with the block: the field is free again.
    accepts("h mut Cell: p.a\npoke(h)\n");
    accepts("poke(p.a)\npoke(p.a)\n");
}

const VIEWS: &str = "\
Cell has n in 0 to 9
Pair has
  a Cell
  b Cell
View has
  data ref Cell
  k in 0 to 3
MutView has
  data mut Cell
look(c ref Cell): return
poke(c mut Cell): return
eat(c Cell):
  c is Cell(n)
  return
";

fn views(body: &str) -> String {
    let inner: String = body.lines().map(|line| format!("    {line}\n")).collect();
    format!(
        "{VIEWS}go(flag in 0 to 1):\n  p: Pair(a: Cell(n: 1), b: Cell(n: 2))\n  when flag = 0\n{inner}  p is Pair(a, b)\n  eat(a)\n  eat(b)\n  return\n"
    )
}

#[test]
fn views_over_different_fields_coexist() {
    let source =
        views("v: MutView(data: p.a)\nw: MutView(data: p.b)\npoke(v.data)\npoke(w.data)\n");
    assert!(check(&source).is_ok(), "{:?}", check(&source));
}

#[test]
fn views_over_the_same_field_conflict() {
    let source =
        views("v: MutView(data: p.a)\nw: View(data: p.a, k: 1)\npoke(v.data)\nlook(w.data)\n");
    assert_eq!(check(&source), Err(SourceCheckError::BorrowConflict));
}

#[test]
fn a_borrow_field_lends_a_place_as_the_field_is_declared() {
    // A borrowed parameter is lent on, for a `ref` and for a `mut` field alike.
    let shared = format!("{VIEWS}view(c ref Cell) View:\n  return View(data: c, k: 1)\n");
    assert!(check(&shared).is_ok(), "{:?}", check(&shared));
    let exclusive = format!("{VIEWS}view(c mut Cell) MutView:\n  return MutView(data: c)\n");
    assert!(check(&exclusive).is_ok(), "{:?}", check(&exclusive));
    // A parameter taken by value is lent too, so the view cannot leave with it.
    let value = format!("{VIEWS}view(c Cell) View:\n  return View(data: c, k: 1)\n");
    assert_eq!(check(&value), Err(SourceCheckError::BorrowEscape));
}

#[test]
fn a_dynamic_length_array_is_lent_or_owned_and_never_made_from_one_on_the_stack() {
    let owned = "Holder has\n  len in 0 to 9\n  data [Cell; len]\nCell has n in 0 to 9\n";
    assert!(check(owned).is_ok(), "{:?}", check(owned));
    let made = format!(
        "{owned}make() Holder:\n  cells [Cell; 2]: [Cell(n: 1), Cell(n: 2)]\n  Holder(len: 2, data: cells)\n"
    );
    assert_eq!(check(&made), Err(SourceCheckError::Type));
    for kind in ["ref", "mut"] {
        let borrowed = format!(
            "Holder has\n  len in 0 to 9\n  data {kind} [Cell; len]\nCell has n in 0 to 9\n"
        );
        assert!(check(&borrowed).is_ok(), "{kind}: {:?}", check(&borrowed));
    }
    // A fixed-size array is still owned.
    assert!(check("Fixed has\n  data [Cell; 4]\nCell has n in 0 to 9\n").is_ok());
}
