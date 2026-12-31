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
/// for each architecture, whatever version the triple names, and none for another.
#[test]
fn core_reads_the_target_ginc_compiles_for() {
    assert!(core_for(&[]).status.success());
    for triple in [
        "aarch64-apple-darwin",
        "x86_64-apple-darwin",
        "aarch64-unknown-linux-gnu",
        "x86_64-unknown-linux-gnu",
        "aarch64-apple-macosx14.0.0",
        "x86_64-apple-darwin23.1.0",
    ] {
        let output = core_for(&["--target", triple]);
        assert!(output.status.success(), "{triple}: {output:?}");
    }
    let unknown = core_for(&["--target", "riscv64-unknown-none"]);
    assert!(!unknown.status.success());
    let messages = messages(&unknown);
    assert!(
        messages.contains("`register_bits` is `UnknownTarget`, not a number"),
        "{messages}"
    );
}

/// `main` as a program with a module that gives a width for the text `wide` alone.
fn program(main: &str) -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    std::fs::create_dir(root.join("size")).unwrap();
    std::fs::write(
        root.join("size/size.gin"),
        "#unrestricted\nByte is in 0 to 255\n#unrestricted\nWidth is in 0 to 64\n#unrestricted\nUnknown has\n    tried in 0 to 9\nwidth(n in 0 to 255, name ref [Byte; n]) Width or Unknown:\n    when name is\n        'wide' then 64\n        else Unknown(tried: 3)\n",
    )
    .unwrap();
    std::fs::write(root.join("main.gin"), main).unwrap();
    std::fs::write(
        root.join("mod.flask"),
        "#settings\nmodule: \"app\"\nversion: 0.1.0\n\n#dependencies\n",
    )
    .unwrap();
    directory
}

/// A constant is the case its value is, so one that is a number is used as one.
#[test]
fn a_constant_is_the_case_its_value_is() {
    let entry = "#entry\nstart() in 0 to 255: top\n";
    let wide = program(&format!(
        "app.size use width\n\ntop := width('wide')\n\n{entry}"
    ));
    let built = ginc(wide.path(), &["--emit", "mlir"]);
    assert!(built.status.success(), "{built:?}");
    let other = program(&format!(
        "app.size use width\n\ntop := width('x')\n\n{entry}"
    ));
    let refused = ginc(other.path(), &["--emit", "check"]);
    assert!(!refused.status.success());
    let messages = messages(&refused);
    assert!(
        messages.contains("is expected here, but this is `Unknown(tried: 3)`"),
        "{messages}"
    );
}

/// Which case a call gives is not settled by its arguments being known: only a constant is.
#[test]
fn a_call_is_every_case_it_may_be() {
    let directory = program("app.size use width\n\nf(n in 0 to 9) in 0 to 99: n + width('wide')\n");
    let refused = ginc(directory.path(), &["--emit", "check"]);
    assert!(!refused.status.success(), "{refused:?}");
}
