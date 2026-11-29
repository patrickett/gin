//! What the checker knows of a function becomes LLVM attributes, so LLVM may merge, drop or move
//! its calls: no Gin function unwinds; one that touches no memory is `memory(none)`; one that
//! also cannot loop forever is `willreturn`. A function of another module is declared with the
//! attributes it is defined with, so a call across modules is as well known as a local one.
use std::path::Path;
use std::process::Command;

#[cfg(target_arch = "aarch64")]
const TRAP: &str = "brk #0";
#[cfg(not(target_arch = "aarch64"))]
const TRAP: &str = "ud2";

const ALL: &str = "[\"nounwind\", [\"memory\", \"0\"], \"willreturn\"]";
const NO_RETURN_PROMISE: &str = "[\"nounwind\", [\"memory\", \"0\"]]";
const UNWINDS_NOT: &str = "[\"nounwind\"]";

fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn mlir(package: &Path) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "mlir"])
        .arg(package)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

/// The `llvm.passthrough` list on the line that defines or declares `symbol`.
fn attributes<'a>(text: &'a str, symbol: &str, declared: bool) -> &'a str {
    let line = text
        .lines()
        .find(|line| {
            line.contains(&format!("{symbol}("))
                && line.contains("func.func")
                && line.contains("private") == declared
        })
        .unwrap_or_else(|| panic!("no {symbol} in\n{text}"));
    let start = line.find("llvm.passthrough = ").expect("attributes") + 19;
    let rest = &line[start..];
    let end = rest.rfind(']').unwrap() + 1;
    &rest[..end]
}

#[test]
fn each_function_is_marked_with_what_it_is_known_to_do() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    write(
        root,
        "mod.flask",
        "#settings\nmodule: \"app\"\nversion: 0.1.0\n",
    );
    write(
        root,
        "main.gin",
        &format!(
            "\
#unrestricted
Nothing has

#instruction('{TRAP}')
trap(input Type, output Type, inputs input) output

double(n in 0 to 9) in 0 to 19: n * 2 + 1

divide(n in 1 to 9) in 0 to 9: 9 / n

count(n in 0 to 9) in 0 to 10:
    i in 0 to 10: 0
    while i < n do
        i :: i + 1
    return i

counted(n in 0 to 9) in 0 to 10: count(n)

risky() in 0 to 9:
    trap(Nothing, Nothing, Nothing())
    return 2
"
        ),
    );
    let text = mlir(root);
    // Arithmetic, and a division the checker proved safe, touch no memory and always return.
    assert_eq!(attributes(&text, "@\"app.double\"", false), ALL);
    assert_eq!(attributes(&text, "@\"app.divide\"", false), ALL);
    // A loop is not known to end, nor is a call to one.
    assert_eq!(
        attributes(&text, "@\"app.count\"", false),
        NO_RETURN_PROMISE
    );
    assert_eq!(
        attributes(&text, "@\"app.counted\"", false),
        NO_RETURN_PROMISE
    );
    // An instruction may do anything but unwind.
    assert_eq!(attributes(&text, "@\"app.risky\"", false), UNWINDS_NOT);
}

#[test]
fn a_function_of_another_module_is_declared_as_it_is_defined() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    write(
        root,
        "lib/mod.flask",
        "#settings\nmodule: \"lib\"\nversion: 0.1.0\n",
    );
    write(
        root,
        "lib/util/util.gin",
        "#unrestricted\nSmall is in 0 to 9\n\nseven(n Small) in 0 to 63: n * 7\n\ncheap(n Small) in 0 to 99: seven(n) + 3\n\ncount(n Small) in 0 to 10:\n    i in 0 to 10: 0\n    while i < n do\n        i :: i + 1\n    i\n\ncounted(n Small) in 0 to 10: count(n)\n",
    );
    write(
        root,
        "app/mod.flask",
        "#settings\nmodule: \"app\"\nversion: 0.1.0\n\n#dependencies\nlib: \"../lib\"\n",
    );
    write(
        root,
        "app/main.gin",
        "use lib.util Small, cheap, counted\n\ntwice(n Small) in 0 to 198: cheap(n) + cheap(n)\n\nlooped(n Small) in 0 to 10: counted(n)\n",
    );
    let text = mlir(&root.join("app"));
    // The app holds a copy of `cheap`, and declares `counted`, which may call a loop forever.
    assert_eq!(attributes(&text, "@\"lib.util.cheap\"", false), ALL);
    assert_eq!(
        attributes(&text, "@\"lib.util.counted\"", true),
        NO_RETURN_PROMISE
    );
}
