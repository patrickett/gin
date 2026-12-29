//! A code binding is an object file: `write: import('app.write', 'write', '-lSystem') as (...) Word` is one
//! that `core.os.macho` worked out while compiling. The compiler writes it beside the modules' objects,
//! gives it to the linker, and calls the function by name; it knows nothing of Mach-O, arm64 or
//! libSystem.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]
use std::path::Path;
use std::process::{Command, Output};

fn build(main: &str) -> (Output, String) {
    let (program, directory) = built(main);
    let mlir = ginc(directory.path(), &["mlir"]);
    (Command::new(&program).output().unwrap(), mlir)
}

/// `main` built as the program of a package that has `core`.
fn built(main: &str) -> (std::path::PathBuf, tempfile::TempDir) {
    let directory = tempfile::tempdir().unwrap();
    let output = compile(directory.path(), main);
    assert!(output.status.success(), "{output:?}");
    (directory.path().join("program"), directory)
}

fn compile(root: &Path, main: &str) -> Output {
    emit(root, main, "exe", "program")
}

/// `main` as the program of a package that has `core`, emitted as `kind` at `output`.
fn emit(root: &Path, main: &str, kind: &str, output: &str) -> Output {
    for package in ["core"] {
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(package);
        std::os::unix::fs::symlink(source.canonicalize().unwrap(), root.join(package)).unwrap();
    }
    std::fs::write(root.join("main.gin"), main).unwrap();
    std::fs::write(
        root.join("mod.flask"),
        "#settings\nmodule: \"app\"\nversion: 0.1.0\ntarget: \"aarch64-apple-darwin\"\n\n#dependencies\ncore: \"./core\"\n",
    )
    .unwrap();
    Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", kind, "--output"])
        .arg(root.join(output))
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

fn imports(program: &Path) -> String {
    let output = Command::new("nm").arg("-u").arg(program).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

/// Writes to its standard output through a file of its own, and exits with how many bytes went, or
/// with the error number when it has no output.
const WRITES: &str = "\
core.os.arm64 use Word
core.os.darwin use File, Opened, Process, duplicate, write

say(file File) Word:
    written: write(file, 'hello\\n', 6)
    closed: file.close
    written.value

none(number Word) Word: number + 100

#entry
start(process Process):
    status: when duplicate(1) is
        .Open(file) then say(file)
        .Failed(number) then none(number)
    process.exit(status)
";

#[test]
fn a_function_of_libsystem_is_called_through_an_object_that_gin_built() {
    let main = "\
core.os.arm64 use Word
core.os.macho use import

#unrestricted
Byte is in 0 to 255

#unchecked
put: import('app.put', 'write', '-lSystem') as (file Word, buffer ref [Byte; 6], length Word) Word

#entry
start() in 0 to 255:
    text: [104 as Byte, 101 as Byte, 108 as Byte, 108 as Byte, 111 as Byte, 10 as Byte]
    written: put(1, text, 6)
    when written = 6 return 0
    1
";
    let (program, directory) = built(main);
    let output = Command::new(&program).output().unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(output.stdout, b"hello\n");
    assert_eq!(imports(&program), "_write\n");
    let mlir = ginc(directory.path(), &["mlir"]);
    assert!(
        mlir.contains("func.func private @\"app.put\"(i64, i64, i64) -> i64"),
        "declared, not defined: {mlir}"
    );
    assert!(!mlir.contains("inline_asm"), "{mlir}");
}

#[test]
fn instruction_words_are_a_function_through_an_object_that_gin_built() {
    let main = "\
core.os.arm64 use Word, move_wide, return_to_caller, x0
core.os.macho use function
core.os.darwin use Process

#unchecked
seven: function('app.seven', [move_wide(x0, 7), return_to_caller()]) as () Word

#entry
start(process Process):
    process.exit(seven())
";
    let (program, _directory) = built(main);
    assert_eq!(Command::new(&program).status().unwrap().code(), Some(7));
    assert_eq!(imports(&program), "_exit\n");
}

#[test]
fn a_function_of_many_instructions_is_one_object() {
    let main = "\
core.os.arm64 use Instruction, Word, move_wide, return_to_caller, x0
core.os.macho use function
core.os.darwin use Process

body() [Instruction; 16384]:
    words: [move_wide(x0, 7); 16384]
    words.[16383] :: return_to_caller()
    words

#unchecked
seven: function('app.seven', body()) as () Word

#entry
start(process Process):
    process.exit(seven())
";
    let (program, _directory) = built(main);
    assert_eq!(Command::new(&program).status().unwrap().code(), Some(7));
}

#[test]
fn code_that_cannot_be_worked_out_says_what_stopped_it() {
    let main = "\
core.os.arm64 use Instruction, Word, return_to_caller
core.os.macho use function

#unrestricted
Byte is in 0 to 255

words(n in 0 to 255, name ref [Byte; n]) [Instruction; 1]:
    when name is
        'arm' then [return_to_caller()]
        else #todo

#unchecked
seven: function('app.seven', words('other')) as () Word

#entry
start() in 0 to 255: seven() % 256
";
    let directory = tempfile::tempdir().unwrap();
    let output = compile(directory.path(), main);
    assert!(!output.status.success());
    let messages = String::from_utf8_lossy(&output.stderr);
    assert!(
        messages.contains(
            "the code of `seven` is not known while compiling: `words('other')` reached a `#todo`"
        ),
        "{messages}"
    );
}

/// The object is the bytes of the array `core.os.macho` worked out, defines the symbol the binding is
/// called by, and names no version of the system: the linker gives the program its own.
#[test]
fn an_object_is_its_array_and_defines_its_binding() {
    let main = "\
core.os.arm64 use Word
core.os.macho use import

#unchecked
put: import('app.put', 'write', '-lSystem') as (file Word, length Word) Word

#entry
start() in 0 to 255: put(1, 0) % 256
";
    let directory = tempfile::tempdir().unwrap();
    let output = emit(directory.path(), main, "obj", "objects");
    assert!(output.status.success(), "{output:?}");
    let object = directory.path().join("objects/app.put.code.o");
    assert_eq!(std::fs::metadata(&object).unwrap().len(), 633 + 7 + 5);
    let stripped = directory.path().join("stripped.o");
    let strip = Command::new("strip")
        .arg("-x")
        .arg(&object)
        .arg("-o")
        .arg(&stripped)
        .output()
        .unwrap();
    assert!(strip.status.success(), "{strip:?}");
    let symbols = Command::new("nm").arg(&object).output().unwrap();
    let symbols = String::from_utf8_lossy(&symbols.stdout);
    assert!(symbols.contains("T _app.put\n"), "{symbols}");
    assert!(symbols.contains("U _write\n"), "{symbols}");
    let commands = Command::new("otool")
        .arg("-l")
        .arg(&object)
        .output()
        .unwrap();
    let commands = String::from_utf8_lossy(&commands.stdout);
    assert!(commands.contains("minos 0.0"), "{commands}");
    assert!(commands.contains("cmd LC_LINKER_OPTION"), "{commands}");
    assert!(commands.contains("string #1 -lSystem"), "{commands}");
}

#[test]
fn only_the_code_a_program_calls_is_linked() {
    let (output, mlir) = build(WRITES);
    assert_eq!(output.stdout, b"hello\n");
    assert_eq!(output.status.code(), Some(6), "{mlir}");
    let (program, _directory) = built(WRITES);
    let imports = imports(&program);
    assert!(imports.contains("_write\n"), "{imports}");
    assert!(imports.contains("_exit\n"), "{imports}");
    assert!(!imports.contains("_mmap"), "{imports}");
    let symbols = Command::new("nm").arg(&program).output().unwrap();
    let symbols = String::from_utf8_lossy(&symbols.stdout);
    assert!(!symbols.contains("core.os.macho."), "{symbols}");
    assert!(!symbols.contains("os.memory._map"), "{symbols}");
}

/// `read` writes into an array the program owns, through its address: the array is where it was
/// when the call returns.
#[test]
fn an_array_lent_mut_is_written_where_it_is() {
    let main = "\
core.os.arm64 use Word
core.os.macho use import
core.os.darwin use Process

#unrestricted
Byte is in 0 to 255

#unchecked
read: import('app.read', 'read', '-lSystem') as (file Word, buffer mut [Byte; 4], length Word) Word

#entry
start(process Process):
    buffer: [0 as Byte; 4]
    got: read(0, buffer, 4)
    status: when buffer.[2] = 67 then got else 200
    process.exit(status)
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
fn a_number_lent_mut_to_code_is_refused() {
    let main = "\
core.os.arm64 use Word
core.os.macho use import

#unchecked
bump: import('app.bump', 'read', '-lSystem') as (file mut Word) Word
";
    let directory = tempfile::tempdir().unwrap();
    let output = compile(directory.path(), main);
    assert!(!output.status.success());
    let messages = String::from_utf8_lossy(&output.stderr);
    assert!(messages.contains("must be an array"), "{messages}");
}

#[test]
fn a_failure_answers_the_error_number_libsystem_left() {
    let (program, _directory) = built(WRITES);
    let status = Command::new("sh")
        .args(["-c", "exec \"$0\" >&-"])
        .arg(&program)
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(109), "EBADF");
}

/// What the operating system gives has one owner, and only marked code makes one.
#[test]
fn what_the_system_gives_is_not_forged_dropped_or_used_twice() {
    let file = "core.os.darwin use File, Process, seek\n";
    let memory = "core.memory use Region, dissolve\n";
    for (source, code) in [
        (
            format!("{file}forge() File: File(number: 1)\n"),
            "source-check-privacy",
        ),
        (
            format!("{file}forge() Process: Process(count: 0, arguments: 0, environment: 0)\n"),
            "source-check-privacy",
        ),
        (
            format!("{memory}forge() Region: Region(address: 4096, length: 8)\n"),
            "source-check-privacy",
        ),
        (
            "core.os.darwin use _exit\nleave(): _exit(0)\n".to_owned(),
            "source-check-unknown-name",
        ),
        (
            "core.memory use region\n".to_owned(),
            "source-check-unknown-name",
        ),
        (
            format!("{file}lose(file File) in 0 to 1: 0\n"),
            "source-check-unconsumed",
        ),
        (
            format!(
                "{file}again(file File) in 0 to 1:\n    first: file.close\n    second: file.close\n    0\n"
            ),
            "source-check-use-after-move",
        ),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let output = compile(directory.path(), &source);
        assert!(!output.status.success(), "{source}");
        let messages = String::from_utf8_lossy(&output.stderr);
        assert!(messages.contains(code), "{source}\n{messages}");
    }
}

#[test]
fn the_system_reads_and_writes_only_arrays_the_program_lends() {
    let echo = |length: u32| {
        format!(
            "\
core.os.arm64 use Word
core.os.darwin use File, Opened, Process, duplicate, read, write
core.os.macho use Byte

echo(input File, output File) Word:
    buffer: [0 as Byte; 8]
    got: read(input, buffer, {length})
    sent: write(output, buffer, 4)
    first: input.close
    second: output.close
    got.value % 10 * 10 + sent.value % 10

lost(file File) Word:
    closed: file.close
    100

none(number Word) Word: number + 100

from(input File) Word:
    when duplicate(1) is
        .Open(output) then echo(input, output)
        .Failed(number) then lost(input)

#entry
start(process Process):
    status: when duplicate(0) is
        .Open(input) then from(input)
        .Failed(number) then none(number)
    process.exit(status)
"
        )
    };
    let (program, _directory) = built(&echo(8));
    let mut child = Command::new(&program)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    std::io::Write::write_all(child.stdin.as_mut().unwrap(), b"ABCD").unwrap();
    drop(child.stdin.take());
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(44));
    assert_eq!(output.stdout, b"ABCD");

    let number = echo(8).replace("read(input, buffer, 8)", "read(input, 4096, 8)");
    for (main, refusal) in [
        (echo(9), "source-check-unproved"),
        (number, "source-check-type"),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let output = compile(directory.path(), &main);
        assert!(!output.status.success(), "{main}");
        let messages = String::from_utf8_lossy(&output.stderr);
        assert!(messages.contains(refusal), "{messages}");
    }
}

/// The process a program begins is linear: the program must end it, and ends with the status it
/// gives.
#[test]
fn a_program_ends_the_process_it_begins() {
    let main = "\
core.os.darwin use Process

#entry
start(process Process):
    count: process.count
    process.exit(count * 10)
";
    let (program, _directory) = built(main);
    let status = Command::new(&program).args(["a", "b"]).status().unwrap();
    assert_eq!(status.code(), Some(30));
    let dropped = "\
core.os.darwin use Process

#entry
start(process Process):
    count: process.count
    count
";
    let directory = tempfile::tempdir().unwrap();
    let output = compile(directory.path(), dropped);
    assert!(!output.status.success());
    let messages = String::from_utf8_lossy(&output.stderr);
    assert!(messages.contains("source-check-unconsumed"), "{messages}");
}

/// Code takes an array of any length as its address: the length is known to the checker alone, and
/// every length calls the same symbol.
#[test]
fn code_is_lent_arrays_of_any_length() {
    let main = "\
core.os.arm64 use Word
core.os.macho use import
core.os.darwin use Process

#unrestricted
Byte is in 0 to 255

#unchecked
put: import('app.put', 'write', '-lSystem')
    as (n in 1 to 255, file Word, text ref [Byte; n], length Word where <= n) Word

#entry
start(process Process):
    first: put(1, 'one\\n', 4)
    second: put(1, 'three\\n', 6)
    process.exit((first % 100) + (second % 100))
";
    let (program, directory) = built(main);
    let output = Command::new(&program).output().unwrap();
    assert_eq!(output.stdout, b"one\nthree\n");
    assert_eq!(output.status.code(), Some(10));
    let mlir = ginc(directory.path(), &["mlir"]);
    let declared = "func.func private @\"app.put\"(i64, i64, i64) -> i64";
    assert_eq!(mlir.matches(declared).count(), 1, "{mlir}");

    let directory = tempfile::tempdir().unwrap();
    let past = main.replace("'one\\n', 4", "'one\\n', 5");
    assert_ne!(past, main);
    let output = compile(directory.path(), &past);
    assert!(!output.status.success());
    let messages = String::from_utf8_lossy(&output.stderr);
    assert!(messages.contains("source-check-unproved"), "{messages}");
}

#[test]
fn a_function_type_leaves_out_the_names_nothing_reads() {
    let main = "\
core.os.arm64 use Word, move_wide, return_to_caller, x0
core.os.macho use function
core.os.darwin use Process

#unchecked
seven: function('app.seven', [move_wide(x0, 7), return_to_caller()]) as (Word, Word) Word

#entry
start(process Process): process.exit(seven(1, 2))
";
    let (program, _directory) = built(main);
    assert_eq!(Command::new(&program).status().unwrap().code(), Some(7));
}
