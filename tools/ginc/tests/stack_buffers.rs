//! An array a function owns is handed to code as its address: a `mut` borrow, with no address
//! ever held as a number.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

#[path = "support/package.rs"]
mod support;
use std::process::Command;

const MAIN: &str = "\
core.os.arm64 use Instruction, return_to_caller
core.os.macho use function

#unrestricted
Byte is in 0 to 255

#unrestricted
Word is in 0 to 255

Table has
    cells [Byte; 4]
    third(self ref) Byte: self.cells.[2]
    end(self):
        self is Table(...)
        return

#unchecked
fill: function('app.fill', [
    0x39000001 as Instruction,
    0x39000401 as Instruction,
    0x39000801 as Instruction,
    0x39000C01 as Instruction,
    return_to_caller()
]) as (buffer mut [Byte; 4], value Word)

set(table mut Table, value Word):
    fill(table.cells, value)

#entry
start(n in 0 to 9) in 0 to 255:
    table: Table(cells: [0 as Byte; 4])
    set(table, n + 7)
    seen in domain of Byte: table.third
    table.end
    seen
";

#[test]
fn code_writes_through_a_borrowed_array_of_the_caller() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    support::write_program(root, "app", MAIN);
    let program = root.join("program");
    let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "exe", "--output"])
        .arg(&program)
        .arg(root)
        .env_remove("GIN_PROFILE_JSON")
        .env_remove("GINC_TIMINGS")
        .env_remove("GINC_FAST_LLVM")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    for n in [0, 9] {
        assert_eq!(support::status(&program, n), Some(n as i32 + 7), "{n}");
    }
}
