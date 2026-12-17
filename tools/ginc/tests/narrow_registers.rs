//! A number is held in the narrowest register its range needs: an unsigned number of 200 or
//! more in eight bits reads as negative if it is ever extended by its sign. Each function runs
//! for every input, as an array index, a loop's bound, and in arithmetic and comparisons with
//! numbers of other widths.
use std::io::Write;
use std::process::{Command, Stdio};

fn table() -> String {
    let elements: Vec<String> = (1..250).map(|k| k.to_string()).collect();
    format!(
        "#unrestricted\nByte is in 0 to 255\n\ntable(n in 0 to 9) [Byte; 250]: [n, {}]\n",
        elements.join(", ")
    )
}

const SOURCE: &str = "
index(n in 0 to 9) Byte:
    cells := table(n)
    cells.[200 + n * 5]

bound(n in 0 to 9) in 0 to 255:
    c in 0 to 255: 0
    for i in 0 to 200 + n * 5 do
        when c < i then
            c :: i
    c

mixed(n in 0 to 9) in 0 to 255:
    x: 200 + n * 5
    a: n * 100 - 600
    when x > a then x / (n + 1) + x % (n + 2) else 0

spread(n in 0 to 9) in 0 to 255:
    x: 200 + n * 5
    a: n - 5
    x - a - 150
";

fn pipe(program: &str, arguments: &[&str], input: &str) -> String {
    let mut child = Command::new(program)
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{program}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// Run `function` of `module` for each `n` in `0..=9`, passed as the number of arguments to
/// `lli` so that nothing is known at compile time.
fn run_every_input(module: &str, function: &str, expected: impl Fn(i32) -> i32) {
    let wrapped = module.replacen(
        "module {",
        &format!("module {{\n  func.func @main(%argc: i32) -> i32 {{\n    %one = arith.constant 1 : i32\n    %count = arith.subi %argc, %one : i32\n    %n = arith.extsi %count : i32 to i64\n    %r = func.call @{function}(%n) : (i64) -> i64\n    %out = arith.trunci %r : i64 to i32\n    return %out : i32\n  }}"),
        1,
    );
    let lowered = pipe(
        "mlir-opt",
        &[
            "--convert-scf-to-cf",
            "--convert-arith-to-llvm",
            "--convert-cf-to-llvm",
            "--convert-func-to-llvm",
            "--reconcile-unrealized-casts",
        ],
        &wrapped,
    );
    let llvm = pipe("mlir-translate", &["--mlir-to-llvmir"], &lowered);
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("lowered.ll");
    std::fs::write(&file, llvm).unwrap();
    for n in 0..=9i32 {
        let status = Command::new("lli")
            .arg(&file)
            .args(vec!["x"; n as usize])
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(expected(n)), "{function}({n})");
    }
}

#[test]
fn an_unsigned_byte_past_127_indexes_bounds_and_computes_as_its_value() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("input.gin");
    std::fs::write(&path, format!("{}{SOURCE}", table())).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .arg("--emit")
        .arg("mlir")
        .arg(&path)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8(output.stdout).unwrap();
    let module = &text[text.find("module {").unwrap()..text.rfind("\n}").unwrap() + 2];
    assert!(module.contains("arith.constant 5 : i8"), "{module}");
    run_every_input(module, "index", |n| 200 + n * 5);
    run_every_input(module, "bound", |n| 200 + n * 5);
    run_every_input(module, "mixed", |n| {
        let (x, a) = (200 + n * 5, n * 100 - 600);
        if x > a { x / (n + 1) + x % (n + 2) } else { 0 }
    });
    run_every_input(module, "spread", |n| 55 + n * 4);
}
