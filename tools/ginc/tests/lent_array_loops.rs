//! Loops that lend an array `mut` to a call, run a number of times known only when the program
//! runs: each pass sees what the one before wrote, and whoever lent the array sees the last.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

#[path = "support/package.rs"]
mod support;
use std::process::{Command, Output};

const BYTE: &str = "\
#unrestricted
Byte is in 0 to 255

add(t mut [Byte; 4], v in 0 to 99):
    t.[0] :: (t.[0] + v) % 100
    t.[3] :: t.[0]
";

fn build(root: &std::path::Path, source: &str, profile: &str) -> Output {
    support::write_program(root, "app", &format!("{BYTE}\n{source}"));
    Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--profile", profile, "--emit", "exe", "--output"])
        .arg(root.join("program"))
        .arg(root)
        .env_remove("GIN_PROFILE_JSON")
        .env_remove("GINC_TIMINGS")
        .env_remove("GINC_FAST_LLVM")
        .output()
        .unwrap()
}

/// Builds `source` in each profile and runs it with each input 0 to 9, expecting `expected` of it.
fn runs(source: &str, expected: impl Fn(i32) -> i32) {
    for profile in ["debug", "release"] {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let output = build(root, source, profile);
        assert!(output.status.success(), "{profile}: {source}: {output:?}");
        for input in 0..10 {
            assert_eq!(
                support::status(&root.join("program"), input as usize),
                Some(expected(input)),
                "{profile}: {input}: {source}"
            );
        }
    }
}

/// The sum of 0 to `last`, starting from `first`, as `add` keeps it.
fn summed(first: i32, last: i32) -> i32 {
    (first + (0..=last).sum::<i32>()) % 100
}

#[test]
fn a_for_loop_lends_an_array_the_caller_lent() {
    runs(
        "\
total(t mut [Byte; 4], u in 0 to 99) in 0 to 100:
    passes in 0 to 100: 0
    for at in 0 to u do
        add(t, at)
        passes :: at + 1
    passes

#entry
start(n in 0 to 9) in 0 to 199:
    t: [n as Byte, 0 as Byte, 0 as Byte, 0 as Byte]
    passes := total(t, n * 11)
    t.[3] % 100 + passes % 2 * 100
",
        |n| summed(n, n * 11) + (n * 11 + 1) % 2 * 100,
    );
}

#[test]
fn a_while_loop_lends_an_array_the_caller_lent() {
    runs(
        "\
total(t mut [Byte; 4], u in 0 to 99) in 0 to 99:
    i in 0 to 99: 0
    while i < u do
        i :: i + 1
        add(t, i)
    i

#entry
start(n in 0 to 9) in 0 to 199:
    t: [n as Byte, 0 as Byte, 0 as Byte, 0 as Byte]
    passes := total(t, n * 11)
    t.[3] % 100 + passes % 2 * 100
",
        |n| summed(n, n * 11) + n * 11 % 2 * 100,
    );
}

#[test]
fn a_loop_lends_an_array_of_its_own_function() {
    runs(
        "\
#entry
start(n in 0 to 9) in 0 to 99:
    t: [n as Byte, 0 as Byte, 0 as Byte, 0 as Byte]
    for at in 0 to n * 11 do
        add(t, at)
    t.[3] % 100
",
        |n| summed(n, n * 11),
    );
}

#[test]
fn a_call_in_a_loop_gives_back_a_number_beside_the_array() {
    runs(
        "\
next(t mut [Byte; 4], v in 0 to 99) in 0 to 99:
    before: t.[0] % 100
    add(t, v)
    before

last(t mut [Byte; 4], u in 0 to 99) in 0 to 99:
    seen in 0 to 99: 0
    for at in 0 to u do
        seen :: next(t, at)
    seen

#entry
start(n in 0 to 9) in 0 to 255:
    t: [n as Byte, 0 as Byte, 0 as Byte, 0 as Byte]
    seen := last(t, n * 11)
    (seen + t.[3] % 100) % 100
",
        |n| (summed(n, n * 11 - 1) + summed(n, n * 11)) % 100,
    );
}

#[test]
fn a_loop_lends_two_arrays() {
    runs(
        "\
both(a mut [Byte; 4], b mut [Byte; 4], v in 0 to 99):
    add(a, b.[0] % 100)
    add(b, v)

run(a mut [Byte; 4], b mut [Byte; 4], u in 0 to 99):
    for at in 0 to u do
        both(a, b, at)

#entry
start(n in 0 to 9) in 0 to 99:
    a: [n as Byte, 0 as Byte, 0 as Byte, 0 as Byte]
    b: [1 as Byte, 0 as Byte, 0 as Byte, 0 as Byte]
    run(a, b, n * 11)
    (a.[3] + b.[3] * 7) % 100
",
        |n| {
            let (mut a, mut b) = (n, 1);
            for at in 0..=n * 11 {
                a = (a + b) % 100;
                b = (b + at) % 100;
            }
            (a + b * 7) % 100
        },
    );
}

