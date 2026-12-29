//! What a condition evaluates, and what it leaves: a comparison after the first runs only when it is
//! reached, and what a condition or an arm writes is there afterwards.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

#[path = "support/package.rs"]
mod support;
use std::process::Command;

/// Builds `source` in each profile and runs it with each input from 0 to 9.
fn runs(source: &str, expected: [i32; 10]) {
    for profile in ["debug", "release"] {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        support::write_program(root, "app", source);
        let program = root.join("program");
        let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
            .args(["--profile", profile, "--emit", "exe", "--output"])
            .arg(&program)
            .arg(root)
            .output()
            .unwrap();
        assert!(output.status.success(), "{profile}: {output:?}");
        for (input, status) in expected.into_iter().enumerate() {
            assert_eq!(
                support::status(&program, input),
                Some(status),
                "{profile}: {input}"
            );
        }
    }
}

#[test]
fn a_guards_second_comparison_runs_only_where_the_first_holds() {
    runs(
        "\
bump(c mut in 0 to 200) in 0 to 200:
    when c < 200
        c :: c + 1
    return c

#entry
start(n in 0 to 9) in 0 to 255:
    c in 0 to 200: 0
    when n < 5 and bump(c) = 1 return c
    return c
",
        [1, 1, 1, 1, 1, 0, 0, 0, 0, 0],
    );
}

#[test]
fn a_value_conditionals_second_comparison_runs_only_where_the_first_fails() {
    runs(
        "\
bump(c mut in 0 to 200) in 0 to 200:
    when c < 200
        c :: c + 1
    return c

#entry
start(n in 0 to 9) in 0 to 255:
    c in 0 to 200: 0
    r: when n < 5 or bump(c) = 9 then 0 else 0
    c + r
",
        [0, 0, 0, 0, 0, 1, 1, 1, 1, 1],
    );
}

#[test]
fn a_loops_guard_makes_its_second_comparison_only_where_the_first_holds() {
    runs(
        "\
bump(c mut in 0 to 200) in 0 to 200:
    when c < 200
        c :: c + 1
    return c

#entry
start(n in 0 to 9) in 0 to 255:
    c in 0 to 200: 0
    for i in 0 to 20 do
        when n < 2 and bump(c) = 3 return c
    return 20 + c
",
        [3, 3, 20, 20, 20, 20, 20, 20, 20, 20],
    );
}

#[test]
fn what_a_later_arms_condition_writes_is_kept() {
    runs(
        "\
bump(c mut in 0 to 200) in 0 to 200:
    when c < 200
        c :: c + 1
    return c

#entry
start(n in 0 to 9) in 0 to 255:
    c in 0 to 200: 0
    r: when
        n < 5 then 0
        bump(c) = 9 then 0
        else 0
    c + r
",
        [0, 0, 0, 0, 0, 1, 1, 1, 1, 1],
    );
}

#[test]
fn what_a_chains_arm_writes_is_kept() {
    runs(
        "\
set(c mut in 0 to 200, v in 0 to 9) in 0 to 200:
    c :: v
    return 0

#entry
start(n in 0 to 9) in 0 to 255:
    c in 0 to 200: 0
    r: when
        n < 3 then set(c, 1)
        n < 6 then set(c, 2)
        else 0
    c + r
",
        [1, 1, 1, 2, 2, 2, 0, 0, 0, 0],
    );
}

#[test]
fn what_a_member_arm_of_a_chain_writes_is_kept_apart() {
    runs(
        "\
#unrestricted
Code is in 0 to 9

#unrestricted
O is .Done or .Failure(Code)

mk(n in 0 to 9) O: when n < 3 then .Done else .Failure(n)

set(c mut in 0 to 200, v in 0 to 9) in 0 to 200:
    c :: v
    return 0

#entry
start(n in 0 to 9) in 0 to 255:
    o: mk(n)
    c in 0 to 200: 5
    r: when
        o is .Done then set(c, 9) + 1
        n < 3 then 1
        else 0
    c + r
",
        [10, 10, 10, 5, 5, 5, 5, 5, 5, 5],
    );
}

