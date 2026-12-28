//! Template syntax is deliberately unsupported; ordinary declarations with these names are not.
use std::process::Command;

#[test]
fn template_strings_are_rejected_without_emitting_an_artifact() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("main.gin");
    std::fs::write(&input, "message(): return \"value \\(42)\"\n").unwrap();
    let artifact = directory.path().join("out.mlir");
    let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "mlir", "--output"])
        .arg(&artifact)
        .arg(&input)
        .output()
        .unwrap();
    assert!(!output.status.success(), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("parse-unexpected-token-in-format-string"),
        "{output:?}"
    );
    assert!(!artifact.exists());
}

#[test]
fn template_names_are_ordinary_user_definitions() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("main.gin");
    std::fs::write(
        &input,
        "render(value in 0 to 255) in 0 to 255: return value\n\
         release(value in 0 to 255) in 0 to 255: return render(value)\n\
         write(value in 0 to 255) in 0 to 255: return release(value)\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "check"])
        .arg(&input)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
}

#[path = "support/package.rs"]
mod support;

/// Text goes to the writer's method, and each hole's value has the method of the same name called
/// with the writer. The exit status is the sum of the bytes written, so their order is not seen.
#[test]
fn a_template_is_one_call_for_each_piece() {
    let source = "#unrestricted
Byte is in 0 to 255

Sum has
    total in 0 to 255

    write(self mut, n in 1 to 8, text ref [Byte; n]):
        for k in 0 to n - 1 do
            when k < n
                letter in 0 to 255: text.[k]
                next: self.total + letter
                when next <= 255
                    self.total :: next
        return

Written has
    write(self, out mut Sum)

#unrestricted
Digit is in 0 to 9
Digit has Written
    write(self, out mut Sum):
        digit in 0 to 9: self
        next: out.total + digit
        when next <= 255
            out.total :: next
        return

#entry
start(n in 0 to 9) in 0 to 255:
    out: Sum(total: 0)
    d Digit: n
    out.write(\"\\(d)a\\(d)\\(d)!\")
    out is Sum(total)
    return total
";
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("app");
    support::write_program(&root, "app", source);
    let program = directory.path().join("program");
    let built = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "exe", "--output"])
        .arg(&program)
        .arg(&root)
        .output()
        .unwrap();
    assert!(built.status.success(), "{built:?}");
    for n in [0, 3, 9] {
        let expected = i32::from(b'a') + i32::from(b'!') + 3 * n as i32;
        assert_eq!(support::status(&program, n), Some(expected), "{n}");
    }
}
