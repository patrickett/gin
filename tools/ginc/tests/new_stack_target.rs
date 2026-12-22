//! A program reads the target it is compiled for as `#target`: `--target`, else the package's
//! `mod.flask` `target:`, else the host.
#[path = "support/package.rs"]
mod support;
use std::process::{Command, Output};

const PICK: &str = "\
target := #target

pick() in 0 to 9:
    when target is
        'aarch64-apple-darwin' then 1
        'x86_64-apple-darwin' then 2
        'aarch64-unknown-linux-gnu' then 3
        'x86_64-unknown-linux-gnu' then 4
        else 0
";

const START: &str = "#entry\nstart() in 0 to 9: pick()\n";

fn package(manifest_target: &str) -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    let manifest =
        format!("#settings\nmodule: \"app\"\nversion: 0.1.0\ntarget: \"{manifest_target}\"\n");
    std::fs::write(directory.path().join("mod.flask"), manifest).unwrap();
    std::fs::write(directory.path().join("main.gin"), format!("{PICK}{START}")).unwrap();
    directory
}

fn emit(directory: &std::path::Path, extra: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "mlir"])
        .args(extra)
        .arg(directory)
        .output()
        .unwrap()
}

/// The constant `pick` returns in the emitted MLIR: which arm of the `when` was taken.
fn arm(output: &Output) -> String {
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8_lossy(&output.stdout);
    let body = text
        .split("func.func")
        .find(|f| {
            f.trim_start().starts_with("@")
                && f.contains("pick")
                && !f.contains("start")
                && f.contains("arith.constant")
        })
        .expect("pick is emitted");
    let line = body
        .lines()
        .find(|l| l.contains("arith.constant"))
        .expect("a constant");
    line.split("arith.constant ")
        .nth(1)
        .unwrap()
        .split(' ')
        .next()
        .unwrap()
        .to_owned()
}

fn host_arm() -> &'static str {
    if cfg!(all(target_arch = "aarch64", target_os = "macos")) {
        "1"
    } else if cfg!(all(target_arch = "x86_64", target_os = "macos")) {
        "2"
    } else if cfg!(all(target_arch = "aarch64", target_os = "linux")) {
        "3"
    } else if cfg!(all(target_arch = "x86_64", target_os = "linux")) {
        "4"
    } else {
        "0"
    }
}

#[test]
fn each_target_takes_its_own_arm() {
    let directory = package("library");
    for (triple, expected) in [
        ("aarch64-apple-darwin", "1"),
        ("x86_64-apple-darwin", "2"),
        ("aarch64-unknown-linux-gnu", "3"),
        ("x86_64-unknown-linux-gnu", "4"),
    ] {
        assert_eq!(
            arm(&emit(directory.path(), &["--target", triple])),
            expected,
            "{triple}"
        );
    }
}

#[test]
fn the_default_is_the_host_and_a_library_manifest_does_not_change_it() {
    let directory = package("library");
    assert_eq!(arm(&emit(directory.path(), &[])), host_arm());
}

#[test]
fn the_manifest_target_is_used_and_the_option_overrides_it() {
    let directory = package("x86_64-unknown-linux-gnu");
    assert_eq!(arm(&emit(directory.path(), &[])), "4");
    // Negative control: the option wins, so the Linux arm is not what a Darwin target gets.
    let darwin = arm(&emit(
        directory.path(),
        &["--target", "aarch64-apple-darwin"],
    ));
    assert_eq!(darwin, "1");
    assert_ne!(darwin, "4");
}

/// ginc keeps no list of targets: a triple the program has no arm for is its `else`, and only
/// what is not a triple is refused.
#[test]
fn any_triple_is_a_target_and_what_is_not_a_triple_is_refused() {
    let directory = package("library");
    let unnamed = emit(directory.path(), &["--target", "riscv64-unknown-none"]);
    assert_eq!(arm(&unnamed), "0");
    let output = emit(directory.path(), &["--target", "not-a-triple"]);
    assert!(!output.status.success(), "{output:?}");
    let text = String::from_utf8_lossy(&output.stdout).to_string()
        + &String::from_utf8_lossy(&output.stderr);
    assert!(
        text.contains("invalid target triple `not-a-triple`"),
        "{text}"
    );
    let unknown_manifest = package("not-a-triple");
    assert!(!emit(unknown_manifest.path(), &[]).status.success());
}

#[test]
fn a_single_file_check_honours_the_option_too() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("input.gin");
    std::fs::write(&path, PICK).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "mlir", "--target", "x86_64-unknown-linux-gnu"])
        .arg(&path)
        .output()
        .unwrap();
    assert_eq!(arm(&output), "4");
}

/// A program for the other processor this machine's system runs on links with nothing more said:
/// its object carries the version of the system, as a build for this machine does, and the
/// linker reads the platform there.
#[cfg(target_os = "macos")]
#[test]
#[cfg_attr(
    target_arch = "aarch64",
    ignore = "core.os.macho writes only arm64 objects, so core.os.darwin has no x86_64 exit to link"
)]
fn a_program_links_for_the_other_processor_of_this_system() {
    let (target, processor) = if cfg!(target_arch = "aarch64") {
        ("x86_64-apple-darwin", [0x07, 0x00, 0x00, 0x01])
    } else {
        ("aarch64-apple-darwin", [0x0C, 0x00, 0x00, 0x01])
    };
    let directory = tempfile::tempdir().unwrap();
    support::write_program(directory.path(), "app", &format!("{PICK}{START}"));
    let executable = directory.path().join("program");
    let built = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "exe", "--target", target, "--output"])
        .arg(&executable)
        .arg(directory.path())
        .output()
        .unwrap();
    assert!(built.status.success(), "{built:?}");
    let bytes = std::fs::read(&executable).unwrap();
    assert_eq!(bytes[..4], [0xCF, 0xFA, 0xED, 0xFE]);
    assert_eq!(bytes[4..8], processor);
}
