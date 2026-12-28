//! A record whose field is declared `ref T` or `mut T` of a record `T`, lending a local or a
//! field of one, built and run: reads through the field see the record it lends, and writes
//! through it, or by a call it is passed on to, land there.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

#[path = "support/package.rs"]
mod support;
use std::process::Command;

const TYPES: &str = "\
#unrestricted
Pair has
    left in 0 to 9
    right in 0 to 9

Cell has n in 0 to 9

Outer has
    inner Cell
    k in 0 to 9

#unrestricted
Glance has data ref Pair

Peek has data ref Cell

View has data mut Cell

Edit has data mut Pair

look(c ref Cell) in 0 to 9: c.n

bump(c mut Cell):
    c.n :: (c.n + 1) % 10

take(c Cell) in 0 to 9:
    c is Cell(n)
    n
";

/// Builds `source` after `TYPES` in each profile and runs it with each input, expecting its
/// status.
fn runs(source: &str, expected: &[(usize, i32)]) {
    for profile in ["debug", "release"] {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        support::write_program(root, "app", &format!("{TYPES}\n{source}"));
        let program = root.join("program");
        let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
            .args(["--profile", profile, "--emit", "exe", "--output"])
            .arg(&program)
            .arg(root)
            .env_remove("GIN_PROFILE_JSON")
            .env_remove("GINC_TIMINGS")
            .env_remove("GINC_FAST_LLVM")
            .output()
            .unwrap();
        assert!(output.status.success(), "{profile}: {output:?}");
        for &(input, status) in expected {
            assert_eq!(
                support::status(&program, input),
                Some(status),
                "{profile}: {input}"
            );
        }
    }
}

// A `ref` field lending a record a local holds reads it, whether the record may be copied or is
// linear, and so does a call the field is passed on to; the view dropped with `_` ends the loan.
#[test]
fn a_ref_field_reads_the_record_it_lends() {
    runs(
        "\
pair(n in 0 to 9) in 0 to 9:
    p: Pair(left: n, right: 9 - n)
    g := Glance(data: p)
    g.data.right

cell(n in 0 to 9) in 0 to 9:
    y: Cell(n: n)
    w := Peek(data: y)
    a := w.data.n
    b := look(w.data)
    w is Peek(...)
    (take(y) + a + b) % 10

#entry
start(n in 0 to 9) in 0 to 99:
    pair(n) * 10 + cell(n)
",
        &[(0, 90), (1, 83), (4, 52), (7, 21), (9, 7)],
    );
}

// A `ref` field lending a record held inside a local reads it there.
#[test]
fn a_ref_field_reads_a_record_held_inside_a_local() {
    runs(
        "\
#entry
start(n in 0 to 9) in 0 to 99:
    x: Outer(inner: Cell(n: n), k: 3)
    w := Peek(data: x.inner)
    a := look(w.data)
    w is Peek(...)
    x is Outer(inner, k)
    take(inner) * 10 + (a + k) % 10
",
        &[(0, 3), (1, 14), (4, 47), (7, 70), (9, 92)],
    );
}

// A field of the record a `mut` field lends, written through the field, is what the record holds
// afterwards, read through the field or from the local, whether the record is linear or may be
// copied.
#[test]
fn a_write_through_a_mut_field_lands_in_the_record_it_lends() {
    runs(
        "\
#entry
start(n in 0 to 9) in 0 to 99:
    y: Cell(n: n)
    w: View(data: y)
    w.data.n :: (w.data.n + 3) % 10
    a := w.data.n
    w is View(...)
    take(y) * 10 + a
",
        &[(0, 33), (1, 44), (6, 99), (7, 0), (9, 22)],
    );
    runs(
        "\
#entry
start(n in 0 to 9) in 0 to 99:
    p: Pair(left: n, right: 1)
    e: Edit(data: p)
    e.data.left :: (e.data.left + e.data.right) % 10
    e is Edit(...)
    p.left * 10 + p.right
",
        &[(0, 11), (4, 51), (8, 91), (9, 1)],
    );
}

// A `mut` field passed on to a `mut` parameter hands what the call left to the record it lends,
// and a `ref` parameter given the field afterwards reads that.
#[test]
fn a_mut_field_passed_on_to_a_call_hands_its_changes_to_the_record_it_lends() {
    runs(
        "\
#entry
start(n in 0 to 9) in 0 to 99:
    y: Cell(n: n)
    w: View(data: y)
    bump(w.data)
    bump(w.data)
    a := look(w.data)
    w is View(...)
    take(y) * 10 + a
",
        &[(0, 22), (3, 55), (7, 99), (8, 0), (9, 11)],
    );
}

