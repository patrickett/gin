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

const SWAPPED: &str = "\
#unrestricted
Byte is in 0 to 255

spread(target mut [Byte; 8], source ref [Byte; 8], at in 0 to 7):
    for i in 0 to 7 do
        target.[i] :: deref source.[at]
    return

same(seen Byte, wanted Byte) in 0 to 1: when seen = wanted then 1 else 0

#entry
start() in 0 to 255:
    a: [1 as Byte; 8]
    b: [2 as Byte; 8]
    spread(a, b, 0)
    b.[3] :: 9
    spread(b, a, 3)
    same(deref a.[5], 2) + same(deref b.[3], 2) + same(deref b.[0], 2)
";

// Each array parameter is a scope of its own for LLVM: `target` is written, `source` only read,
// and LLVM may keep `source.[at]` in a register across the writes. The same function called
// with its arrays the other way round, both copies inlined into one body, still reads what each
// call wrote.
#[test]
fn array_parameters_are_apart_for_llvm_and_a_call_with_them_swapped_still_sees_its_writes() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    std::fs::write(root.join("main.gin"), SWAPPED).unwrap();
    std::fs::write(
        root.join("mod.flask"),
        "#settings\nmodule: \"app\"\nversion: 0.1.0\ntarget: \"aarch64-apple-darwin\"\n",
    )
    .unwrap();
    let mlir = root.join("out.mlir");
    let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "mlir", "--output"])
        .arg(&mlir)
        .arg(root)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let text = std::fs::read_to_string(&mlir).unwrap();
    assert_eq!(text.matches("noalias.scope.decl").count(), 2, "{text}");
    assert!(text.contains("alias_scopes = [#llvm.alias_scope<id = \"spread.0\""));
    assert!(text.contains("noalias_scopes = [#llvm.alias_scope<id = \"spread.1\""));
    runs(SWAPPED, 3);
}

const LISTED: &str = "\
#unrestricted
Byte is in 0 to 255

bump(values mut [Byte; 3], at in 0 to 2):
    values.[at] :: 7
    return

same(seen Byte, wanted Byte) in 0 to 1: when seen = wanted then 1 else 0

#entry
start() in 0 to 255:
    values: [3 as Byte, 4 as Byte, 250 as Byte]
    bump(mut values, 1)
    same(deref values.[0], 3) + same(deref values.[1], 7) + same(deref values.[2], 250)
";

// An array written out element by element is built where the program runs, and can be written.
#[test]
fn an_array_listed_element_by_element_is_built_at_run_time() {
    runs(LISTED, 3);
}
