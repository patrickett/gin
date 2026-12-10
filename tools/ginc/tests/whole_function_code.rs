//! Machine code that is a whole function: `write: system_call(4) as (file Word, ...) Answer` is
//! called like any Gin function, in the platform's convention, and returns with its own `ret`.
//! The code is the memory image of an array of instruction words that `os.arm64` encodes; no
//! register is named to the compiler.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]
use std::path::Path;
use std::process::{Command, Output};

fn build(main: &str) -> (Output, String) {
    let (program, directory) = built(main);
    let mlir = ginc(&directory.path().join("os"), &["mlir"]);
    (Command::new(&program).output().unwrap(), mlir)
}

/// `main` built as the program of a package that has `core` and `os`.
fn built(main: &str) -> (std::path::PathBuf, tempfile::TempDir) {
    let directory = tempfile::tempdir().unwrap();
    let output = compile(directory.path(), main);
    assert!(output.status.success(), "{output:?}");
    (directory.path().join("program"), directory)
}

fn compile(root: &Path, main: &str) -> Output {
    for package in ["core", "os"] {
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(package);
        std::os::unix::fs::symlink(source.canonicalize().unwrap(), root.join(package)).unwrap();
    }
    std::fs::write(root.join("main.gin"), main).unwrap();
    std::fs::write(
        root.join("mod.flask"),
        "#settings\nmodule: \"app\"\nversion: 0.1.0\ntarget: \"aarch64-apple-darwin\"\n\n#dependencies\ncore: \"./core\"\nos: \"./os\"\n",
    )
    .unwrap();
    Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "exe", "--output"])
        .arg(root.join("program"))
        .arg(root)
        .env_remove("GINC_FAST_LLVM")
        .output()
        .unwrap()
}

fn ginc(root: &Path, emit: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .arg("--emit")
        .args(emit)
        .arg(root)
        .env_remove("GINC_FAST_LLVM")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

/// A program that writes `length` bytes from `address` to `file` and exits with what `field` of
/// the answer holds.
fn program(file: u32, address: u64, length: u32, field: &str) -> String {
    format!(
        "\
use os.darwin exit, write

#entry
start() in 0 to 255:
    written: write({file}, {address}, {length})
    exit(written.{field} % 256)
    0
"
    )
}

#[test]
fn a_whole_function_is_its_instruction_words_with_no_register_named() {
    let (output, mlir) = build(&program(1, 0, 0, "value"));
    assert_eq!(output.status.code(), Some(0), "{mlir}");
    assert!(mlir.contains("\"naked\""), "{mlir}");
    assert!(
        mlir.contains(".4byte "),
        "one word for each instruction: {mlir}"
    );
    assert!(!mlir.contains("{x"), "no register is named: {mlir}");
    assert!(!mlir.contains("~{"), "nothing is clobbered: {mlir}");
}

/// `read` writes into an array the program owns, through its address: the array is where it was
/// when the call returns, whatever the kernel left in the other registers.
#[test]
fn an_array_lent_mut_is_written_where_it_is() {
    let main = "\
use os.arm64 Word
use os.darwin Answer, exit, system_call

#unrestricted
Byte is in 0 to 255

#unchecked
read: system_call(3) as (file Word, buffer mut [Byte; 4], length Word) Answer

#entry
start():
    buffer: [0 as Byte; 4]
    got: read(0, mut buffer, 4)
    when buffer.[2] = 67 then exit(got.value) else exit(200)
";
    let (program, _directory) = built(main);
    let mut child = Command::new(&program)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    std::io::Write::write_all(child.stdin.as_mut().unwrap(), b"ABCD").unwrap();
    assert_eq!(child.wait().unwrap().code(), Some(4));
}

#[test]
fn a_number_lent_mut_to_machine_code_is_refused() {
    let main = "\
use os.arm64 Word
use os.darwin Answer, system_call

#unchecked
bump: system_call(3) as (file mut Word) Answer
";
    let directory = tempfile::tempdir().unwrap();
    let output = compile(directory.path(), main);
    assert!(!output.status.success());
    let messages = String::from_utf8_lossy(&output.stderr);
    assert!(messages.contains("must be an array"), "{messages}");
}

#[test]
fn the_carry_flag_comes_back_as_a_second_result() {
    let (output, _) = build(&program(99, 0, 0, "failed"));
    assert_eq!(output.status.code(), Some(1));
    let (output, _) = build(&program(99, 0, 0, "value"));
    assert_eq!(output.status.code(), Some(9), "EBADF");
    let (output, _) = build(&program(1, 8, 5, "value"));
    assert_eq!(
        output.status.code(),
        Some(14),
        "EFAULT: the address and length arrived"
    );
    let (output, _) = build(&program(1, 0, 0, "failed"));
    assert_eq!(output.status.code(), Some(0));
}
