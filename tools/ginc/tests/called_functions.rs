//! Machine code is made for what the program calls, from its `#entry` on, and for nothing else.
#[path = "support/package.rs"]
mod package;

use std::process::Command;

use package::{link_libraries, manifest};

/// What `ginc` says of `main` beside a module `parts`, as MLIR: whether it built, and the text or
/// the messages.
fn mlir(parts: &str, main: &str) -> (bool, String) {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    link_libraries(root);
    std::fs::create_dir(root.join("parts")).unwrap();
    std::fs::write(root.join("mod.flask"), manifest("program")).unwrap();
    std::fs::write(root.join("parts/parts.gin"), parts).unwrap();
    std::fs::write(root.join("main.gin"), main).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "mlir"])
        .arg(root)
        .output()
        .unwrap();
    let text = match output.status.success() {
        true => output.stdout,
        false => output.stderr,
    };
    (output.status.success(), String::from_utf8(text).unwrap())
}

const PARTS: &str = "\
same(a, value a) a: value

far(n in 0 to 9) in 0 to 9: n
near(n in 0 to 9) in 0 to 18: same(far(n)) + n
unused(n in 0 to 9) in 0 to 9: far(n)
";

#[test]
fn only_what_the_entry_calls_is_lowered() {
    let main = "\
program.parts use near

helper(n in 0 to 9) in 0 to 18: near(n)
idle(n in 0 to 9) in 0 to 18: near(n)

#entry
start() in 0 to 18: helper(4)
";
    let (built, text) = mlir(PARTS, main);
    assert!(built, "{text}");
    for (name, made) in [
        ("program.start", true),
        ("program.helper", true),
        ("program.idle", false),
        ("program.parts.near", true),
        ("program.parts.far", true),
        ("program.parts.unused", false),
    ] {
        let defined = text.lines().any(|line| {
            line.contains(&format!("func.func @\"{name}\"")) && !line.contains("private")
        });
        assert_eq!(defined, made, "{name}\n{text}");
    }
}

/// Without an `#entry` the module is not a program yet: all of it is lowered.
#[test]
fn a_root_without_an_entry_is_lowered_whole() {
    let main = "\
program.parts use near

helper(n in 0 to 9) in 0 to 18: near(n)
idle(n in 0 to 9) in 0 to 18: 3
";
    let (built, text) = mlir(PARTS, main);
    assert!(built, "{text}");
    assert!(text.contains("func.func @\"program.helper\""), "{text}");
    assert!(text.contains("func.func @\"program.idle\""), "{text}");
    assert!(!text.contains("program.parts.unused"), "{text}");
}

/// Such a program asks for no library, and the linker takes it all the same.
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn a_program_that_calls_nothing_of_the_system_links() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let manifest = "#settings\nmodule: 'program'\nversion: 0.1.0\n";
    std::fs::write(root.join("mod.flask"), manifest).unwrap();
    std::fs::write(root.join("main.gin"), "#entry\nstart() in 0 to 255: 7\n").unwrap();
    let program = root.join("program");
    let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "exe", "--output"])
        .arg(&program)
        .arg(root)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(Command::new(&program).status().unwrap().code(), Some(7));
}