#[test]
fn a_long_chain_of_writing_arms_is_recorded() {
    runs(
        "\
set(c mut in 0 to 200, v in 0 to 200) in 0 to 200:
    c :: v
    0

#entry
start(n in 0 to 9) in 0 to 255:
    c in 0 to 200: 0
    r: when
        n = 0 then set(c, 0)
        n = 1 then set(c, 1)
        n = 2 then set(c, 2)
        n = 3 then set(c, 3)
        n = 4 then set(c, 4)
        n = 5 then set(c, 5)
        n = 6 then set(c, 6)
        n = 7 then set(c, 7)
        n = 8 then set(c, 8)
        n = 10 - 1 and n > 1 and n > 2 and n > 3 and n > 4 and n > 5 and n > 6 then set(c, 9)
        n = 20 then set(c, 20)
        n = 21 then set(c, 20)
        n = 22 then set(c, 20)
        n = 23 then set(c, 20)
        else set(c, 40)
    c + r
",
        [0, 1, 2, 3, 4, 5, 6, 7, 8, 9],
    );
}

#[test]
fn a_while_condition_that_writes_runs_once_per_test() {
    runs(
        "\
bump(c mut in 0 to 200) in 0 to 200:
    when c < 200
        c :: c + 1
    return c

#entry
start(n in 0 to 9) in 0 to 255:
    c in 0 to 200: n
    k in 0 to 200: 0
    while bump(c) < 9 do
        k :: 1
    c
",
        [9, 9, 9, 9, 9, 9, 9, 9, 9, 10],
    );
}

#[test]
fn a_while_condition_makes_its_second_comparison_only_when_needed() {
    runs(
        "\
bump(c mut in 0 to 200) in 0 to 200:
    when c < 200
        c :: c + 1
    c

#entry
start(n in 0 to 9) in 0 to 255:
    i in 0 to 200: 0
    c in 0 to 200: 0
    while i < n or bump(c) < 4 do
        i :: when i < 200 then i + 1 else 200
    i
",
        [3, 4, 5, 6, 7, 8, 9, 10, 11, 12],
    );
}

#[test]
fn a_while_condition_does_not_run_again_after_a_return() {
    runs(
        "\
bump(c mut in 0 to 200) in 0 to 200:
    when c < 200
        c :: c + 1
    c

f(c mut in 0 to 200) in 0 to 200:
    s in 0 to 200: 0
    while bump(c) < 10 do
        when s = 2 return c
        s :: when s < 200 then s + 1 else 200
    90

#entry
start(n in 0 to 9) in 0 to 255:
    c in 0 to 200: n
    r: f(c)
    when r > 250 return 0
    c
",
        [3, 4, 5, 6, 7, 8, 9, 10, 10, 10],
    );
}

#[test]
fn a_while_condition_may_read_a_domain_value() {
    runs(
        "\
#unrestricted
Code is in 0 to 9

val(c Code) in 0 to 9: c

#entry
start(n in 0 to 9) in 0 to 255:
    i in 0 to 9: 0
    while val(i) < 3 do
        i :: when i < 9 then i + 1 else 9
    i
",
        [3, 3, 3, 3, 3, 3, 3, 3, 3, 3],
    );
}

#[test]
fn a_labeled_record_is_built_by_name_in_any_order() {
    runs(
        "\
#unrestricted
In has
    a in 0 to 9
    b in 0 to 9

#unrestricted
Out has
    l In
    r In

read(o Out) in 0 to 99: o.r.b * 10 + o.l.a

#entry
start(n in 0 to 9) in 0 to 255: read([r: [b: n, a: 1], l: [a: 5, b: 0]])
",
        [5, 15, 25, 35, 45, 55, 65, 75, 85, 95],
    );
}