#[test]
fn a_call_in_a_loop_leaves_the_array_as_it_was() {
    runs(
        "\
nothing(t mut [Byte; 4]):
    return

run(t mut [Byte; 4], u in 0 to 99):
    for at in 0 to u do
        nothing(t)

#entry
start(n in 0 to 9) in 0 to 99:
    t: [n as Byte, 0 as Byte, 0 as Byte, 5 as Byte]
    run(t, n * 11)
    t.[0] % 10 * 10 + t.[3] % 10
",
        |n| n * 10 + 5,
    );
}

#[test]
fn a_loop_lends_an_element_another_call_lent() {
    runs(
        "\
Cell has n in 0 to 99

grow(c mut Cell, v in 0 to 99):
    c.n :: (c.n * 3 + v) % 100

place(t mut [Cell; 4], v in 0 to 3) mut Cell: t.[v]

run(t mut [Cell; 4], u in 0 to 99):
    for at in 0 to u do
        grow(place(t, at % 4), at)

take(c Cell) in 0 to 99:
    c is Cell(n)
    n

#entry
start(n in 0 to 9) in 0 to 99:
    t: [Cell(n: n), Cell(n: 1), Cell(n: 2), Cell(n: 3)]
    run(t, n * 11)
    (take(t.[0]) + take(t.[1]) * 3 + take(t.[2]) * 7 + take(t.[3]) * 9) % 100
",
        |n| {
            let mut t = [n, 1, 2, 3];
            for at in 0..=n * 11 {
                let cell = &mut t[at as usize % 4];
                *cell = (*cell * 3 + at) % 100;
            }
            (t[0] + t[1] * 3 + t[2] * 7 + t[3] * 9) % 100
        },
    );
}

#[test]
fn a_loop_that_returns_early_leaves_what_it_wrote() {
    let expected = |n: i32| {
        let mut held = n;
        for at in 0..=n * 11 {
            held = (held + at) % 100;
            if held > 60 {
                return held + 100;
            }
        }
        held
    };
    for looped in [
        "    for at in 0 to u do
        add(t, at)
        when t.[0] > 60 return 1
",
        "    i in 0 to 100: 0
    while i <= u do
        add(t, i)
        when t.[0] > 60 return 1
        i :: i + 1
",
    ] {
        runs(
            &format!(
                "\
run(t mut [Byte; 4], u in 0 to 99) in 0 to 1:
{looped}    0

#entry
start(n in 0 to 9) in 0 to 199:
    t: [n as Byte, 0 as Byte, 0 as Byte, 0 as Byte]
    left := run(t, n * 11)
    t.[3] % 100 + left * 100
"
            ),
            expected,
        );
    }
}

#[test]
fn a_loop_lends_an_array_on_some_passes_and_in_an_inner_loop() {
    runs(
        "\
run(t mut [Byte; 4], u in 0 to 99):
    for at in 0 to u do
        when at % 3 = 0
            add(t, at)
        for again in 0 to at % 20 do
            add(t, again)

#entry
start(n in 0 to 9) in 0 to 99:
    t: [n as Byte, 0 as Byte, 0 as Byte, 0 as Byte]
    run(t, n * 11)
    t.[3] % 100
",
        |n| {
            let mut held = n;
            for at in 0..=n * 11 {
                if at % 3 == 0 {
                    held += at;
                }
                held = summed(held, at % 20);
            }
            held
        },
    );
}

#[test]
fn a_loop_lends_an_array_beside_one_each_pass_makes() {
    runs(
        "\
run(t mut [Byte; 4], u in 0 to 99):
    for at in 0 to u do
        made: [at as Byte, 0 as Byte, 0 as Byte, 0 as Byte]
        add(made, 1)
        add(t, made.[3] % 100)

#entry
start(n in 0 to 9) in 0 to 99:
    t: [n as Byte, 0 as Byte, 0 as Byte, 0 as Byte]
    run(t, n * 11)
    t.[3] % 100
",
        |n| (0..=n * 11).fold(n, |held, at| (held + (at + 1) % 100) % 100),
    );
}

#[test]
fn a_call_in_a_loop_puts_a_whole_array_in_the_place_lent() {
    runs(
        "\
end(t [Byte; 4]):
    for x in t do
        ()

fill(t mut [Byte; 4], v in 0 to 99):
    old := t
    t :: [v as Byte, v as Byte, v as Byte, v as Byte]
    end(old)

run(t mut [Byte; 4], u in 0 to 99):
    for at in 0 to u do
        fill(t, (t.[1] + at) % 100)

#entry
start(n in 0 to 9) in 0 to 99:
    t: [0 as Byte, n as Byte, 0 as Byte, 0 as Byte]
    run(t, n * 11)
    t.[3] % 100
",
        |n| summed(n, n * 11),
    );
}

