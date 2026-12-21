//! A binding declared a borrow of a local or a field of one: `h mut T: x` is an ordinary `:`
//! name whose changes land in `x`, and `h ref T := x` reads `x` where it is.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

#[path = "support/package.rs"]
mod support;
use std::process::Command;

const MAIN: &str = "\
#unrestricted
Count is in 0 to 64

#unrestricted
Pair has
    left Count
    right Count

Cell has n Count

same(seen Count, wanted Count) in 0 to 1: when seen = wanted then 1 else 0

set(c mut Count, n in 0 to 11):
    c :: n as Count

field(x mut Pair, n in 0 to 9):
    h mut Pair: x
    h.left :: n as Count

whole(y mut Pair, n in 0 to 9):
    k mut Pair: y
    k :: Pair(left: 5, right: n as Count)

number(c mut Count, n in 0 to 9):
    m mut Count: c
    m :: n as Count

part(x mut Pair, n in 0 to 9):
    r mut Count: x.right
    r :: (n + 1) as Count
    set(r, n + 2)

read(x ref Pair) Count:
    h ref Count := x.right
    h

refill(c mut Cell, n in 0 to 9):
    h mut Cell: c
    h is Cell(old)
    h :: Cell(n: old % 8 + n)

#entry
start(n in 0 to 9) in 0 to 64:
    x: Pair(left: 1, right: 2)
    field(x, n)
    a := same(x.left, n as Count)
    y: Pair(left: 3, right: 4)
    whole(y, n)
    b := same(y.right, n as Count) + same(y.left, 5)
    c: 3 as Count
    number(c, n)
    d := same(c, n as Count)
    z: Pair(left: 1, right: 2)
    part(z, n)
    e := same(z.right, (n + 2) as Count) + same(z.left, 1)
    f := same(read(z), (n + 2) as Count)
    cell: Cell(n: 7)
    refill(cell, n)
    cell is Cell(seen)
    g := same(seen, (n + 7) as Count)
    a + b + d + e + f + g
";

// Each write made through a `mut` binding, whole or to a field, and a value moved out of one
// and put back, is what its source holds afterwards; a `ref` binding reads its source.
#[test]
fn a_mut_binding_hands_its_changes_to_the_place_it_is_lent_from() {
    for profile in ["debug", "release"] {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        support::write_program(root, "app", MAIN);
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
        for input in [0, 3, 9] {
            assert_eq!(
                support::status(&program, input),
                Some(8),
                "{profile}: {input}"
            );
        }
    }
}

const BRANCHES: &str = "\
#unrestricted
Count is in 0 to 64

Cell has n Count

same(seen Count, wanted Count) in 0 to 1: when seen = wanted then 1 else 0

renew(c mut Cell, n in 0 to 9):
    h mut Cell: c
    when n > 4 then
        h is Cell(old)
        h :: Cell(n: old % 8 + n)

either(c mut Cell, n in 0 to 9):
    h mut Cell: c
    h is Cell(old)
    when n > 4 then
        h :: Cell(n: old % 8 + 1)
    else
        h :: Cell(n: old % 8 + 2)

param(c mut Cell, n in 0 to 9):
    when n > 4 then
        c is Cell(old)
        c :: Cell(n: old % 8 + 3)

local(n in 0 to 9) Count:
    t: Cell(n: 4)
    t is Cell(first)
    when n > 4 then
        t :: Cell(n: first % 8 + 5)
    else
        t :: Cell(n: first % 8 + 6)
    t is Cell(last)
    last

#entry
start(n in 0 to 9) in 0 to 64:
    w: Cell(n: 7)
    renew(w, n)
    w is Cell(a)
    x: Cell(n: 7)
    either(x, n)
    x is Cell(b)
    y: Cell(n: 7)
    param(y, n)
    y is Cell(c)
    d := local(n)
    when n > 4 then
        return same(a, (7 + n) as Count) + same(b, 8) + same(c, 10) + same(d, 9)
    same(a, 7) + same(b, 9) + same(c, 7) + same(d, 10)
";

// A value moved out of a `mut` binding, a `mut` parameter or a `:` local and put back inside a
// branch, or in each branch of a `when`, is what the place holds after the `when`.
#[test]
fn a_place_filled_again_in_a_branch_holds_what_that_branch_put_there() {
    for profile in ["debug", "release"] {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        support::write_program(root, "app", BRANCHES);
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
        for input in [0, 4, 5, 9] {
            assert_eq!(
                support::status(&program, input),
                Some(4),
                "{profile}: {input}"
            );
        }
    }
}
