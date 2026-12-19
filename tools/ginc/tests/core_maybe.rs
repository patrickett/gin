//! `core.maybe`: a value that may be missing. A missing pointer takes no room of its own: it is
//! the 0 no pointer ever is.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

#[path = "support/package.rs"]
mod support;
use std::process::Command;

const MAIN: &str = "\
core.maybe use Maybe
core.memory use Address, Pointer

#unrestricted
Byte is in 0 to 255

size() in 8 to 8: #size(Maybe(Pointer(Byte)))

find(address Address) Maybe(Pointer(Byte)):
    when address > 0 then .Some(address as Pointer(Byte)) else .None

score(found Maybe(Pointer(Byte))) in 0 to 1:
    when found is
        .Some(at) then 1
        .None then 0

#entry
start() in 0 to 255: score(find(16)) * 10 + score(find(0))
";

#[test]
fn a_missing_pointer_is_the_zero_no_pointer_is() {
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
        assert_eq!(
            Command::new(&program).status().unwrap().code(),
            Some(10),
            "{profile}"
        );
    }
}