#[test]
fn a_labeled_record_evaluates_in_the_order_written() {
    runs(
        "\
#unrestricted
Q has
    x in 0 to 200
    y in 0 to 200

bump(c mut in 0 to 200) in 0 to 200:
    when c < 200
        c :: c + 1
    c

#entry
start(n in 0 to 9) in 0 to 255:
    c in 0 to 200: 0
    q Q: [y: bump(c), x: bump(c)]
    when q.x < 20 and q.y < 20 return q.x + q.y * 10
    0
",
        [12, 12, 12, 12, 12, 12, 12, 12, 12, 12],
    );
}

#[test]
fn labels_without_a_record_build_one() {
    runs(
        "\
#entry
start(n in 0 to 9) in 0 to 255:
    q: [y: 2, x: n]
    q.x * 10 + q.y
",
        [2, 12, 22, 32, 42, 52, 62, 72, 82, 92],
    );
}

#[test]
fn an_arm_guard_may_join_comparisons() {
    runs(
        "\
#unrestricted
Code is in 0 to 9

#unrestricted
O is .Done or .Failure(Code)

mk(n in 0 to 9) O: .Failure(n)

f(o O) in 0 to 9: when o is
    .Done then 9
    .Failure(c) and c > 3 and c < 6 then 7
    .Failure(c) then 8

#entry
start(n in 0 to 9) in 0 to 255: f(mk(n))
",
        [8, 8, 8, 8, 7, 7, 8, 8, 8, 8],
    );
}

#[test]
fn what_an_arm_guard_writes_is_kept_when_it_fails() {
    runs(
        "\
#unrestricted
Code is in 0 to 9

#unrestricted
O is .Done or .Failure(Code)

mk(n in 0 to 9) O: when n < 3 then .Done else .Failure(n)

set(c mut in 0 to 200, v in 0 to 9) in 0 to 200:
    c :: v
    v

#entry
start(n in 0 to 9) in 0 to 255:
    o: mk(n)
    k in 0 to 200: 0
    r: when o is
        .Done then 30
        .Failure(c) and c < 6 and set(k, 2) = 2 then 0
        .Failure(c) and set(k, 1) = 2 then 5
        .Failure(c) then 0
    r + k
",
        [30, 30, 30, 2, 2, 2, 1, 1, 1, 1],
    );
}

#[test]
fn what_a_case_arm_writes_is_kept() {
    runs(
        "\
#unrestricted
Code is in 0 to 9

#unrestricted
O is .Done or .Failure(Code)

mk(n in 0 to 9) O: when n < 3 then .Done else .Failure(n)

set(c mut in 0 to 200, v in 0 to 9) in 0 to 200:
    c :: v
    0

#entry
start(n in 0 to 9) in 0 to 255:
    o: mk(n)
    k in 0 to 200: 0
    r: when o is
        .Done then 7
        .Failure(c) then set(k, c) + 8
    r + k
",
        [7, 7, 7, 11, 12, 13, 14, 15, 16, 17],
    );
}

#[test]
fn an_index_past_the_array_is_not_read() {
    runs(
        "\
#unrestricted
Byte is in 0 to 255

get(a ref [Byte; 2], i in 0 to 1) Byte: a.[i]

#entry
start(n in 0 to 9) in 0 to 255:
    a: [1 as Byte; 2]
    i in 0 to 999999999: n * 11111111
    r: when i < 2 and get(a, i) = 1 then 10 else 20
    r
",
        [10, 20, 20, 20, 20, 20, 20, 20, 20, 20],
    );
}

