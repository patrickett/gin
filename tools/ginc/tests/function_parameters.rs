//! A function of a module passed to a `f(value Int) Int` parameter, and called there.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[path = "support/package.rs"]
mod package;

use std::process::{Command, Output};

use package::{link_libraries, manifest};

const DECLARATIONS: &str = "core.os.darwin use Process

#unrestricted
Num is in 0 to 100

#unrestricted
Signed is in -100 to 100

bump(x Num) Num: when x < 100 then x + 1 else x
double(x Num) Num: when x <= 50 then x * 2 else x
larger(a Num, b Num) Num: when a < b then b else a
step_down(x Signed) Signed: when x > -100 then x - 1 else x

apply(f(value Num) Num, value Num) Num: f(value)
twice(f(value Num) Num, value Num) Num: apply(f, apply(f, value))
combine(f(left Num, right Num) Num, a Num, b Num) Num: f(a, b)
flip(f(value Signed) Signed, value Signed) Signed: f(value)
identity(a, x a) a: x
same(x Num) Num: identity
raised(x Num) Num: (bump)
";

fn build(body: &str, extra: &str) -> (tempfile::TempDir, Output) {
    let source = format!("{DECLARATIONS}{body}");
    let directory = tempfile::tempdir().unwrap();
    link_libraries(directory.path());
    std::fs::write(directory.path().join("mod.flask"), manifest("app")).unwrap();
    std::fs::write(directory.path().join("main.gin"), &source).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "exe"])
        .args(extra.split_whitespace())
        .arg("--output")
        .arg(directory.path().join("program"))
        .arg(directory.path())
        .output()
        .unwrap();
    (directory, output)
}

/// The exit status of a program whose entry exits with 0 when `result` is `wanted`.
fn holds(result: &str, domain: &str, wanted: &str) {
    let body = format!(
        "
#entry
start(process Process):
    result {domain}: {result}
    status in 0 to 1: when result = {wanted} then 0 else 1
    process.exit(status)
"
    );
    for extra in ["", "--fast-llvm"] {
        let (directory, output) = build(&body, extra);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{body}\n{stderr}");
        let ran = Command::new(directory.path().join("program"))
            .status()
            .unwrap();
        assert_eq!(ran.code(), Some(0), "{result} {extra}");
    }
}

#[test]
fn a_passed_function_is_called() {
    holds("apply(bump, 3)", "Num", "4");
}

#[test]
fn a_parameter_is_passed_on() {
    holds("twice(double, 4)", "Num", "16");
}

#[test]
fn a_function_of_two_arguments() {
    holds("combine(larger, 9, 7)", "Num", "9");
}

#[test]
fn signed_numbers_keep_their_sign() {
    holds("flip(step_down, -5)", "Signed", "-6");
}

fn refused(body: &str, reason: &str) {
    let (_directory, output) = build(body, "");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{body}");
    assert!(stderr.contains(reason), "{body}\n{stderr}");
}

#[test]
fn another_function_type_is_refused() {
    refused(
        "go() Num: apply(larger, 3)\n",
        "is not of the function type wanted here",
    );
}

#[test]
fn a_function_with_claims_is_refused() {
    refused(
        "small(x Num where x < 5) Num: x\ngo() Num: apply(small, 3)\n",
        "claims nothing of them",
    );
}

#[test]
fn a_body_that_names_a_function_calls_it() {
    let body = "pick (x Num) Num: bump
both(a Num, b Num) Num: larger
use_pick() Num: apply(pick, both(3, 2))
";
    let body = format!(
        "{body}
#entry
start(process Process):
    result Num: use_pick
    status in 0 to 1: when result = 4 then 0 else 1
    process.exit(status)
"
    );
    let (directory, output) = build(&body, "");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{body}\n{stderr}");
    let ran = Command::new(directory.path().join("program"))
        .status()
        .unwrap();
    assert_eq!(ran.code(), Some(0));
}

#[test]
fn a_body_of_another_shape_is_refused() {
    refused(
        "pick(x Num) Num: larger\ngo() Num: pick(3)\n",
        "wrong-argument-count",
    );
}

#[test]
fn a_body_that_names_a_function_passes_on_what_any_call_would() {
    holds("same(7)", "Num", "7");
}

#[test]
fn a_name_in_parentheses_is_called_too() {
    holds("raised(7)", "Num", "8");
}
