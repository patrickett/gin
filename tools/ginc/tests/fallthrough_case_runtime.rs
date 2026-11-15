use std::path::PathBuf;
use std::process::Command;

fn build(source: &str) -> Result<(tempfile::TempDir, PathBuf), String> {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(
        directory.path().join("mod.flask"),
        "#settings\nmodule: \"fallthrough\"\nversion: 0.1.0\ntarget: \"aarch64-apple-darwin\"\n",
    )
    .unwrap();
    std::fs::write(directory.path().join("main.gin"), source).unwrap();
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
    when n > 5 then
        return .Neither
    return .Both(first: Cell(value: n), second: Cell(value: 9))

#entry
main in 0 to 18:
    return when make(MAIN_ARGUMENT) is
        .Both(a, b) then a.value + b.value
        .Neither then 0
";

#[test]
fn several_named_payloads_round_trip_natively() {
    for (argument, expected) in [("3", 12), ("7", 0), ("0", 9)] {
        let source = PAIR.replace("MAIN_ARGUMENT", argument);
        let (_directory, program) = build(&source).unwrap_or_else(|e| panic!("{argument}: {e}"));
        let done = Command::new(&program).output().unwrap();
        assert_eq!(done.status.code(), Some(expected), "{argument}");
    }
    // Labeled patterns take the same payloads.
    let labeled = PAIR.replace("MAIN_ARGUMENT", "3").replace(
        "Both(a, b) then a.value + b.value",
        "Both(x: second, y: first) then x.value + y.value",
    );
    let (_directory, program) = build(&labeled).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        Command::new(&program).output().unwrap().status.code(),
        Some(12)
    );
}
