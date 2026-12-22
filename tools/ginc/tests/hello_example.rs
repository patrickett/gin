//! `examples/hello` builds as it stands and prints its constant, a changed copy of it and a text.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]
use std::path::Path;
use std::process::Command;

#[test]
fn hello_prints_its_texts() {
    let directory = tempfile::tempdir().unwrap();
    let program = directory.path().join("hello");
    let built = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "exe", "--output"])
        .arg(&program)
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/hello"))
        .output()
        .unwrap();
    assert!(built.status.success(), "{built:?}");
    let ran = Command::new(&program).output().unwrap();
    assert_eq!(ran.status.code(), Some(0));
    let printed = String::from_utf8(ran.stdout).unwrap();
    assert_eq!(printed, "hello, world!\nHELLO, WORLD!\nnaïve café\n");
}
