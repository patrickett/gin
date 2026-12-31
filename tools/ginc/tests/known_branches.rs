//! A `when` the checker decides while checking, because it knows what an array or a local holds:
//! the branch that never runs is not checked, and the program is built all the same.
#[path = "support/package.rs"]
mod support;
use std::process::Command;

/// What `f` gives for 0, 3 and 9, `f` taking `n in 0 to 9` and having the lines of `body`.
fn results(body: &str) -> [Option<i32>; 3] {
    let directory = tempfile::tempdir().unwrap();
    let package = directory.path().join("app");
    let source = format!(
        "#unrestricted\nByte is in 0 to 255\n\nf(n in 0 to 9) Byte:\n{body}\n#entry\nstart(n in 0 to 9) in 0 to 255: f(n)\n"
    );
    support::write_program(&package, "app", &source);
    let program = directory.path().join("program");
    let built = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "exe", "--output"])
        .arg(&program)
        .arg(&package)
        .output()
        .unwrap();
    assert!(built.status.success(), "{body}\n{built:?}");
    [0, 3, 9].map(|n| support::status(&program, n))
}

fn expect(body: &str, expected: [i32; 3]) {
    assert_eq!(results(body), expected.map(Some), "{body}");
}

const FIRST: &str =
    "    a [Byte; 3]: [1, 2, 3]\n    letter in domain of Byte: a.[0]\n    out Byte: 5\n";
const EACH: &str =
    "    a [Byte; 3]: [1, 2, 3]\n    for k in 0 to 2 do\n        letter in domain of Byte: a.[k]\n";

#[test]
fn a_statement_that_falls_through() {
    for (condition, holds) in [
        ("letter >= 97", false),
        ("letter < 97", true),
        ("letter = 1 and letter < 97", true),
        ("letter = 1 and letter > 97", false),
        ("letter = 2 or letter = 1", true),
        ("letter = 2 or letter = 3", false),
    ] {
        let body = format!(
            "{FIRST}    when {condition}\n        a.[0] :: 7\n        out :: 11\n    else\n        a.[0] :: 8\n    out + a.[0]\n"
        );
        expect(&body, if holds { [18; 3] } else { [13; 3] });
    }
}

#[test]
fn a_number_known_in_a_local() {
    let body = "    a [Byte; 3]: [1, 2, 3]\n    x in 0 to 99: 5\n    when x > 9\n        a.[0] :: 7\n    a.[0]\n";
    expect(body, [1; 3]);
}

#[test]
fn a_guard_that_returns() {
    let guard = |condition: &str| {
        format!("{FIRST}    when {condition}\n        return 7\n    a.[0] :: 9\n    a.[0]\n")
    };
    expect(&guard("letter >= 97"), [9; 3]);
    expect(&guard("letter < 97"), [7; 3]);
    expect(&guard("n > 3 and letter >= 97"), [9; 3]);
    expect(&guard("n > 3 and letter < 97"), [9, 9, 7]);
    expect(&guard("n > 3 or letter >= 97"), [9, 9, 7]);
    expect(&guard("n > 3 or letter < 97"), [7; 3]);
    let after = format!(
        "{FIRST}    when n > 3\n        return 7\n    when letter >= 97\n        a.[0] :: 9\n    a.[0]\n"
    );
    expect(&after, [1, 1, 7]);
}

#[test]
fn a_loop_whose_passes_are_decided_differently() {
    let sum = "    a.[0] + a.[1] * 10 + a.[2] * 20\n";
    for (lines, [x, y, z]) in [
        (
            "        when letter >= 97\n            a.[k] :: 7\n",
            [1, 2, 3],
        ),
        (
            "        when letter >= 2\n            a.[k] :: 7\n",
            [1, 7, 7],
        ),
        (
            "        when letter >= 2 and letter <= 2\n            a.[k] :: letter + 4\n",
            [1, 6, 3],
        ),
        (
            "        when letter = 1 or letter = 3\n            a.[k] :: letter + 1\n        else\n            a.[k] :: 5\n",
            [2, 5, 4],
        ),
        (
            "        when letter >= 2\n            a.[k] :: 7\n            when k = 2\n                a.[0] :: 9\n",
            [9, 7, 7],
        ),
    ] {
        expect(&format!("{EACH}{lines}{sum}"), [x + 10 * y + 20 * z; 3]);
    }
    let returns = |bound: u32| {
        format!("{EACH}        when letter >= {bound}\n            return letter + 40\n    a.[0]\n")
    };
    expect(&returns(2), [42; 3]);
    expect(&returns(4), [1; 3]);
    let then_more = |bound: &str| {
        format!(
            "{EACH}        when {bound}\n            return letter + 40\n    a.[0] :: 9\n    for j in 0 to 1 do\n        a.[j] :: a.[j + 1]\n    a.[0]\n"
        )
    };
    expect(&then_more("letter >= 1"), [41; 3]);
    expect(&then_more("letter >= 3"), [43; 3]);
    expect(&then_more("letter >= 4"), [2; 3]);
    expect(&then_more("letter >= 2 and n = 3"), [2, 42, 2]);
    expect(&then_more("letter >= 3 or n = 3"), [43, 41, 43]);
}

#[test]
fn a_known_text_changed_byte_by_byte() {
    let body = "    a [Byte; 10]: 'aB-z\\n{`@Zq'\n    for k in 0 to 9 do\n        letter in domain of Byte: a.[k]\n        when letter >= 97 and letter <= 122\n            a.[k] :: letter - 32\n    a.[n]\n";
    expect(body, [65, 90, 81]);
}

#[test]
fn a_branch_no_longer_known_still_runs() {
    let body = "    a [Byte; 3]: [1, 2, 3]\n    when n = 3\n        a.[1] :: 200\n    letter in domain of Byte: a.[1]\n    when letter > 150\n        a.[0] :: 9\n    a.[0]\n";
    expect(body, [1, 9, 1]);
}

#[test]
fn a_guard_on_a_case_the_value_is_known_not_to_be() {
    let types = "#unrestricted\nCode is in 0 to 99\n#unrestricted\nOutcome is .Done or .Failure(Code)\n\nattempt(n in 0 to 9) Outcome:\n    when n < 5 return .Done\n    return .Failure(n as Code)\n\n";
    for (given, taken) in [
        ("0", "return code + 1"),
        ("0", "return 40 as Code"),
        ("7", "return code"),
    ] {
        let source = format!(
            "{types}pick(n in 0 to 9) in 0 to 255:\n    when attempt({given}) is .Failure(code)\n        {taken}\n    return n\n\n#entry\nstart(n in 0 to 9) in 0 to 255: pick(n)\n"
        );
        let directory = tempfile::tempdir().unwrap();
        let package = directory.path().join("app");
        support::write_program(&package, "app", &source);
        let program = directory.path().join("program");
        let built = Command::new(env!("CARGO_BIN_EXE_ginc"))
            .args(["--emit", "exe", "--output"])
            .arg(&program)
            .arg(&package)
            .output()
            .unwrap();
        assert!(built.status.success(), "{source}\n{built:?}");
        let expected = if given == "0" { 3 } else { 7 };
        assert_eq!(support::status(&program, 3), Some(expected), "{source}");
    }
}
