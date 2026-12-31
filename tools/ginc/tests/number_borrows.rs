//! A number lent `mut` is a place: what is written through the borrow, wherever it was handed on
//! to, is what the lender reads after, and what was read before stays what it was.
#[path = "support/package.rs"]
mod support;
use std::path::Path;
use std::process::Command;

const TYPES: &str = "\
#unrestricted
Count is in 0 to 200
#unrestricted
Triple has
    a in 0 to 20
    c Count
    b in 0 to 20
View has
    count mut Count
Pair has
    first mut Count
    second mut Count
Outer has
    view View
Held(element) has
    value mut element
Full(element) is .Full(mut element) or .Empty

raise(count mut Count):
    count :: 50
    return

set(view View):
    view is View(count)
    raise(count)
    return

view(count mut Count) View: View(count: count)

again(count mut Count) View: view(count)

same(count mut Count) mut Count: count

twice(count mut Count) mut Count: same(count)

part(triple mut Triple) mut Count: triple.c

either(first mut Count, second mut Count, n in 0 to 9) mut Count: when n > 4 then first else second

full(count mut Count, n in 0 to 9) Full(Count):
    when n > 4 return .Full(count)
    .Empty

late(count mut Count, n in 0 to 9):
    when n < 5 return
    set(View(count: count))
    return

seen(view mut View, count mut Count) Count: count

Lends has
    lend(self ref, count mut Count) View

#unrestricted
Lender has Lends
    tag Count
    lend(self ref, count mut Count) View: View(count: count)

through(lender has Lends, given ref lender, count mut Count) View: given.lend(count)

Adds has
    add(self mut, count mut Count)

Seer has Adds
    count mut Count
    add(self mut, count mut Count):
        self.count :: 5
        count :: 6
        return

adding(adder has Adds, given adder, count mut Count) adder:
    kept: given
    kept.add(count)
    kept

held(lender has Lends, given ref lender, count mut Count):
    m: given.lend(count)
    m.count :: 60
    return
";

fn build(package: &Path, program: &Path, source: &str) {
    let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "exe", "--output"])
        .arg(program)
        .arg(package)
        .output()
        .unwrap();
    let message = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{source}\n{message}");
}

/// What each body of `run(n)` gives for 2 and for 7, with the number known only when the program
/// runs and with it known while compiling.
fn check(programs: &[(&str, [i32; 2])]) {
    for (body, expected) in programs {
        let directory = tempfile::tempdir().unwrap();
        let program = directory.path().join("program");
        let source = format!("{TYPES}\nrun(n in 0 to 9) in 0 to 255:\n{body}\n");
        let package = directory.path().join("running");
        let start = "#entry\nstart(n in 0 to 9) in 0 to 255: run(n)\n";
        support::write_program(&package, "app", &format!("{source}\n{start}"));
        build(&package, &program, &source);
        for (input, status) in [2, 7].into_iter().zip(expected) {
            let got = support::status(&program, input);
            assert_eq!(got, Some(*status), "run({input}): {body}");
        }
        for (input, status) in [2, 7].into_iter().zip(expected) {
            let package = directory.path().join(format!("constant{input}"));
            let start = format!("#entry\nstart() in 0 to 255: run({input})\n");
            support::write_constant_program(&package, "app", &format!("{source}\n{start}"));
            build(&package, &program, &source);
            let got = support::status(&program, 0);
            assert_eq!(got, Some(*status), "constant run({input}): {body}");
        }
    }
}

#[test]
fn a_write_through_a_record_reaches_the_number() {
    check(&[
        ("    x Count: 3\n    set(View(count: x))\n    x", [50, 50]),
        (
            "    x Count: 3\n    m: View(count: x)\n    m.count :: 9\n    x",
            [9, 9],
        ),
        (
            "    x Count: 3\n    y Count: 4\n    m: Pair(first: x, second: y)\n    m is Pair(first, second)\n    raise(second)\n    set(View(count: first))\n    when x = y then x else 0",
            [50, 50],
        ),
        (
            "    x Count: 3\n    m: Outer(view: View(count: x))\n    m is Outer(view)\n    set(view)\n    x",
            [50, 50],
        ),
    ]);
}

