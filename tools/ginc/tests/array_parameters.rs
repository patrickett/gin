//! Arrays a function owns, lent to other functions and written through there: a `mut` array
//! parameter in a loop, the same parameter passed on, an array held in a record, and a `mut` view
//! of the front of one.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

use std::process::Command;

const MAIN: &str = include_str!("array_parameters/main.gin");

const PARTS: &str = "\
#unrestricted
Byte is in 0 to 255

front(view mut [Byte; 4]):
    view.[1] :: 5
    return

peek(view ref [Byte; 4]) Byte: deref view.[1]

same(seen Byte, wanted Byte) in 0 to 1: when seen = wanted then 1 else 0

pick(table mut [Byte; 16], n in 0 to 8) in 0 to 1:
    when n = 4 then
        front(mut table.[2; n])
        return 1
    0

#entry
start() in 0 to 255:
    table: [0 as Byte; 16]
    front(mut table.[8; 4])
    a: same(deref table.[9], 5)
    b: same(deref table.[1], 0)
    c: same(peek(ref table.[8; 4]), 5)
    d: pick(table, 4)
    e: same(deref table.[3], 5)
    a + b + c + d + e
";

/// Builds `main` at both profiles and checks what each program exits with.
fn runs(main: &str, expected: i32) {
    for profile in ["debug", "release"] {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        std::fs::write(root.join("main.gin"), main).unwrap();
        std::fs::write(
            root.join("mod.flask"),
            "#settings\nmodule: \"app\"\nversion: 0.1.0\ntarget: \"aarch64-apple-darwin\"\n",
        )
        .unwrap();
        let program = root.join("program");
        let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
            .args(["--profile", profile, "--emit", "exe", "--output"])
            .arg(&program)
            .arg(root)
            .env_remove("GIN_PROFILE_JSON")
            .env_remove("GINC_TIMINGS")
            .env_remove("GINC_FAST_LLVM")
            .output()
            .unwrap();
        assert!(output.status.success(), "{profile}: {output:?}");
        assert_eq!(
            Command::new(&program).status().unwrap().code(),
            Some(expected),
            "{profile}"
        );
    }
}

// One for each of the eight values read back after a write made through a borrow.
#[test]
fn arrays_lent_to_functions_are_written_where_they_live() {
    runs(MAIN, 8);
}

// A part of an array goes where an array of that length is expected, and is written in place.
// The array holds bytes, so it goes out of scope with no loop to end it.
#[test]
fn a_part_of_an_array_is_lent_as_an_array_of_its_length() {
    runs(PARTS, 5);
}