#[test]
fn a_loop_worked_out_while_compiling_gives_what_running_it_does() {
    runs(
        "\
total(first in 0 to 9, u in 0 to 99) in 0 to 99:
    t: [first as Byte, 0 as Byte, 0 as Byte, 0 as Byte]
    for at in 0 to u do
        add(t, at)
    t.[3] % 100

#entry
start(n in 0 to 9) in 0 to 1:
    known := total(4, 44)
    when known = total(4, n * 11) then 1 else 0
",
        |n| i32::from(summed(4, n * 11) == summed(4, 44)),
    );
}

#[test]
fn a_loop_that_puts_another_array_in_the_place_itself_is_not_built() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let source = "\
#entry
start(n in 0 to 9) in 0 to 99:
    a: [n as Byte, 0 as Byte, 0 as Byte, 0 as Byte]
    b: [7 as Byte, 0 as Byte, 0 as Byte, 0 as Byte]
    for at in 0 to n * 11 do
        add(a, 1)
        old := a
        a :: b
        b :: old
    a.[0] % 100
";
    let output = build(root, source, "debug");
    assert!(!output.status.success(), "{output:?}");
    assert!(!root.join("program").exists());
}

#[test]
fn a_call_that_trades_the_arrays_it_was_lent_leaves_each_in_the_other_place() {
    for (body, passes) in [
        ("    trade(a, b)\n", (|_| 1) as fn(i32) -> i32),
        ("    for at in 0 to n * 11 do\n        trade(a, b)\n", |n| {
            n * 11 + 1
        }),
    ] {
        for (changed, more) in [("", 0), ("    add(t, 1)\n", 1)] {
            runs(
                &format!(
                    "\
trade(t mut [Byte; 4], o mut [Byte; 4]):
    old := t
    t :: o
    o :: old
{changed}
#entry
start(n in 0 to 9) in 0 to 99:
    a: [n as Byte, 0 as Byte, 0 as Byte, 1 as Byte]
    b: [20 as Byte, 0 as Byte, 0 as Byte, 2 as Byte]
{body}    (a.[0] % 100 * 3 + b.[0] % 100) % 100
"
                ),
                |n| {
                    let (mut a, mut b) = (n, 20);
                    for _ in 0..passes(n) {
                        (a, b) = (b + more, a);
                    }
                    (a * 3 + b) % 100
                },
            );
        }
    }
}

#[test]
fn a_call_that_passes_three_arrays_round_or_trades_only_sometimes() {
    runs(
        "\
end(t [Byte; 4]):
    for x in t do
        ()

round(a mut [Byte; 4], b mut [Byte; 4], c mut [Byte; 4]):
    old := a
    a :: b
    b :: c
    c :: old

push(a mut [Byte; 4], b mut [Byte; 4], v in 0 to 99):
    old := b
    b :: a
    a :: [v as Byte, 0 as Byte, 0 as Byte, 0 as Byte]
    end(old)

#entry
start(n in 0 to 9) in 0 to 99:
    a: [n as Byte, 0 as Byte, 0 as Byte, 0 as Byte]
    b: [20 as Byte, 0 as Byte, 0 as Byte, 0 as Byte]
    c: [40 as Byte, 0 as Byte, 0 as Byte, 0 as Byte]
    for at in 0 to n do
        round(a, b, c)
        when at % 2 = 0
            push(a, c, at + 50)
    (a.[0] % 100 + b.[0] % 100 * 3 + c.[0] % 100 * 7) % 100
",
        |n| {
            let (mut a, mut b, mut c) = (n, 20, 40);
            for at in 0..=n {
                (a, b, c) = (b, c, a);
                if at % 2 == 0 {
                    (a, c) = (at + 50, a);
                }
            }
            (a + b * 3 + c * 7) % 100
        },
    );
}

#[test]
fn a_call_that_trades_the_arrays_of_a_record_it_was_lent() {
    runs(
        "\
Pair has
    a [Byte; 4]
    b [Byte; 4]

trade(p mut Pair):
    old := p
    old is Pair(a, b)
    p :: Pair(a: b, b: a)

#entry
start(n in 0 to 9) in 0 to 99:
    a: [n as Byte, 0 as Byte, 0 as Byte, 0 as Byte]
    b: [20 as Byte, 0 as Byte, 0 as Byte, 0 as Byte]
    p: Pair(a: a, b: b)
    trade(p)
    p is Pair(c: a, d: b)
    (c.[0] % 100 * 3 + d.[0] % 100) % 100
",
        |n| (60 + n) % 100,
    );
}
