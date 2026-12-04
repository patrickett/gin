//! Machine code written in Gin: `exit: code as (status Word)` is a function that is the bytes
//! `code` works out while compiling, run in place where it is called. The encoders, the register
//! names and the calling convention are all Gin; the compiler knows no instruction or register.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]
use std::path::Path;
use std::process::{Command, Output};

const ARM64: &str = "\
#unrestricted
Byte is in 0 to 255
#unrestricted
Word is in 0 to 18446744073709551615

#unrestricted
X0 is 'x0'
#unrestricted
X1 is 'x1'
#unrestricted
X2 is 'x2'
#unrestricted
X16 is 'x16'
#unrestricted
Nzcv is 'nzcv'
#unrestricted
Register is X0 or X1 or X2 or X16 or Nzcv

movz(target in 0 to 30, value in 0 to 0xFFFF) in 0 to 0xFFFFFFFF:
    0xD2800000 + value * 32 + target
svc(value in 0 to 0xFFFF) in 0 to 0xFFFFFFFF: 0xD4000001 + value * 32

low(word in 0 to 0xFFFFFFFF) Byte: word % 256

two(first in 0 to 0xFFFFFFFF, second in 0 to 0xFFFFFFFF) [Byte; 8]:
    [
        low(first), low(first / 256), low(first / 65536), low(first / 16777216)
        low(second), low(second / 256), low(second / 65536), low(second / 16777216)
    ]
";

const DARWIN: &str = "\
use app.arm64 Byte, Register, Word, movz, svc, two

ExitCalls has
    arguments [Register; 1]
    results [Register; 1]
    destroyed [Register; 2]

ExitCode has
    bytes [Byte; 8]
    calls ExitCalls

--- Ends the program with `status`.
exit: ExitCode(
    bytes: two(movz(16, 1), svc(0x80))
    calls: ExitCalls(arguments: ['x0'], results: ['x0'], destroyed: ['x16', 'nzcv'])
) as (status Word)

WriteCalls has
    arguments [Register; 3]
    results [Register; 1]
    destroyed [Register; 4]

WriteCode has
    bytes [Byte; 8]
    calls WriteCalls

--- Writes the first `length` bytes of `message` to `file`: the count written.
write: WriteCode(
    bytes: two(movz(16, 4), svc(0x80))
    calls: WriteCalls(
        arguments: ['x0', 'x1', 'x2']
        results: ['x0']
        destroyed: ['x0', 'x1', 'x16', 'nzcv']
    )
) as (file Word, message ref [Byte; 3], length Word) Word
";

fn build(main: &str) -> (Output, String) {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    std::fs::write(root.join("main.gin"), main).unwrap();
    for (name, text) in [("arm64", ARM64), ("darwin", DARWIN)] {
        let module = root.join(name);
        std::fs::create_dir(&module).unwrap();
        std::fs::write(module.join(format!("{name}.gin")), text).unwrap();
    }
    std::fs::write(
        root.join(flask::MANIFEST_NAME),
        "#settings\nmodule: 'app'\nversion: 0.0.0\n\n#dependencies\n",
    )
    .unwrap();
    let mlir = ginc(root, &["mlir"]);
    let program = root.join("program");
    ginc(root, &["exe", "--output", program.to_str().unwrap()]);
    (Command::new(&program).output().unwrap(), mlir)
}

fn ginc(root: &Path, emit: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .arg("--emit")
        .args(emit)
        .arg(root)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn a_call_is_the_bytes_in_place_with_the_registers_gin_names() {
    let (output, mlir) =
        build("use app.darwin exit\n\n#entry\nstart() in 0 to 255:\n    exit(42)\n    0\n");
    assert_eq!(output.status.code(), Some(42), "{mlir}");
    assert!(
        mlir.contains("\".byte 48, 0, 128, 210, 1, 16, 0, 212\""),
        "{mlir}"
    );
    assert!(mlir.contains("\"={x16},={nzcv},{x0},~{memory}\""), "{mlir}");
    assert!(!mlir.contains("func.call @\"app.darwin.exit\""), "{mlir}");
}

#[test]
fn arguments_go_in_and_the_result_comes_back() {
    let main = "\
use app.arm64 Byte
use app.darwin exit, write

#entry
start() in 0 to 255:
    message [Byte; 3]: [104, 105, 10]
    written := write(1, ref message, 3)
    exit(written)
    0
";
    let (output, mlir) = build(main);
    assert_eq!(String::from_utf8_lossy(&output.stdout), "hi\n", "{mlir}");
    assert_eq!(output.status.code(), Some(3), "{mlir}");
}
