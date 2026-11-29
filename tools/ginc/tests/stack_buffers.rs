//! An array a function owns is handed to an instruction as its address: a `mut` borrow in a
//! `#register` field, with no address ever held as a number.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

use std::path::Path;
use std::process::Command;

const TARGET: &str = include_str!("instruction_blocks/arm64.gin");

const MAIN: &str = "\
use app.arm64 Word, CallerSaved, branch_link

#unrestricted
Byte is in 0 to 255

Table has
    cells [Byte; 4]
    third(self ref) Byte: deref self.cells.[2]
    end(self):
        Table(_) := self
        return

Fill has
    #register('x0')
    buffer mut [Byte; 4]
    #register('x1')
    value Word
    #register('x2')
    count Word

set(table mut Table):
    after := branch_link('memset', Fill, CallerSaved, Fill(buffer: mut table.cells, value: 7, count: 4))

#entry
start() in 0 to 255:
    table: Table(cells: [0 as Byte; 4])
    set(table)
    seen: when table.third = 7 then 7 else 1
    table.end
    seen
";

#[test]
fn an_instruction_writes_through_a_borrowed_array_of_the_caller() {
    let directory = tempfile::tempdir().unwrap();
    let root: &Path = directory.path();
    std::fs::create_dir(root.join("arm64")).unwrap();
    std::fs::write(root.join("arm64/arm64.gin"), TARGET).unwrap();
    std::fs::write(root.join("main.gin"), MAIN).unwrap();
    std::fs::write(
        root.join("mod.flask"),
        "#settings\nmodule: \"app\"\nversion: 0.1.0\ntarget: \"aarch64-apple-darwin\"\n",
    )
    .unwrap();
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
    assert_eq!(Command::new(&program).status().unwrap().code(), Some(7));
}
