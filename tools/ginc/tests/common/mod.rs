//! Helpers the tests of this crate share.

#![allow(dead_code)]
#[path = "../support/call_main.rs"]
mod call_main;

use std::io::Write as _;
use std::path::Path;
use std::process::Command;
use std::process::Output;
use std::process::Stdio;

pub fn emit(path: &Path) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .arg("--emit")
        .arg("mlir")
        .arg(path)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

pub fn files(directory: &Path) -> Vec<String> {
    let mut names: Vec<_> = std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

pub fn fixture(text: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("input.gin");
    std::fs::write(&path, text).unwrap();
    (directory, path)
}

pub fn ginc() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ginc"));
    command
        .env_remove("GIN_PROFILE_JSON")
        .env_remove("GINC_TIMINGS")
        .env_remove("GINC_FAST_LLVM")
        .env("NO_COLOR", "1");
    command
}

/// The module between the ```mlir fence of `ginc`'s output.
pub fn module(output: &str) -> String {
    let start = output.find("module {").unwrap();
    let end = output.rfind("\n}").unwrap() + 2;
    output[start..end].to_owned()
}

pub fn pipe(program: &str, arguments: &[&str], input: &str) -> String {
    let mut child = Command::new(program)
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{program}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

pub fn run_every_input_with(
    source: &str,
    function: &str,
    pipeline: &[&str],
    expected: impl Fn(i32) -> i32,
) {
    let (_directory, path) = fixture(source);
    let lowered_module = module(&emit(&path));
    let wrapper = call_main::with_main(&lowered_module, function);
    let mut arguments = pipeline.to_vec();
    if !arguments.contains(&"--reconcile-unrealized-casts") {
        arguments.push("--reconcile-unrealized-casts");
    }
    let lowered = pipe("mlir-opt", &arguments, &wrapper);
    let llvm = pipe("mlir-translate", &["--mlir-to-llvmir"], &lowered);
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("lowered.ll");
    std::fs::write(&file, llvm).unwrap();
    for n in 0..=9i32 {
        let arguments = vec!["x"; n as usize];
        let status = Command::new("lli")
            .arg(&file)
            .args(&arguments)
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(expected(n)), "{function}({n})");
    }
}

pub fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

pub fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}
