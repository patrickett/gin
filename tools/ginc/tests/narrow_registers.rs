//! A number is held in the narrowest register its range needs: an unsigned number of 200 or
//! more in eight bits reads as negative if it is ever extended by its sign. Each function runs
//! for every input, as an array index, a loop's bound, and in arithmetic and comparisons with
//! numbers of other widths.
#[path = "support/call_main.rs"]
mod call_main;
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

/// LLVM IR for MLIR `module`.
fn llvm(module: &str) -> String {
    let lowered = pipe(
        "mlir-opt",
        &[
            "--convert-scf-to-cf",
            "--convert-arith-to-llvm",
            "--convert-cf-to-llvm",
            "--convert-func-to-llvm",
            "--reconcile-unrealized-casts",
        ],
        module,
    );
    pipe("mlir-translate", &["--mlir-to-llvmir"], &lowered)
}

/// Run `function` of `module` for each `n` in `0..=9`, passed as the number of arguments to
/// `lli` so that nothing is known at compile time. Each of `others` is a module of its own,
/// compiled apart, so a call into one is a call by the platform's convention.
fn run_every_input(module: &str, others: &[&str], function: &str, expected: impl Fn(i32) -> i32) {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("lowered.ll");
    std::fs::write(&file, llvm(&call_main::with_main(module, function))).unwrap();
    let mut extra = Vec::new();
    for (k, other) in others.iter().enumerate() {
        let path = directory.path().join(format!("other{k}.ll"));
        std::fs::write(&path, llvm(other)).unwrap();
        extra.push(format!("--extra-module={}", path.display()));
    }
    for n in 0..=9i32 {
        let status = Command::new("lli")
            .args(&extra)
            .arg(&file)
            .args(vec!["x"; n as usize])
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(expected(n)), "{function}({n})");
    }
}

fn emit(path: &std::path::Path) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .arg("--emit")
        .arg("mlir")
        .arg(path)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

/// The MLIR module in `text`, from its `module {` line on.
fn module_in(text: &str) -> &str {
    &text[text.find("module {").unwrap()..text.rfind("\n}").unwrap() + 2]
}

#[test]
fn an_unsigned_byte_past_127_indexes_bounds_and_computes_as_its_value() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("input.gin");
    std::fs::write(&path, format!("{}{SOURCE}", table())).unwrap();
    let text = emit(&path);
    let module = module_in(&text);
    assert!(module.contains("arith.constant 5 : i8"), "{module}");
    run_every_input(module, &[], "index", |n| 200 + n * 5);
    run_every_input(module, &[], "bound", |n| 200 + n * 5);
    run_every_input(module, &[], "mixed", |n| {
        let (x, a) = (200 + n * 5, n * 100 - 600);
        if x > a { x / (n + 1) + x % (n + 2) } else { 0 }
    });
    run_every_input(module, &[], "spread", |n| 55 + n * 4);
}

/// `signed(0)` and `unsigned(0)` are the edges of their ranges, -128 and 255, which are the
/// same eight bits: each must be extended to a register by its own sign.
const CALLS: &str = "
signed(n in 0 to 9) in -128 to 127: n * 28 - 128

unsigned(n in 0 to 9) in 0 to 255: 255 - n * 28

difference(a in -128 to 127, b in 0 to 255) in -383 to 255: a - b

widen(x in -1000 to 1000) in -1000 to 1000: x

differ(n in 0 to 9) in 0 to 255:
    d := difference(signed(n), unsigned(n))
    (d + 383) / 3

widened(n in 0 to 9) in 0 to 255:
    (widen(signed(n)) * 2 - widen(unsigned(n)) + 700) / 6
";

#[test]
fn a_number_is_passed_and_given_back_in_its_own_bits_extended_by_its_sign() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("calls.gin");
    std::fs::write(&path, CALLS).unwrap();
    let text = emit(&path);
    let module = module_in(&text);
    for expected in [
        "@signed(%arg0: i8 {llvm.zeroext}) -> (i8 {llvm.signext})",
        "@unsigned(%arg0: i8 {llvm.zeroext}) -> (i8 {llvm.zeroext})",
        "@difference(%arg0: i8 {llvm.signext}, %arg1: i8 {llvm.zeroext}) -> (i16 {llvm.signext})",
        "@widen(%arg0: i16 {llvm.signext}) -> (i16 {llvm.signext})",
        ": (i8, i8) -> i16",
        ": (i16) -> i16",
    ] {
        assert!(module.contains(expected), "{expected}\n{module}");
    }
    let differ = &module[module.find("@differ(").unwrap()..module.find("@widened(").unwrap()];
    assert!(!differ.contains(" to i64"), "{differ}");
    let widened = &module[module.find("@widened(").unwrap()..];
    assert!(widened.contains("arith.extsi"), "{widened}");
    assert!(widened.contains("arith.extui"), "{widened}");
    run_every_input(module, &[], "differ", |n| n * 56 / 3);
    run_every_input(module, &[], "widened", |n| 14 * n + 31);
}

/// A module that calls into another declares the callee as that module defines it, so both
/// sides of a call extend its numbers alike.
#[test]
fn a_call_into_another_module_passes_numbers_as_the_callee_takes_them() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    std::fs::write(
        root.join("mod.flask"),
        "#settings\nmodule: \"app\"\nversion: 0.1.0\n",
    )
    .unwrap();
    std::fs::create_dir_all(root.join("util")).unwrap();
    std::fs::write(
        root.join("util/util.gin"),
        "difference(a in -128 to 127, b in 0 to 255) in -383 to 255:\n\
         \x20   i in 0 to 10: 0\n\
         \x20   while i < 3 do\n\
         \x20       i :: i + 1\n\
         \x20   a - b + i - 3\n",
    )
    .unwrap();
    std::fs::write(
        root.join("main.gin"),
        "app.util use difference\n\
         differ(n in 0 to 9) in 0 to 255:\n\
         \x20   d := difference(n * 28 - 128, 255 - n * 28)\n\
         \x20   (d + 383) / 3\n",
    )
    .unwrap();
    let text = emit(root);
    let util = &text[text.find("// gin module: app.util").unwrap()..];
    let util = module_in(&util[..util.find("// gin module: app\n").unwrap()]);
    let app = module_in(&text[text.find("// gin module: app\n").unwrap()..]);
    let signature = "(i8 {llvm.signext}, i8 {llvm.zeroext}) -> (i16 {llvm.signext})";
    assert!(
        util.contains(
            "@\"app.util.difference\"(%arg0: i8 {llvm.signext}, %arg1: i8 {llvm.zeroext}) -> (i16 {llvm.signext})"
        ),
        "{util}"
    );
    assert!(
        app.contains(&format!(
            "func.func private @\"app.util.difference\"{signature}"
        )),
        "{app}"
    );
    run_every_input(app, &[util], "\"app.differ\"", |n| n * 56 / 3);
}
