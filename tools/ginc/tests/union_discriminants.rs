#[path = "support/package.rs"]
mod support;
use std::path::{Path, PathBuf};
use std::process::Command;

fn build(name: &str, source: &str) -> Result<(tempfile::TempDir, PathBuf), String> {
    let directory = tempfile::tempdir().unwrap();
    support::write_program(directory.path(), name, source);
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

fn run(program: &Path, input: usize) -> (String, Option<i32>) {
    let done = Command::new(program)
        .args(support::arguments(input))
        .output()
        .unwrap();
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
    let source = format!(
        "{EXIT}
pick(k in 0 to 3) ExitCode:
    return when
        k = 0 then ExitCode.Success
        k = 1 then ExitCode.FirstFlaw
        else ExitCode.SecFlaw

#entry
main(n in 0 to 9) in 0 to 255:
    return when
        n < 3 then status(pick(n))
        n < 6 then status(next(pick(n - 3)))
        else status(next(next(pick(n - 6))))
"
    );
    let (_directory, program) = build("exit_code", &source).unwrap_or_else(|e| panic!("{e}"));
    for (n, expected) in [0, 1, 7, 1, 7, 0, 7, 0, 1, 1].into_iter().enumerate() {
        assert_eq!(run(&program, n), (String::new(), Some(expected)), "{n}");
    }
}

#[test]
fn a_union_without_values_has_no_value_to_read() {
    let source = "#unrestricted\nColor is .Red or .Blue\n\n#entry\nmain(n in 0 to 9) in 0 to 255:\n    c: Color.Red\n    return c.value\n";
    assert!(build("no_value", source).is_err());
}