#[test]
fn a_while_condition_reads_an_element_its_first_comparison_puts_in_bounds() {
    runs(
        "\
#unrestricted
Digit is in 0 to 9
get(a ref [Digit; 2], i in 0 to 1) in 0 to 9: a.[i]

#entry
start(n in 0 to 9) in 0 to 255:
    a [Digit; 2]: [1, 1]
    i in 0 to 9: 0
    while i < 2 and i < n and get(a, i) = 1 do
        i :: i + 1
    i
",
        [0, 1, 2, 2, 2, 2, 2, 2, 2, 2],
    );
}

#[test]
fn a_later_comparison_of_a_while_knows_the_earlier_ones_hold() {
    runs(
        "\
#unrestricted
Small is in 0 to 4
one(i Small) in 0 to 9: 1

#entry
start(n in 0 to 9) in 0 to 255:
    i in 0 to 9: 0
    while i < n and i < 5 and one(i) = 1 do
        i :: i + 1
    i
",
        [0, 1, 2, 3, 4, 5, 5, 5, 5, 5],
    );
}

#[test]
fn a_later_comparison_of_a_while_knows_the_earlier_ones_of_an_or_failed() {
    runs(
        "\
one(i in 2 to 9) in 0 to 9: i

#entry
start(n in 0 to 9) in 0 to 255:
    i in 0 to 9: 0
    while i < 2 or one(i) < n do
        i :: when i < 9 then i + 1 else 9
    i
",
        [2, 2, 2, 3, 4, 5, 6, 7, 8, 9],
    );
}

#[test]
fn a_negated_or_goes_on_like_an_and() {
    runs(
        "\
one(i in 0 to 1) in 0 to 9: 1

#entry
start(n in 0 to 9) in 0 to 255:
    i in 0 to 9: 0
    while not (i >= n or i >= 2 or one(i) > 1) do
        i :: i + 1
    i
",
        [0, 1, 2, 2, 2, 2, 2, 2, 2, 2],
    );
}

#[test]
fn a_comparison_of_a_while_that_is_never_reached_still_builds() {
    runs(
        "\
#unrestricted
Small is in 0 to 9
one(i Small) in 0 to 9: 1

#entry
start(n in 0 to 9) in 0 to 255:
    i in 0 to 9: 0
    j in 0 to 0: 0
    while j > 0 and one(n) = 1 do
        i :: 1
    i
",
        [0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    );
}

#[test]
fn loops_with_joined_conditions_nest() {
    runs(
        "\
one(i in 0 to 1) in 0 to 9: 1
two(i in 0 to 2) in 0 to 9: 1

#entry
start(n in 0 to 9) in 0 to 255:
    s in 0 to 100: 0
    j in 0 to 9: 0
    while j < n and j < 3 and two(j) = 1 do
        i in 0 to 9: 0
        while i < n and i < 2 and one(i) = 1 do
            i :: i + 1
            s :: when s < 100 then s + 1 else 100
        j :: j + 1
    s
",
        [0, 1, 4, 6, 6, 6, 6, 6, 6, 6],
    );
}

#[test]
fn a_return_in_a_while_with_a_joined_condition_keeps_both_ends() {
    runs(
        "\
low(i in 0 to 1) in 0 to 9: i

#entry
start(n in 0 to 9) in 0 to 255:
    i in 0 to 9: 0
    while i < n and i < 2 and low(i) < 5 do
        when i = 1 return 77
        i :: i + 1
    i
",
        [0, 1, 77, 77, 77, 77, 77, 77, 77, 77],
    );
}

#[test]
fn a_linear_value_outlives_a_while_with_a_joined_condition() {
    runs(
        "\
Tok has n in 0 to 9
eat(t Tok) in 0 to 9:
    t is Tok(n)
    n
one(i in 0 to 1) in 0 to 9: 1

#entry
start(n in 0 to 9) in 0 to 255:
    t: Tok(n: 4)
    i in 0 to 9: 0
    while i < n and i < 2 and one(i) = 1 do
        i :: i + 1
    i + eat(t)
",
        [4, 5, 6, 6, 6, 6, 6, 6, 6, 6],
    );
}
