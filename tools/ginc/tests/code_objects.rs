//! A code binding is an object file: `write: import('app.write', 'write', '-lSystem') as (...) Word` is one
//! that `os.macho` worked out while compiling. The compiler writes it beside the modules' objects,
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

/// `main` built as the program of a package that has `core` and `os`.
fn built(main: &str) -> (std::path::PathBuf, tempfile::TempDir) {
    let directory = tempfile::tempdir().unwrap();
    let output = compile(directory.path(), main);
    assert!(output.status.success(), "{output:?}");
    (directory.path().join("program"), directory)
}

fn compile(root: &Path, main: &str) -> Output {
    emit(root, main, "exe", "program")
}

/// `main` as the program of a package that has `core` and `os`, emitted as `kind` at `output`.
fn emit(root: &Path, main: &str, kind: &str, output: &str) -> Output {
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

/// A program that writes `length` bytes from `address` to `file` and exits with what `field` of
/// the answer holds.
fn program(file: u32, address: u64, length: u32, field: &str) -> String {
    format!(
        "\
os.darwin use write
os.macho use start
os.process use Process

#entry
#unchecked
main: start('app.enter') as (process Process)

enter(process Process):
    written: write({file}, {address}, {length})
    process.exit(written.{field} % 256)
"
    )
}

#[test]
fn a_function_of_libsystem_is_called_through_an_object_that_gin_built() {
    let main = "\
os.arm64 use Word
os.macho use import, start

#unrestricted
Byte is in 0 to 255

#unchecked
put: import('app.put', 'write', '-lSystem') as (file Word, buffer ref [Byte; 6], length Word) Word

#entry
#unchecked
main: start('app.enter') as () in 0 to 255

enter() in 0 to 255:
    text: [104 as Byte, 101 as Byte, 108 as Byte, 108 as Byte, 111 as Byte, 10 as Byte]
    written: put(1, text, 6)
    when written = 6 then return 0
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
os.arm64 use Word, move_wide, return_to_caller, x0
os.macho use function, start
os.process use Process

#unchecked
seven: function('app.seven', [move_wide(x0, 7), return_to_caller()]) as () Word

#entry
#unchecked
main: start('app.enter') as (process Process)

enter(process Process): process.exit(seven())
";
    let (program, _directory) = built(main);
    assert_eq!(Command::new(&program).status().unwrap().code(), Some(7));
    assert_eq!(imports(&program), "_exit\n");
}

#[test]
fn a_function_of_many_instructions_is_one_object() {
    let main = "\
os.arm64 use Instruction, Word, move_wide, return_to_caller, x0
os.macho use function, start
os.process use Process

body() [Instruction; 16384]:
    words: [move_wide(x0, 7); 16384]
    words.[16383] :: return_to_caller()
    words

#unchecked
seven: function('app.seven', body()) as () Word

#entry
#unchecked
main: start('app.enter') as (process Process)

enter(process Process): process.exit(seven())
";
    let (program, _directory) = built(main);
    assert_eq!(Command::new(&program).status().unwrap().code(), Some(7));
}

#[test]
fn code_that_cannot_be_worked_out_says_what_stopped_it() {
    let main = "\
os.arm64 use Instruction, Word, return_to_caller
os.macho use function

words(name Text) [Instruction; 1]:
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

/// The object is the bytes of the array `os.macho` worked out, defines the symbol the binding is
/// called by, and names no version of the system: the linker gives the program its own.
#[test]
fn an_object_is_its_array_and_defines_its_binding() {
    let main = "\
os.arm64 use Word
os.macho use import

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
    let (output, mlir) = build(&program(1, 0, 0, "value"));
    assert_eq!(output.status.code(), Some(0), "{mlir}");
    let (program, _directory) = built(&program(1, 0, 0, "value"));
    let imports = imports(&program);
    assert!(imports.contains("_write\n"), "{imports}");
    assert!(imports.contains("_exit\n"), "{imports}");
    assert!(!imports.contains("_mmap"), "{imports}");
    let symbols = Command::new("nm").arg(&program).output().unwrap();
    let symbols = String::from_utf8_lossy(&symbols.stdout);
    assert!(!symbols.contains("os.macho."), "{symbols}");
    assert!(!symbols.contains("libsystem_map"), "{symbols}");
}

/// `read` writes into an array the program owns, through its address: the array is where it was
/// when the call returns.
#[test]
fn an_array_lent_mut_is_written_where_it_is() {
    let main = "\
os.arm64 use Word
os.macho use import, start
os.process use Process

#unrestricted
Byte is in 0 to 255

#unchecked
read: import('app.read', 'read', '-lSystem') as (file Word, buffer mut [Byte; 4], length Word) Word

#entry
#unchecked
main: start('app.enter') as (process Process)

enter(process Process):
    buffer: [0 as Byte; 4]
    got: read(0, mut buffer, 4)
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
os.arm64 use Word
os.macho use import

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

/// The process the system starts is linear: a program that takes it must end it, and ends with
/// the status it gives.
#[test]
fn a_program_ends_the_process_it_is_given() {
    let main = "\
os.macho use start
os.process use Process

#entry
#unchecked
main: start('app.enter') as (process Process)

enter(process Process):
    count: process.count
    process.exit(count * 10)
";
    let (program, _directory) = built(main);
    let status = Command::new(&program).args(["a", "b"]).status().unwrap();
    assert_eq!(status.code(), Some(30));
    let dropped = "\
os.macho use start
os.process use Process

#entry
#unchecked
main: start('app.enter') as (process Process)

enter(process Process):
    count: process.count
    count
";
    let directory = tempfile::tempdir().unwrap();
    let output = compile(directory.path(), dropped);
    assert!(!output.status.success());
    let messages = String::from_utf8_lossy(&output.stderr);
    assert!(messages.contains("source-check-unconsumed"), "{messages}");
}

/// The `#entry` is the object `os.macho` builds: `main`, one branch to the function it names. The
/// linker is told no entry; it starts the program at `main`, as it starts any, and the function
/// is given what the system gives `main`, untouched.
#[test]
fn the_system_enters_a_program_by_the_object_of_its_entry() {
    let main = "\
os.macho use start
os.process use Process

#entry
#unchecked
main: start('app.enter') as (process Process)

enter(process Process):
    count: process.count
    process.exit(count * 10)
";
    let (program, directory) = built(main);
    let status = Command::new(&program).args(["a", "b"]).status().unwrap();
    assert_eq!(status.code(), Some(30));
    let symbols = Command::new("nm").arg(&program).output().unwrap();
    let symbols = String::from_utf8_lossy(&symbols.stdout);
    let address = |symbol: &str| {
        let line = symbols
            .lines()
            .find(|line| line.ends_with(&format!(" T {symbol}")))
            .unwrap_or_else(|| panic!("no {symbol} in {symbols}"));
        u64::from_str_radix(line.split(' ').next().unwrap(), 16).unwrap()
    };
    let commands = Command::new("otool")
        .arg("-l")
        .arg(&program)
        .output()
        .unwrap();
    let commands = String::from_utf8_lossy(&commands.stdout);
    let entry = commands[commands.find("cmd LC_MAIN").unwrap()..]
        .lines()
        .find_map(|line| line.trim().strip_prefix("entryoff "))
        .unwrap()
        .parse::<u64>()
        .unwrap();
    assert_eq!(entry, address("_main") - address("__mh_execute_header"));
    assert!(address("_app.enter") > 0);
    let objects = directory.path().join("objects");
    ginc(
        directory.path(),
        &["obj", "--output", objects.to_str().unwrap()],
    );
    let symbols = Command::new("nm")
        .arg(objects.join("app.main.code.o"))
        .output()
        .unwrap();
    let symbols = String::from_utf8_lossy(&symbols.stdout);
    assert!(symbols.contains("T _main\n"), "{symbols}");
    assert!(symbols.contains("U _app.enter\n"), "{symbols}");
}
