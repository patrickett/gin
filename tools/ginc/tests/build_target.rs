//! ginc gives the program the target it compiles for as `#target`, and `core.target` reads it.
use std::path::Path;
use std::process::{Command, Output};

fn ginc(root: &Path, options: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(options)
        .arg(root)
        .env_remove("GIN_PROFILE_JSON")
        .env_remove("GINC_TIMINGS")
        .env_remove("GINC_FAST_LLVM")
        .output()
        .unwrap()
}

fn messages(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned() + &String::from_utf8_lossy(&output.stderr)
}

/// `core` checked with `options` to ginc.
fn core_for(options: &[&str]) -> Output {
    let core = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../core");
    ginc(&core, &[&["--emit", "check"], options].concat())
}

/// Which targets Gin builds for is `core.target`'s to say, not ginc's: it has a register width
/// for each of them, and none for another.
#[test]
fn core_reads_the_target_ginc_compiles_for() {
    assert!(core_for(&[]).status.success());
    for triple in [
        "aarch64-apple-darwin",
        "x86_64-apple-darwin",
        "aarch64-unknown-linux-gnu",
        "x86_64-unknown-linux-gnu",
    ] {
        let output = core_for(&["--target", triple]);
        assert!(output.status.success(), "{triple}: {output:?}");
    }
    let unknown = core_for(&["--target", "riscv64-unknown-none"]);
    assert!(!unknown.status.success());
    let messages = messages(&unknown);
    assert!(
        messages.contains(
            "`register_bits` has no number while compiling: \
             `bits_of('riscv64-unknown-none')` reached a `#todo`"
        ),
        "{messages}"
    );
}

/// A program that only reads a constant without a value checks, and the build says why it has
/// none, whichever module the call that stopped is in.
#[test]
fn a_build_says_which_call_left_a_constant_without_a_value() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    std::fs::create_dir(root.join("size")).unwrap();
    std::fs::write(
        root.join("size/size.gin"),
        "width(name Text) in 0 to 64:\n    when name is\n        'wide' then 64\n        else #todo\n",
    )
    .unwrap();
    std::fs::write(
        root.join("main.gin"),
        "use app.size width\n\ntop := width('x')\n\n#entry\nstart() in 0 to 255: top\n",
    )
    .unwrap();
    std::fs::write(
        root.join("mod.flask"),
        "#settings\nmodule: \"app\"\nversion: 0.1.0\n\n#dependencies\n",
    )
    .unwrap();
    let checked = ginc(root, &["--emit", "check"]);
    assert!(checked.status.success(), "{checked:?}");
    let built = ginc(root, &["--emit", "mlir"]);
    assert!(!built.status.success());
    let messages = messages(&built);
    assert!(
        messages.contains("`top` cannot be compiled: `width('x')` reached a `#todo`"),
        "{messages}"
    );
}

/// A function that takes a number and calls `bits_of` with the target says which call stops,
/// when the target has no register width.
#[cfg(unix)]
#[test]
fn a_build_says_which_call_with_known_arguments_stops() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let core = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../core");
    std::os::unix::fs::symlink(core.canonicalize().unwrap(), root.join("core")).unwrap();
    std::fs::create_dir(root.join("app")).unwrap();
    std::fs::write(
        root.join("app/mod.flask"),
        "#settings\nmodule: \"app\"\nversion: 0.1.0\n\n#dependencies\ncore: '../core'\n",
    )
    .unwrap();
    std::fs::write(
        root.join("app/main.gin"),
        "use core.target bits_of, triple\n\nf(n in 0 to 9) in 0 to 99: n + bits_of(triple)\n",
    )
    .unwrap();
    let app = root.join("app");
    let listed = ginc(
        &app,
        &["--emit", "mlir", "--target", "x86_64-unknown-linux-gnu"],
    );
    assert!(listed.status.success(), "{listed:?}");
    let unlisted = ginc(
        &app,
        &["--emit", "mlir", "--target", "riscv64-unknown-none"],
    );
    assert!(!unlisted.status.success());
    let messages = messages(&unlisted);
    assert!(
        messages.contains(
            "`f` cannot be compiled: `bits_of('riscv64-unknown-none')` reached a `#todo`"
        ),
        "{messages}"
    );
}
