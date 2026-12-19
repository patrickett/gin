//! A small function of another module that touches no memory, always returns and calls only
//! such functions of its own module is copied into a module that calls it, with the functions it
//! calls, with `available_externally` linkage: LLVM may inline the copies, never emits them, and
//! a call it keeps goes to the module that defines it.
use std::path::Path;
use std::process::Command;

fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

const LIBRARY: &str = "\
#unrestricted
Small is in 0 to 9

cheap(n Small) in 0 to 99: n * 7 + 3

seven(n Small) in 0 to 63: n * 7

calls(n Small) in 0 to 66: seven(n) + 3

count(n Small) in 0 to 10:
    i in 0 to 10: 0
    while i < n do
        i :: i + 1
    i

counted(n Small) in 0 to 10: count(n)
";

const APP: &str = "\
lib.util use Small, cheap, calls, counted

twice(n Small) in 0 to 198: cheap(n) + cheap(n)

called(n Small) in 0 to 66: calls(n)

looped(n Small) in 0 to 10: counted(n)
";

fn packages() -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    write(
        root,
        "lib/mod.flask",
        "#settings\nmodule: \"lib\"\nversion: 0.1.0\n",
    );
    write(root, "lib/util/util.gin", LIBRARY);
    write(
        root,
        "app/mod.flask",
        "#settings\nmodule: \"app\"\nversion: 0.1.0\n\n#dependencies\nlib: \"../lib\"\n",
    );
    write(root, "app/main.gin", APP);
    directory
}

fn ginc(arguments: &[&str], package: &Path) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(arguments)
        .arg(package)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn copied(app: &str, symbol: &str) -> bool {
    app.contains(&format!("func.func @\"{symbol}\"(%arg0: i8 {{llvm.zeroext}}) -> (i8 {{llvm.zeroext}}) attributes {{llvm.linkage = #llvm.linkage<available_externally>"))
}

fn declared(app: &str, symbol: &str) -> bool {
    app.contains(&format!(
        "func.func private @\"{symbol}\"(i8 {{llvm.zeroext}}) -> (i8 {{llvm.zeroext}})"
    ))
}

#[test]
fn a_small_function_of_another_module_is_copied_with_what_it_calls() {
    let directory = packages();
    let text = ginc(&["--emit", "mlir"], &directory.path().join("app"));
    let app = &text[text.find("// gin module: app\n").unwrap()..];
    assert!(copied(app, "lib.util.cheap"), "{app}");
    assert!(copied(app, "lib.util.calls"), "{app}");
    assert!(copied(app, "lib.util.seven"), "{app}");
}

/// A function that calls one which may loop forever is not known to return: it is declared.
#[test]
fn a_function_calling_one_that_may_not_return_is_declared() {
    let directory = packages();
    let text = ginc(&["--emit", "mlir"], &directory.path().join("app"));
    let app = &text[text.find("// gin module: app\n").unwrap()..];
    assert!(declared(app, "lib.util.counted"), "{app}");
    assert!(!copied(app, "lib.util.count"), "{app}");
}

/// In a release build the copies are inlined: the app's object refers to neither `cheap` nor
/// `calls`, and still refers to `counted`, which it could not copy.
#[test]
fn a_release_build_inlines_the_copy_and_does_not_emit_it() {
    let directory = packages();
    let objects = directory.path().join("objects");
    ginc(
        &[
            "--emit",
            "obj",
            "--profile",
            "release",
            "--output",
            objects.to_str().unwrap(),
        ],
        &directory.path().join("app"),
    );
    let symbols = Command::new("nm")
        .arg(objects.join("app.o"))
        .output()
        .unwrap();
    let symbols = String::from_utf8(symbols.stdout).unwrap();
    assert!(!symbols.contains("lib.util.cheap"), "{symbols}");
    assert!(!symbols.contains("lib.util.calls"), "{symbols}");
    assert!(symbols.contains("lib.util.counted"), "{symbols}");
}
