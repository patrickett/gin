//! Machine code that is a whole function: `write: bytes as (file Word, ...) Written` is called
//! like any Gin function, in the platform's convention, and returns with its own `ret`. No
//! register is named anywhere, in Gin or in the compiler.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]
use std::path::Path;
use std::process::{Command, Output};

const ARM64: &str = "\
#unrestricted
Byte is in 0 to 255
#unrestricted
Word is in 0 to 18446744073709551615

movz(target in 0 to 30, value in 0 to 0xFFFF) in 0 to 0xFFFFFFFF:
    0xD2800000 + value * 32 + target
svc(value in 0 to 0xFFFF) in 0 to 0xFFFFFFFF: 0xD4000001 + value * 32
cset_carry(target in 0 to 30) in 0 to 0xFFFFFFFF: 0x9A9F37E0 + target
ret() in 0 to 0xFFFFFFFF: 0xD65F03C0

low(word in 0 to 0xFFFFFFFF) Byte: word % 256

three(a in 0 to 0xFFFFFFFF, b in 0 to 0xFFFFFFFF, c in 0 to 0xFFFFFFFF) [Byte; 12]:
    [
        low(a), low(a / 256), low(a / 65536), low(a / 16777216)
        low(b), low(b / 256), low(b / 65536), low(b / 16777216)
        low(c), low(c / 256), low(c / 65536), low(c / 16777216)
    ]

four(a in 0 to 0xFFFFFFFF, b in 0 to 0xFFFFFFFF, c in 0 to 0xFFFFFFFF, d in 0 to 0xFFFFFFFF) [Byte; 16]:
    [
        low(a), low(a / 256), low(a / 65536), low(a / 16777216)
        low(b), low(b / 256), low(b / 65536), low(b / 16777216)
        low(c), low(c / 256), low(c / 65536), low(c / 16777216)
        low(d), low(d / 256), low(d / 65536), low(d / 16777216)
    ]
";

const DARWIN: &str = "\
use app.arm64 Byte, Word, movz, svc, cset_carry, ret, three, four

--- What `write` answers: how many bytes went, or with `failed` 1, the error number.
#unrestricted
Written has
    count Word
    failed in 0 to 1

--- Ends the program with `status`.
#unchecked
exit: three(movz(16, 1), svc(0x80), ret()) as (status Word)

--- Writes the first `length` bytes of `message` to `file`.
#unchecked
write: four(movz(16, 4), svc(0x80), cset_carry(1), ret())
    as (file Word, message ref [Byte; 3], length Word) Written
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

fn program(file: u32, answer: &str) -> String {
    format!(
        "\
use app.arm64 Byte
use app.darwin exit, write

#entry
start() in 0 to 255:
    message [Byte; 3]: [104, 105, 10]
    written := write({file}, ref message, 3)
    exit(written.{answer})
    0
"
    )
}

#[test]
fn a_whole_function_of_bytes_is_called_with_no_register_named() {
    let (output, mlir) = build(&program(1, "count"));
    assert_eq!(String::from_utf8_lossy(&output.stdout), "hi\n", "{mlir}");
    assert_eq!(output.status.code(), Some(3), "{mlir}");
    assert!(mlir.contains("\"naked\""), "{mlir}");
    assert!(!mlir.contains("{x"), "no register is named: {mlir}");
    assert!(!mlir.contains("~{"), "nothing is clobbered: {mlir}");
}

#[test]
fn the_carry_flag_comes_back_as_a_second_result() {
    let (output, _) = build(&program(99, "failed"));
    assert_eq!(output.status.code(), Some(1));
    let (output, _) = build(&program(99, "count"));
    assert_eq!(output.status.code(), Some(9), "EBADF");
    let (output, _) = build(&program(1, "failed"));
    assert_eq!(output.status.code(), Some(0));
}
