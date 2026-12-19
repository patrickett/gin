//! A program takes from libSystem only the functions it calls: copying a large array and dividing
//! a number wider than a register are done by its own code, so the executable imports `exit`
//! alone. Nor does it carry what only the compiler ran: the encoders and the object-file builder
//! its code was worked out with.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

#[path = "support/package.rs"]
mod support;
use std::path::Path;
use std::process::Command;

const MAIN: &str = "\
os.darwin use exit

#unrestricted
Byte is in 0 to 255

filled(value Byte) [Byte; 600]: [value; 600]

spread(a in 0 to 1099511627775, b in 0 to 1099511627775) in 0 to 255: a * b / 1000037 % 256

#entry
start() in 0 to 255:
    table: filled(9)
    when table.[0] = 9 and table.[599] = 9
        then exit(spread(1099511627775, 1000003))
        else exit(1)
    0
";

fn build(profile: &str) -> (tempfile::TempDir, std::process::Output) {
    let directory = tempfile::tempdir().unwrap();
    let root: &Path = directory.path();
    for package in ["core", "os"] {
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(package);
        std::os::unix::fs::symlink(source.canonicalize().unwrap(), root.join(package)).unwrap();
    }
    std::fs::write(root.join("main.gin"), support::entered("app", MAIN)).unwrap();
    std::fs::write(
        root.join("mod.flask"),
        "#settings\nmodule: \"app\"\nversion: 0.1.0\ntarget: \"aarch64-apple-darwin\"\n\n#dependencies\ncore: \"./core\"\nos: \"./os\"\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "exe", "--profile", profile, "--output"])
        .arg(root.join("program"))
        .arg(root)
        .env_remove("GINC_FAST_LLVM")
        .output()
        .unwrap();
    (directory, output)
}

#[test]
fn a_program_imports_only_what_it_calls_and_runs() {
    for profile in ["debug", "release"] {
        let (directory, output) = build(profile);
        assert!(output.status.success(), "{profile}: {output:?}");
        let program = directory.path().join("program");
        let imports = Command::new("nm").arg("-u").arg(&program).output().unwrap();
        assert!(imports.status.success(), "{imports:?}");
        assert_eq!(
            String::from_utf8_lossy(&imports.stdout),
            "_exit\n",
            "{profile}"
        );
        let symbols = Command::new("nm").arg(&program).output().unwrap();
        let symbols = String::from_utf8_lossy(&symbols.stdout);
        assert!(symbols.contains("os.darwin.exit"), "{symbols}");
        assert!(!symbols.contains("os.arm64."), "{profile}: {symbols}");
        assert!(!symbols.contains("os.macho."), "{profile}: {symbols}");
        let status = Command::new(&program).status().unwrap();
        assert_eq!(status.code(), Some(130), "{profile}");
    }
}
