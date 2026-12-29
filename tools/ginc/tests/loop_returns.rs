//! What follows a loop runs only when the loop did not return.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[path = "support/package.rs"]
mod package;

use std::process::Command;

use package::{link_libraries, manifest};

const LOOP: &str = "    for k in 0 to 14 do
        when k = wanted
            return k
";

fn exit(found: &str, wanted: u32) -> i32 {
    let source = format!(
        "core.os.darwin use Process

#unrestricted
Digit is in 0 to 9

#unrestricted
Note has
    seen in 0 to 9

touch(note mut Note):
    note.seen :: 2

write(digits mut [Digit; 1]) in 0 to 15:
    digits.[0] :: 2
    9

find(note mut Note, digits mut [Digit; 1], wanted in 0 to 15) in 0 to 15:
{found}

#entry
start(process Process):
    note: Note(seen: 1)
    digits: [1 as Digit; 1]
    at: find(note, digits, {wanted})
    digit: digits.[0]
    process.exit(digit * 100 + note.seen * 10 + at)
"
    );
    let directory = tempfile::tempdir().unwrap();
    link_libraries(directory.path());
    std::fs::write(directory.path().join("mod.flask"), manifest("app")).unwrap();
    std::fs::write(directory.path().join("main.gin"), &source).unwrap();
    let program = directory.path().join("program");
    let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "exe", "--output"])
        .arg(&program)
        .arg(directory.path())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{source}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Command::new(&program).status().unwrap().code().unwrap()
}

/// `after` follows the loop: the exit when the loop returned, and when it ran out.
fn both(after: &str, ran_out: i32) {
    let found = format!("{LOOP}{after}");
    assert_eq!(exit(&found, 5), 115, "{found}");
    assert_eq!(exit(&found, 15), ran_out, "{found}");
}

#[test]
fn a_change_after_the_loop_is_skipped() {
    both("    note.seen :: 2\n    9", 129);
}

#[test]
fn a_call_after_the_loop_is_skipped() {
    both("    touch(note)\n    9", 129);
}

#[test]
fn a_write_to_memory_after_the_loop_is_skipped() {
    both("    digits.[0] :: 2\n    9", 219);
}

#[test]
fn a_call_that_is_the_result_after_the_loop_is_skipped() {
    both("    write(digits)", 219);
}

#[test]
fn a_second_loop_is_skipped_and_returns_for_itself() {
    let second = "    note.seen :: 2
    for k in 0 to 14 do
        when k = 9
            return k
    note.seen :: 7
    3";
    both(second, 129);
    both(&second.replace("k = 9", "k = 5 + wanted"), 173);
}

#[test]
fn a_while_that_returns_skips_what_follows() {
    let found = "    k in 0 to 15: 0
    while k < 15 do
        when k = wanted
            return k
        k +: 1
    note.seen :: 2
    9";
    assert_eq!(exit(found, 5), 115);
    assert_eq!(exit(found, 15), 129);
}

#[test]
fn a_guard_that_returns_a_known_number_skips_a_change() {
    let found = "    when wanted = 5\n        return 5\n    note.seen :: 2\n    9";
    assert_eq!(exit(found, 5), 115);
    assert_eq!(exit(found, 15), 129);
}
