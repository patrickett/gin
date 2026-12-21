//! A loan ends where the last local holding it is last read, built and run: the place it was lent
//! from is read, moved and ended after that, and holds what was written through the loan, by a
//! loop too.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

#[path = "support/package.rs"]
mod support;
use std::process::Command;

/// Builds `source` in each profile and runs it with each input, expecting its status.
fn runs(source: &str, expected: &[(usize, i32)]) {
    for profile in ["debug", "release"] {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        support::write_program(root, "app", source);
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

const WRITTEN: &str = "\
#unrestricted
Count is in 0 to 9

Cell has n Count

#unrestricted
P has
    x Count
    y Count

look(c ref Cell) in 0 to 9:
    c.n

eat(c Cell) in 0 to 9:
    c is Cell(n)
    n

digit(c Count) in 0 to 9:
    c

written(n in 0 to 9) in 0 to 99:
    y: Cell(n: n)
    h mut Cell: y
    a := look(h)
    h.n :: 9 - n
    a * 10 + eat(y)

replaced(n in 0 to 9) in 0 to 99:
    p: P(x: n, y: 1)
    g mut P: p
    g :: P(x: 9 - n, y: n)
    q mut Count: p.y
    q :: 7
    a := digit(p.x)
    a * 10 + digit(p.y)

#entry
start(n in 0 to 9) in 0 to 255:
    written(n) + replaced(n)
";

/// A place lent `mut` is read and ended after its holder's last use, and holds what was written
/// through the holder: a field, the whole of a record that may be copied, and a number in one.
#[test]
fn a_place_lent_mut_holds_what_its_holder_wrote_after_the_holders_last_use() {
    runs(WRITTEN, &[(0, 106), (1, 105), (4, 102), (5, 101), (9, 97)]);
}

const FREED: &str = "\
Cell has n in 0 to 9

look(c ref Cell) in 0 to 9:
    c.n

eat(c Cell) in 0 to 9:
    c is Cell(n)
    n

looped(n in 0 to 9) in 0 to 99:
    y: Cell(n: n)
    h ref Cell := y
    a in 0 to 99: 0
    for i in 0 to 2 do
        a :: a + look(h)
    a + eat(y)

branched(n in 0 to 9) in 0 to 99:
    y: Cell(n: n)
    h ref Cell := y
    b in 0 to 9: 0
    when n > 4 then
        b :: look(h)
    b * 10 + eat(y)

returned(n in 0 to 9) in 0 to 18:
    y: Cell(n: n)
    h ref Cell := y
    when n > 5 then
        return eat(y)
    a := look(h)
    a + eat(y)

refilled(n in 0 to 9) in 0 to 99:
    y: Cell(n: n)
    h mut Cell: y
    a := eat(h)
    h :: Cell(n: 9 - a)
    a * 10 + eat(y)

#entry
start(n in 0 to 9) in 0 to 255:
    looped(n) + branched(n) + returned(n) + refilled(n)
";

/// A place is ended after the last use of the local holding its loan: after a loop that reads the
/// local in every pass, after a `when` that reads it in one branch, on a path that returns early,
/// and after a `mut` binding moved out of is filled again.
#[test]
fn a_place_is_ended_after_its_holders_last_use_on_every_path() {
    runs(
        FREED,
        &[(0, 9), (1, 25), (4, 73), (5, 139), (6, 159), (9, 234)],
    );
}

const LOOPED: &str = "\
#unrestricted
Count is in 0 to 9

Cell has n Count

#unrestricted
Peek has
    data ref Cell

look(c ref Cell) in 0 to 9:
    c.n

eat(c Cell) in 0 to 9:
    c is Cell(n)
    n

celled(n in 0 to 9) in 0 to 9:
    y: Cell(n: 0)
    h mut Cell: y
    for i in 1 to n * 11 do
        h.n :: 5
    eat(y)

counted(n in 0 to 9) in 0 to 9:
    c: 0 as Count
    h mut Count: c
    for i in 1 to n * 11 do
        h :: 7
    c

looked(n in 0 to 9) in 0 to 99:
    y: Cell(n: n)
    p: Peek(data: y)
    for i in 1 to n * 11 do
        p :: Peek(data: y)
    b := look(p.data)
    b * 10 + eat(y)

#entry
start(n in 0 to 9) in 0 to 255:
    celled(n) * 10 + counted(n) + looked(n)
";

/// A loop that may run any number of times writes through a `mut` loan, and the place holds what
/// it wrote once the holder's last use is past: a record and a number lent to bindings. A record
/// given its loan anew in every pass keeps the place lent until it is last read.
#[test]
fn a_place_lent_across_a_loop_holds_what_the_loop_wrote_through_the_loan() {
    runs(LOOPED, &[(0, 0), (1, 68), (2, 79), (5, 112), (9, 156)]);
}
