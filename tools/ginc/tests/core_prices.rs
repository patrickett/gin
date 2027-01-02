//! What `core`'s abstractions cost a release build: each compiles to the instructions of the
//! same work written by hand beside it, so a new LLVM changes both sides together.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

#[path = "support/disassembly.rs"]
mod disassembly;
#[path = "support/package.rs"]
mod package;

use disassembly::disassembled;
use package::{link_libraries, manifest};
use std::process::Command;

fn instructions(source: &str, functions: &[&str]) -> Vec<Vec<String>> {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    link_libraries(root);
    std::fs::write(root.join("mod.flask"), manifest("app")).unwrap();
    std::fs::write(root.join("main.gin"), source).unwrap();
    let out = root.join("out");
    let built = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "obj", "--profile", "release", "-o"])
        .arg(&out)
        .arg(root)
        .output()
        .unwrap();
    assert!(built.status.success(), "{built:?}");
    functions
        .iter()
        .map(|function| disassembled(&out, &format!("app.{function}")))
        .collect()
}

#[test]
fn asking_whether_a_pointer_is_missing_costs_a_comparison_with_zero() {
    let found = instructions(
        "core.maybe use Maybe
core.memory use Address, Pointer

#unrestricted
Byte is in 0 to 255

find(address Address) Maybe(Pointer(Byte)):
    when address > 0 then .Some(address as Pointer(Byte)) else .None

score(found Maybe(Pointer(Byte))) in 0 to 1:
    when found is
        .Some(at) then 1
        .None then 0

through_maybe(address Address) in 0 to 1: score(find(address))

by_hand(address Address) in 0 to 1: when address > 0 then 1 else 0
",
        &["through_maybe", "by_hand"],
    );
    assert_eq!(found[0], found[1]);
}

const BITS: &str = "core.int.bits use multiply_high, reverse_bytes
core.os.arm64 use Word

high(a Word, b Word) Word: multiply_high(a, b)

reversed(x Word) Word: reverse_bytes(x)
";

#[test]
fn a_bit_operation_of_core_is_one_instruction_where_it_is_called() {
    let found = instructions(BITS, &["high", "reversed"]);
    assert_eq!(found[0], ["umulh x0, x1, x0"]);
    assert_eq!(found[1], ["rev x0, x0"]);
}

#[test]
fn a_generic_call_elsewhere_in_the_module_changes_no_price() {
    let generic = BITS.replacen('\n', "\ncore.memory use Empty, Full, fill\n", 1)
        + "\nkept(value Word, slot Empty(Word)) Full(Word): fill(Word, slot, value)\n";
    let functions = ["high", "reversed"];
    assert_eq!(
        instructions(&generic, &functions),
        instructions(BITS, &functions)
    );
}
