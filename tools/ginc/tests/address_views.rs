//! Memory written through a view of an address that a `ref` receiver holds: the view lends the
//! memory, so a method that only reads its receiver writes the bytes behind its address.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

#[path = "support/package.rs"]
mod support;
use std::process::Command;

const MAIN: &str = "\
core.memory use Address, dissolve
core.os.memory use Reserved, leak, reserve

#unrestricted
Byte is in 0 to 255

#unrestricted
Place has
    start Address

    #unchecked
    store(self ref, value Byte):
        at := self.start
        bytes: at as mut [Byte; 1]
        bytes.[0] :: value

    #unchecked
    put(self ref, value Byte):
        bytes: self.start as mut [Byte; 1]
        bytes.[0] :: value

    #unchecked
    load(self ref) Byte:
        bytes := self.start as ref [Byte; 1]
        deref bytes.[0]

same(seen Byte, wanted Byte) in 0 to 1: when seen = wanted then 1 else 0

#entry
start(n in 0 to 9) in 0 to 255:
    reserve(16) is Reserved(lease, memory)
    leak(lease)
    span := dissolve(memory)
    when span.length = 0 return 255
    place := Place(start: span.address)
    place.store((n + 3) as Byte)
    first := place.load
    place.put((n + 7) as Byte)
    second := place.load
    same(first, (n + 3) as Byte) + 2 * same(second, (n + 7) as Byte)
";

// Each byte read back is the one the method wrote through its view, for every input.
#[test]
fn a_method_of_a_ref_receiver_writes_the_memory_behind_its_address() {
    for profile in ["debug", "release"] {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        support::write_program(root, "app", MAIN);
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
        for input in [0, 4, 9] {
            assert_eq!(
                support::status(&program, input),
                Some(3),
                "{profile}: {input}"
            );
        }
    }
}
