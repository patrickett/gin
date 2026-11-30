//! `core.maybe`: a value that may be missing. A missing pointer takes no room of its own: it is
//! the 0 no pointer ever is.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

use std::path::Path;
use std::process::Command;

const MAIN: &str = "\
use core.maybe Maybe
use core.memory Address, Pointer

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
        let root: &Path = directory.path();
        let core = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../core");
        std::os::unix::fs::symlink(core.canonicalize().unwrap(), root.join("core")).unwrap();
        std::fs::write(root.join("main.gin"), MAIN).unwrap();
        std::fs::write(
            root.join("mod.flask"),
            "#settings\nmodule: \"app\"\nversion: 0.1.0\ntarget: \"aarch64-apple-darwin\"\n\n#dependencies\ncore: \"./core\"\n",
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
            Some(10),
            "{profile}"
        );
    }
}
