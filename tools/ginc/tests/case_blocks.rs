//! `when subject is .Case(binders)` as a statement whose block falls through: what the block
//! writes, lends and assigns is what the statements after it read, whether the input is known
//! while compiling or only when the program runs.
#[path = "support/package.rs"]
mod support;
use std::path::Path;
use std::process::{Command, Output};

const TYPES: &str = "\
#unrestricted
Byte is in 0 to 255
#unrestricted
Small is in 0 to 20
#unrestricted
Count is in 0 to 200
#unrestricted
Option is .Some(Small) or .None
Lent is .Some(mut [Byte; 4]) or .None
LentCount is .Some(mut Count) or .None
View has
    bytes mut [Byte; 4]
CountView has
    count mut Count

option(n in 0 to 9) Option:
    when n > 4 return Option.Some(n)
    Option.None

lend(bytes mut [Byte; 4], n in 0 to 9) Lent:
    when n > 4 return Lent.Some(bytes)
    Lent.None

same(bytes mut [Byte; 4]) mut [Byte; 4]: bytes

fill(bytes mut [Byte; 4], value Byte):
    bytes.[1] :: value
    return

raise(count mut Count):
    count :: 50
    return
";

fn build(package: &Path, program: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "exe", "--output"])
        .arg(program)
        .arg(package)
        .output()
        .unwrap()
}

/// Each body of `run(n)` with what it gives for 2, where the case is not taken, and for 7, where
/// it is. Each is built with the number known while compiling, and with it known only at run time.
fn check(programs: &[(&str, [i32; 2])]) {
    for (body, expected) in programs {
        let directory = tempfile::tempdir().unwrap();
        let program = directory.path().join("program");
        let source = format!("{TYPES}\nrun(n in 0 to 9) in 0 to 255:\n{body}\n");
        let built = |package: &Path| {
            let output = build(package, &program);
            let message = String::from_utf8_lossy(&output.stderr);
            assert!(output.status.success(), "{source}\n{message}");
        };
        let package = directory.path().join("running");
        let start = "#entry\nstart(n in 0 to 9) in 0 to 255: run(n)\n";
        support::write_program(&package, "app", &format!("{source}\n{start}"));
        built(&package);
        for (input, status) in [2, 7].into_iter().zip(expected) {
            assert_eq!(
                support::status(&program, input),
                Some(*status),
                "run({input}): {body}"
            );
        }
        for (input, status) in [2, 7].into_iter().zip(expected) {
            let package = directory.path().join(format!("constant{input}"));
            let start = format!("#entry\nstart() in 0 to 255: run({input})\n");
            support::write_constant_program(&package, "app", &format!("{source}\n{start}"));
            built(&package);
            assert_eq!(
                support::status(&program, 0),
                Some(*status),
                "constant run({input}): {body}"
            );
        }
    }
}

#[test]
fn a_write_or_a_call_in_the_block_is_seen_after_it() {
    let start = "    x [Byte; 4]: [1; 4]\n    m: option(n)\n    when m is .Some(v)\n";
    check(&[
        (
            &format!("{start}        x.[1] :: v as Byte\n    x.[1]"),
            [1, 7],
        ),
        (&format!("{start}        fill(x, 9)\n    x.[1]"), [1, 9]),
    ]);
}

#[test]
fn a_local_the_block_assigns_is_seen_after_it() {
    let start = "    x Count: 3\n    m: option(n)\n    when m is .Some(v)\n";
    check(&[
        (&format!("{start}        x :: v as Count\n    x"), [3, 7]),
        (&format!("{start}        raise(x)\n    x"), [3, 50]),
        (
            &format!("{start}        x :: v as Count\n    when x > 5 return 100\n    x"),
            [3, 100],
        ),
        (
            &format!(
                "{start}        when v > 6\n            x :: 60\n        else\n            x :: 61\n    x"
            ),
            [3, 60],
        ),
        (
            &format!(
                "{start}        k: option(9)\n        when k is .Some(w)\n            x :: (v + w) as Count\n    x"
            ),
            [3, 16],
        ),
        (
            "    x Count: 0\n    for i in 0 to 3 do\n        m: option(n)\n        when m is .Some(v)\n            x :: v as Count\n    x",
            [0, 7],
        ),
    ]);
}

#[test]
fn a_subject_known_to_be_one_member_is_no_choice() {
    check(&[
        (
            "    x Count: 3\n    m: Option.Some(n)\n    when m is .Some(v)\n        x :: v as Count\n    x",
            [2, 7],
        ),
        (
            "    x Count: 3\n    m: LentCount.Some(x)\n    when m is .Some(v)\n        raise(v)\n    x",
            [50, 50],
        ),
    ]);
}

#[test]
fn a_write_through_a_borrow_reaches_the_array_it_names() {
    let array = "    x [Byte; 4]: [1; 4]\n";
    check(&[
        (
            &format!(
                "{array}    m: lend(x, n)\n    when m is .Some(v)\n        v.[1] :: 9\n    x.[1]"
            ),
            [1, 9],
        ),
        (
            &format!(
                "{array}    m: lend(x, n)\n    when m is .Some(v)\n        fill(v, 9)\n    x.[1]"
            ),
            [1, 9],
        ),
        (
            &format!(
                "{array}    m: View(bytes: x)\n    m is View(bytes)\n    fill(bytes, 9)\n    x.[1]"
            ),
            [9, 9],
        ),
        (
            &format!("{array}    r mut [Byte; 4]: x\n    fill(r, 9)\n    x.[1]"),
            [9, 9],
        ),
        (
            &format!("{array}    r mut [Byte; 4]: same(x)\n    r.[1] :: 9\n    x.[1]"),
            [9, 9],
        ),
    ]);
}

#[test]
fn a_borrowed_number_taken_from_a_record_of_unknown_origin_is_not_written() {
    let directory = tempfile::tempdir().unwrap();
    let package = directory.path().join("app");
    let source = format!(
        "{TYPES}
set(view CountView):
    view is CountView(count)
    raise(count)
    return

#entry
start(n in 0 to 9) in 0 to 255:
    x Count: 3
    set(CountView(count: x))
    x
"
    );
    support::write_program(&package, "app", &source);
    let output = build(&package, &directory.path().join("program"));
    assert!(!output.status.success());
    let message = String::from_utf8_lossy(&output.stderr);
    assert!(message.contains("recorded for `set`"), "{message}");
}
