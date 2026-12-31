//! The cases of a `when` give ordinary numbers and values of a number type, and call the system:
//! each case is worked out only when it is taken.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[path = "support/package.rs"]
mod package;

use std::process::{Command, Stdio};

use package::{link_libraries, manifest};

/// What a program exits with when its output is open, then when it is closed, whose `shut` closes a
/// file and gives `closed`, or `failed` when there was no file.
fn exits(result: &str, closed: &str, failed: &str) -> [i32; 2] {
    let source = format!(
        "core.os.arm64 use Word
core.os.darwin use File, Opened, Process, duplicate

shut() {result}:
    when duplicate(1) is
        .Open(file)
            closed: file.close
            {closed}
        .Failed(number) then {failed}

#entry
start(process Process): process.exit(shut())
"
    );
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    link_libraries(root);
    std::fs::write(root.join("mod.flask"), manifest("program")).unwrap();
    std::fs::write(root.join("main.gin"), &source).unwrap();
    let program = root.join("program");
    let built = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "exe", "--output"])
        .arg(&program)
        .arg(root)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{source}\n{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let open = Command::new(&program)
        .stdout(Stdio::null())
        .status()
        .unwrap();
    let shut = Command::new("/bin/sh")
        .args(["-c", "\"$0\" >&-"])
        .arg(&program)
        .status()
        .unwrap();
    [open, shut].map(|status| status.code().unwrap())
}

#[test]
fn a_case_gives_a_number_and_another_a_value_of_the_type() {
    assert_eq!(exits("Word", "closed.value", "101"), [0, 101]);
    assert_eq!(exits("Word", "7", "number"), [7, 9]);
    assert_eq!(exits("Word", "closed.failed", "number"), [0, 9]);
}

#[test]
fn every_case_gives_a_number() {
    assert_eq!(exits("Word", "7", "101"), [7, 101]);
    assert_eq!(exits("Word", "closed.failed", "101"), [0, 101]);
    assert_eq!(exits("in 0 to 255", "7", "101"), [7, 101]);
}
