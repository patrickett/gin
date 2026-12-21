//! A loop whose pass empties a place and fills it again, run a number of times known only when
//! the program runs, built and run: each pass sees what the one before left there.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

#[path = "support/package.rs"]
mod support;
use std::process::Command;

const CELL: &str = "\
Cell has n in 0 to 9

take(c Cell) in 0 to 9:
    c is Cell(n)
    n
";

/// Builds `source` after `CELL` in each profile and runs it with each input, expecting its
/// status.
fn runs(source: &str, expected: &[(usize, i32)]) {
    for profile in ["debug", "release"] {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        support::write_program(root, "app", &format!("{CELL}\n{source}"));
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

/// What each program below exits with for inputs 0 to 9: the cell left after `n` passes, each
/// taking the cell and filling the place with the cell's number plus the pass's, and the number
/// the last pass took.
const REFILLED: [(usize, i32); 10] = [
    (0, 10),
    (1, 21),
    (2, 42),
    (3, 74),
    (4, 17),
    (5, 61),
    (6, 26),
    (7, 92),
    (8, 79),
    (9, 67),
];

// A local emptied and filled again in each pass of a `for` loop holds what the last pass put
// there, and each pass took what the one before left.
#[test]
fn a_local_filled_again_in_each_pass_of_a_for_loop_holds_what_the_last_pass_put_there() {
    runs(
        "\
#entry
start(n in 0 to 9) in 0 to 99:
    t: Cell(n: 1)
    last in 0 to 9: 0
    for i in 1 to n do
        last :: take(t)
        t :: Cell(n: (last + i) % 10)
    take(t) * 10 + last
",
        &REFILLED,
    );
}

// The same in a `while` loop.
#[test]
fn a_local_filled_again_in_each_pass_of_a_while_loop_holds_what_the_last_pass_put_there() {
    runs(
        "\
#entry
start(n in 0 to 9) in 0 to 99:
    t: Cell(n: 1)
    last in 0 to 9: 0
    i in 0 to 9: 0
    while i < n do
        i :: i + 1
        last :: take(t)
        t :: Cell(n: (last + i) % 10)
    take(t) * 10 + last
",
        &REFILLED,
    );
}

// A `mut` parameter emptied and filled again in each pass hands the caller what the last pass
// put there, as does a `mut` binding of it moved out of and filled again, and a `mut` binding of
// a local made in each pass leaves the local holding it.
#[test]
fn a_mut_place_filled_again_in_each_pass_hands_back_what_the_last_pass_put_there() {
    runs(
        "\
#entry
start(n in 0 to 9) in 0 to 99:
    t: Cell(n: 1)
    last in 0 to 9: 0
    for i in 1 to n do
        h mut Cell: t
        last :: take(h)
        h :: Cell(n: (last + i) % 10)
    take(t) * 10 + last
",
        &REFILLED,
    );
    runs(
        "\
cycle(c mut Cell, n in 0 to 9) in 0 to 9:
    last in 0 to 9: 0
    for i in 1 to n do
        last :: take(c)
        c :: Cell(n: (last + i) % 10)
    last

#entry
start(n in 0 to 9) in 0 to 99:
    t: Cell(n: 1)
    last := cycle(t, n)
    take(t) * 10 + last
",
        &REFILLED,
    );
    runs(
        "\
cycle(c mut Cell, n in 0 to 9) in 0 to 9:
    h mut Cell: c
    last in 0 to 9: 0
    for i in 1 to n do
        last :: take(h)
        h :: Cell(n: (last + i) % 10)
    last

#entry
start(n in 0 to 9) in 0 to 99:
    t: Cell(n: 1)
    last := cycle(t, n)
    take(t) * 10 + last
",
        &REFILLED,
    );
}

// Two locals that exchange values in each pass, the one moved from filled again, hold what the
// last pass left, in a `for` loop and in a `while` loop.
#[test]
fn locals_that_exchange_values_in_each_pass_hold_what_the_last_pass_left() {
    let expected = [
        (0, 21),
        (1, 13),
        (2, 33),
        (3, 36),
        (4, 67),
        (5, 71),
        (6, 13),
        (7, 38),
        (8, 81),
        (9, 17),
    ];
    runs(
        "\
#entry
start(n in 0 to 9) in 0 to 99:
    s: Cell(n: 1)
    t: Cell(n: 2)
    for i in 1 to n do
        a := take(t)
        t :: s
        s :: Cell(n: (a + i) % 10)
    take(t) * 10 + take(s)
",
        &expected,
    );
    runs(
        "\
#entry
start(n in 0 to 9) in 0 to 99:
    s: Cell(n: 1)
    t: Cell(n: 2)
    i in 0 to 9: 0
    while i < n do
        i :: i + 1
        a := take(t)
        t :: s
        s :: Cell(n: (a + i) % 10)
    take(t) * 10 + take(s)
",
        &expected,
    );
}
