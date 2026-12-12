//! An array a function owns is handed to code as its address: a `mut` borrow, with no address
//! ever held as a number.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

use std::path::Path;
use std::process::Command;

const MAIN: &str = "\
use os.arm64 Instruction, return_to_caller
use os.macho function

#unrestricted
Byte is in 0 to 255

#unrestricted
Word is in 0 to 255

Table has
    cells [Byte; 4]
    third(self ref) Byte: deref self.cells.[2]
    end(self):
        Table(_) := self
        return

#unchecked
fill: function('app.fill', [
    0x39000001 as Instruction,
    0x39000401 as Instruction,
    0x39000801 as Instruction,
    0x39000C01 as Instruction,
    return_to_caller()
]) as (buffer mut [Byte; 4], value Word)

set(table mut Table):
    fill(mut table.cells, 7)

#entry
start() in 0 to 255:
    table: Table(cells: [0 as Byte; 4])
    set(table)
    seen: when table.third = 7 then 7 else 1
    table.end
    seen
";

#[test]
fn code_writes_through_a_borrowed_array_of_the_caller() {
    let directory = tempfile::tempdir().unwrap();
    let root: &Path = directory.path();
    for package in ["core", "os"] {
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(package);
        std::os::unix::fs::symlink(source.canonicalize().unwrap(), root.join(package)).unwrap();
    }
    std::fs::write(root.join("main.gin"), MAIN).unwrap();
    std::fs::write(
        root.join("mod.flask"),
        "#settings\nmodule: \"app\"\nversion: 0.1.0\ntarget: \"aarch64-apple-darwin\"\n\n#dependencies\ncore: \"./core\"\nos: \"./os\"\n",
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