// A `mut` field lending a record held inside a local writes it there, through the field and by a
// call the field is passed on to, and leaves the rest of the local as it was.
#[test]
fn a_mut_field_lending_a_record_held_inside_a_local_writes_it_there() {
    runs(
        "\
#entry
start(n in 0 to 9) in 0 to 99:
    x: Outer(inner: Cell(n: n), k: 4)
    w: View(data: x.inner)
    w.data.n :: (w.data.n + 1) % 10
    bump(w.data)
    w is View(...)
    x is Outer(inner, k)
    take(inner) * 10 + k
",
        &[(0, 24), (2, 44), (7, 94), (8, 4), (9, 14)],
    );
}

// A view made in each pass of a loop run a number of times known only when it runs writes the
// record it lends, in a `for` loop and in a `while` loop; so does a `mut` field written in a
// branch, and through the view once moved to another local.
#[test]
fn writes_through_a_mut_field_in_a_loop_or_a_branch_land_in_the_record_it_lends() {
    let looped = [(0, 1), (1, 4), (4, 3), (7, 2), (9, 8)];
    runs(
        "\
#entry
start(n in 0 to 9) in 0 to 9:
    y: Cell(n: 1)
    for i in 1 to n do
        w: View(data: y)
        bump(w.data)
        w.data.n :: (w.data.n + 2) % 10
        w is View(...)
    take(y)
",
        &looped,
    );
    runs(
        "\
#entry
start(n in 0 to 9) in 0 to 9:
    y: Cell(n: 1)
    i in 0 to 9: 0
    while i < n do
        i :: i + 1
        w: View(data: y)
        bump(w.data)
        w.data.n :: (w.data.n + 2) % 10
        w is View(...)
    take(y)
",
        &looped,
    );
    runs(
        "\
#entry
start(n in 0 to 9) in 0 to 99:
    y: Cell(n: n)
    w: View(data: y)
    when n > 4
        bump(w.data)
    v: w
    bump(v.data)
    a := look(v.data)
    v is View(...)
    take(y) * 10 + a
",
        &[(0, 11), (4, 55), (5, 77), (8, 0), (9, 11)],
    );
}

// A loop run while a view lends a place `mut` is not built, whether it writes through the view or
// only goes over an array: checked once, it forgets the loan the view holds, so the checker may
// let the place be written directly and then know a value other than the one the view wrote.
#[test]
fn a_loop_run_while_a_view_lends_a_place_mut_is_not_built() {
    for looped in [
        "    for i in 1 to n * 11 do\n        w.data.n :: 5\n",
        "    values: [n; 3]\n    for item in values do\n        ()\n",
    ] {
        let source = format!(
            "\
#entry
start(n in 0 to 9) in 1 to 1:
    y: Cell(n: 0)
    w: View(data: y)
{looped}    y.n :: 1
    w.data.n :: 9
    w is View(d)
    a := take(d)
    take(y) + a * 0
"
        );
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        support::write_program(root, "app", &format!("{TYPES}\n{source}"));
        let program = root.join("program");
        let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
            .args(["--emit", "exe", "--output"])
            .arg(&program)
            .arg(root)
            .env_remove("GIN_PROFILE_JSON")
            .env_remove("GINC_TIMINGS")
            .env_remove("GINC_FAST_LLVM")
            .output()
            .unwrap();
        assert!(!output.status.success(), "{source}: {output:?}");
        assert!(!program.exists(), "{source}");
    }
}

// A view given a new loan writes the record it lends now, and the one it lent before keeps what
// was written through it then.
#[test]
fn a_view_given_a_new_loan_writes_the_record_it_lends_now() {
    runs(
        "\
#entry
start(n in 0 to 9) in 0 to 99:
    y: Cell(n: n)
    z: Cell(n: 5)
    w: View(data: y)
    bump(w.data)
    w is View(...)
    w :: View(data: z)
    w.data.n :: (w.data.n + n) % 10
    w is View(...)
    take(y) * 10 + take(z)
",
        &[(0, 15), (1, 26), (4, 59), (5, 60), (9, 4)],
    );
}
