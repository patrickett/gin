//! What the locals hold after a `when` whose branches fall through, built and run: a field either
//! branch wrote, locals that exchanged values in one branch, and a record given a new loan.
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

const FIELDS: &str = "\
#unrestricted
Byte is in 0 to 255

Counter has n in 0 to 9

Outer has
    inner Counter
    k in 0 to 9

#unrestricted
Q has u in 0 to 9

read(c Counter) in 0 to 9:
    c is Counter(n)
    n

#entry
start(n in 0 to 9) in 0 to 354:
    c: Counter(n: 3)
    when n > 4 then c.n :: 5
    o: Outer(inner: Counter(n: 2), k: 1)
    when n > 6 then
        o.inner.n :: 6
    else
        o.k :: 4
    q: Q(u: 1)
    when n < 2 then q.u :: 7
    a: [1 as Byte; 3]
    when n > 3 then a.[1] :: 9 as Byte
    o is Outer(inner, k)
    e in 0 to 255: deref a.[1]
    read(c) * 10 + read(inner) + k + q.u + e
";

// A field or an element written in one branch, or in each, holds what the branch taken wrote, in
// a record a local holds, one held inside it, one that may be copied, and an array.
#[test]
fn a_field_written_in_a_branch_holds_what_the_branch_taken_wrote() {
    runs(
        FIELDS,
        &[
            (0, 44),
            (1, 44),
            (2, 38),
            (3, 38),
            (4, 46),
            (5, 66),
            (6, 66),
            (7, 67),
            (9, 67),
        ],
    );
}

const SWAP: &str = "\
Cell has n in 0 to 9

take(c Cell) in 0 to 9:
    c is Cell(n)
    n

#entry
start(n in 0 to 9) in 0 to 99:
    s: Cell(n: 1)
    t: Cell(n: 2)
    when n > 4 then
        take(t)
        t :: s
        s :: Cell(n: 3)
    take(t) * 10 + take(s)
";

// A value moved from one local into another in a branch, the first filled again, is where the
// branch taken left it.
#[test]
fn locals_that_exchange_values_in_a_branch_hold_what_the_branch_taken_left() {
    runs(SWAP, &[(0, 21), (4, 21), (5, 13), (9, 13)]);
}

const HELD: &str = "\
#unrestricted
Byte is in 0 to 255

#unrestricted
Peek has data ref [Byte; 2]

View has data mut [Byte; 2]

peek(n in 0 to 9) in 0 to 510:
    y: [1 as Byte; 2]
    z: [7 as Byte; 2]
    w: Peek(data: y)
    when n > 4 then w :: Peek(data: z)
    a := deref w.data.[1]
    b := deref y.[0]
    c := deref z.[0]
    when c = 7 then a + b else 0

view(n in 0 to 9) in 0 to 510:
    y: [1 as Byte; 2]
    z: [7 as Byte; 2]
    when n < 9 then
        v: View(data: y)
        when n > 4 then
            v is View(old)
            v :: View(data: z)
        v.data.[0] :: 5 as Byte
        v is View(data)
    a := deref y.[0]
    b := deref z.[0]
    a + b

#entry
start(n in 0 to 9) in 0 to 8670:
    peek(n) * 16 + view(n)
";

// A record given a new loan in a branch reads, and writes, the place the branch taken lent it.
#[test]
fn a_record_given_a_new_loan_in_a_branch_uses_the_place_the_branch_taken_lent() {
    runs(HELD, &[(0, 44), (4, 44), (5, 134), (8, 134), (9, 136)]);
}
