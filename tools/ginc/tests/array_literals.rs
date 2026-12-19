//! `[a, b, c]`: an array of written elements, each computed where it is written, held in memory
//! and read back by index.
#[path = "support/package.rs"]
mod support;
use std::path::PathBuf;
use std::process::Command;

/// The program built from `source`, in the directory that holds it.
fn build(source: &str) -> (tempfile::TempDir, PathBuf) {
    let directory = tempfile::tempdir().unwrap();
    let package = directory.path().join("app");
    support::write_program(&package, "app", source);
    let program = directory.path().join("program");
    let built = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "exe", "--output"])
        .arg(&program)
        .arg(&package)
        .output()
        .unwrap();
    assert!(built.status.success(), "{source}\n{built:?}");
    (directory, program)
}

const BYTES: &str = "\
#unrestricted
Byte is in 0 to 255

low(word in 0 to 0xFFFFFFFF) Byte: word % 256

bytes(word in 0 to 0xFFFFFFFF) [Byte; 4]:
    [low(word), low(word / 256), low(word / 65536), low(word / 16777216)]
";

#[test]
fn each_element_is_stored_in_order() {
    let source = format!(
        "{BYTES}\n#entry\nstart(n in 0 to 9) in 0 to 255:\n    four := bytes(0xD4001001 + n * 256)\n    at := n % 4\n    four.[at]\n"
    );
    let (_directory, program) = build(&source);
    for n in 0..8 {
        let word = 0xD4001001 + n * 256;
        let expected = (word >> (8 * (n % 4))) & 0xFF;
        assert_eq!(
            support::status(&program, n),
            Some(expected as i32),
            "element {n}"
        );
    }
}

/// An index is any number, worked out where it is written: arithmetic, or a call.
#[test]
fn an_index_is_worked_out_where_it_is_written() {
    let source = "\
wrapped(n in 0 to 9) in 0 to 3: n % 4

#entry
start(n in 0 to 9) in 0 to 255:
    four := [10, 20, 30, 40]
    four.[n % 4] + four.[3 - wrapped(n)] * 2
";
    let (_directory, program) = build(source);
    for n in [0, 1, 5, 7] {
        let four = [10, 20, 30, 40];
        assert_eq!(
            support::status(&program, n),
            Some(four[n % 4] + four[3 - n % 4] * 2),
            "{n}"
        );
    }
}

#[test]
fn elements_of_a_record_type_keep_their_fields() {
    let source = "\
#unrestricted
Pair has
    low in 0 to 9
    high in 0 to 9

pairs(n in 0 to 9) [Pair; 2]: [Pair(low: n, high: 2), Pair(low: 3, high: 9 - n)]

#entry
start(n in 0 to 9) in 0 to 255:
    both := pairs(n)
    both.[1].high * 10 + both.[0].low
";
    let (_directory, program) = build(source);
    for n in [0, 1, 4, 9] {
        assert_eq!(
            support::status(&program, n),
            Some(((9 - n) * 10 + n) as i32),
            "{n}"
        );
    }
}
