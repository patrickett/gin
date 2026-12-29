#[path = "support/package.rs"]
mod support;
use std::path::{Path, PathBuf};
use std::process::Command;

fn build(source: &str) -> Result<(tempfile::TempDir, PathBuf), String> {
    let directory = tempfile::tempdir().unwrap();
    support::write_program(directory.path(), "fallthrough", source);
    let program = directory.path().join("program");
    let built = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "exe", "--output"])
        .arg(&program)
        .arg(directory.path())
        .output()
        .unwrap();
    if built.status.success() {
        Ok((directory, program))
    } else {
        Err(String::from_utf8_lossy(&built.stderr).into_owned())
    }
}

const PAIR: &str = "\
#unrestricted
Cell has
    value in 0 to 9

make(n in 0 to 9) .Both(first Cell, second Cell) or .Neither:
    when n > 5
        return .Neither
    return .Both(first: Cell(value: n), second: Cell(value: 9))

#entry
main(n in 0 to 9) in 0 to 18:
    return when make(n) is
        .Both(a: first, b: second) then a.value + b.value
        .Neither then 0
";

fn run(program: &Path, input: usize) -> Option<i32> {
    Command::new(program)
        .args(support::arguments(input))
        .output()
        .unwrap()
        .status
        .code()
}

#[test]
fn several_named_payloads_round_trip_natively() {
    let (_directory, program) = build(PAIR).unwrap_or_else(|e| panic!("{e}"));
    for (input, expected) in [(3, 12), (7, 0), (0, 9)] {
        assert_eq!(run(&program, input), Some(expected), "{input}");
    }
    // Labeled patterns take the same payloads.
    let labeled = PAIR.replace(
        "Both(a: first, b: second) then a.value + b.value",
        "Both(x: second, y: first) then x.value + y.value",
    );
    let (_directory, program) = build(&labeled).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(run(&program, 3), Some(12));
}