#[test]
fn a_write_through_a_generic_type_reaches_the_number() {
    check(&[
        (
            "    x Count: 3\n    m: Held(value: x)\n    m is Held(value)\n    raise(value)\n    x",
            [50, 50],
        ),
        (
            "    x Count: 3\n    m: full(x, n)\n    when m is .Full(value)\n        raise(value)\n    x",
            [3, 50],
        ),
    ]);
}

#[test]
fn a_borrow_handed_back_by_a_call_names_the_lent_number() {
    check(&[
        ("    x Count: 3\n    raise(same(x))\n    x", [50, 50]),
        ("    x Count: 3\n    raise(twice(x))\n    x", [50, 50]),
        ("    x Count: 3\n    set(again(x))\n    x", [50, 50]),
        (
            "    x Count: 3\n    y Count: 4\n    raise(either(x, y, n))\n    x",
            [3, 50],
        ),
        ("    x Count: 3\n    late(x, n)\n    x", [3, 50]),
    ]);
}

#[test]
fn a_lent_field_is_written_where_it_is() {
    let start = "    given: Triple(a: 1, c: 2, b: 3)\n    t: given\n";
    check(&[
        (
            &format!("{start}    raise(part(t))\n    t.c + t.a + t.b"),
            [54, 54],
        ),
        (
            &format!("{start}    set(View(count: t.c))\n    t.c + t.a + t.b"),
            [54, 54],
        ),
    ]);
}

#[test]
fn a_number_read_before_a_write_stays_what_it_was() {
    check(&[
        (
            "    x Count: 3\n    m: View(count: x)\n    before: m.count\n    m.count :: 9\n    before",
            [3, 3],
        ),
        (
            "    x Count: 3\n    before: x\n    set(View(count: x))\n    before",
            [3, 3],
        ),
    ]);
}

#[test]
fn a_loop_and_a_branch_write_the_number_they_were_lent() {
    check(&[
        (
            "    x Count: 0\n    for i in 0 to 3 do\n        set(View(count: x))\n    x",
            [50, 50],
        ),
        (
            "    x Count: 3\n    when n > 5\n        set(View(count: x))\n    x",
            [3, 50],
        ),
        (
            "    x Count: 0\n    m: View(count: x)\n    for i in 0 to 3 do\n        k: m.count\n        when k < 100\n            m.count :: k + 2\n    x",
            [8, 8],
        ),
    ]);
}

#[test]
fn a_lent_element_is_written_where_it_is() {
    let start = "    counts [Count; 9]: [1; 9]\n";
    check(&[
        (
            &format!("{start}    one mut Count: counts.[1]\n    raise(one)\n    counts.[1]"),
            [50, 50],
        ),
        (
            &format!(
                "{start}    when n > 8 return 0\n    set(View(count: counts.[n]))\n    counts.[7]"
            ),
            [1, 50],
        ),
        (
            &format!(
                "{start}    for i in 0 to 8 do\n        m: View(count: counts.[i])\n        m.count :: 60\n    counts.[n - n]"
            ),
            [60, 60],
        ),
    ]);
}

#[test]
fn a_number_lent_through_a_trait_is_written_where_it_is() {
    let start = "    x Count: 3\n    lender: Lender(tag: 1)\n";
    check(&[
        (
            &format!("{start}    set(through(Lender, lender, x))\n    x"),
            [50, 50],
        ),
        (
            &format!("{start}    held(Lender, lender, x)\n    x"),
            [60, 60],
        ),
    ]);
}

#[test]
fn a_call_that_could_keep_a_number_but_only_reads_it_reads_it_again() {
    check(&[(
        "    x Count: 3\n    y Count: 4\n    m: View(count: y)\n    before: seen(m, x)\n    raise(x)\n    after: seen(m, x)\n    m is View(count)\n    before + after",
        [53, 53],
    )]);
}

#[test]
fn a_provider_that_holds_a_number_is_lent_another_through_its_trait() {
    let start = "    x Count: 3\n    y Count: 1\n    seer: adding(Seer, Seer(count: y), x)\n    seer is Seer(count)\n";
    check(&[(
        &format!("{start}    when y = 5 and x = 6 then 56 else 0"),
        [56, 56],
    )]);
}
