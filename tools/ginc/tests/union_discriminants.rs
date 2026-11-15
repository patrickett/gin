use std::path::{Path, PathBuf};
use std::process::Command;

fn build(name: &str, source: &str) -> Result<(tempfile::TempDir, PathBuf), String> {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(
        directory.path().join("mod.flask"),
        format!(
            "#settings\nmodule: \"{name}\"\nversion: 0.1.0\ntarget: \"aarch64-apple-darwin\"\n"
        ),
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

fn run(program: &Path) -> (String, Option<i32>) {
    let done = Command::new(program).output().unwrap();
    (
        String::from_utf8_lossy(&done.stdout).into_owned(),
        done.status.code(),
    )
}

const EXIT: &str = "\
#unrestricted
ExitCode is .Success   = 0
         or .FirstFlaw = 1
         or .SecFlaw   = 7

-- A variant that is only known at run time: the one after `code`.
next(code ExitCode) ExitCode: when code is
    .Success then ExitCode.FirstFlaw
    .FirstFlaw then ExitCode.SecFlaw
    .SecFlaw then ExitCode.Success

status(code ExitCode) in 0 to 7: return code.value
";

#[test]
fn an_integer_value_is_the_exit_status() {
    for (expression, expected) in [
        ("ExitCode.Success", 0),
        ("ExitCode.FirstFlaw", 1),
        ("ExitCode.SecFlaw", 7),
        ("next(ExitCode.Success)", 1),
        ("next(next(ExitCode.Success))", 7),
        ("next(ExitCode.SecFlaw)", 0),
    ] {
        let source =
            format!("{EXIT}\n#entry\nmain in 0 to 255:\n    return status({expression})\n");
        let (_directory, program) =
            build("exit_code", &source).unwrap_or_else(|e| panic!("{expression}: {e}"));
        assert_eq!(
            run(&program),
            (String::new(), Some(expected)),
            "{expression}"
        );
    }
}

#[test]
fn a_union_without_values_has_no_value_to_read() {
    let source = "#unrestricted\nColor is .Red or .Blue\n\n#entry\nmain in 0 to 255:\n    c: Color.Red\n    return c.value\n";
    assert!(build("no_value", source).is_err());
}
