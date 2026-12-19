//! A number is held in the narrowest register its range needs: an unsigned number of 200 or
//! more in eight bits reads as negative if it is ever extended by its sign. Each function runs
//! for every input, as an array index, a loop's bound, and in arithmetic and comparisons with
//! numbers of other widths.
#[path = "support/call_main.rs"]
mod call_main;
#[path = "support/package.rs"]
mod package;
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

/// Records and sums hold each number in its own bits: `make(0)` is -128 and 255, the edges of
/// their ranges in the same eight bits, `step` puts a signed and an unsigned byte in one place,
/// and `read` keeps `Missing` in the one value of a signed byte `Reading`'s numbers never take.
const AGGREGATES: &str = "
#unrestricted
Pair has low in -128 to 127, high in 0 to 255

#unrestricted
Framed has pair Pair, offset in -1000 to 1000

#unrestricted
Fall has depth in -128 to 127

#unrestricted
Rise has height in 0 to 255

#unrestricted
Step is .Down(Fall) or .Up(Rise)

#unrestricted
Reading is in -100 to 100 or .Missing

make(n in 0 to 9) Pair: Pair(low: n * 28 - 128, high: 255 - n * 28)

swap(pair Pair) Pair: Pair(low: pair.high - 128, high: pair.low + 128)

spread(pair Pair) in -383 to 127: pair.low - pair.high

paired(n in 0 to 9) in 0 to 255: (spread(swap(make(n))) + 383) / 3

frame(n in 0 to 9) Framed: Framed(pair: make(n), offset: n * 200 - 1000)

measure(framed Framed) in -1383 to 1127: framed.pair.low - framed.pair.high + framed.offset

framed(n in 0 to 9) in 0 to 255: (measure(frame(n)) + 1383) / 16

step(n in 0 to 9) Step:
    when n < 5 then Step.Down(Fall(depth: n * 28 - 128)) else Step.Up(Rise(height: 395 - n * 28))

size(step Step) in -128 to 255:
    when step is
        .Down(fall) then fall.depth
        .Up(rise) then rise.height

stepped(n in 0 to 9) in 0 to 255: (size(step(n)) + 128) / 2

read(n in 0 to 9) Reading: when n = 0 then .Missing else n * 25 - 125

value(reading Reading) in -100 to 101:
    when reading is
        k in -100 to 100 then k
        .Missing then 101

held(n in 0 to 9) in 0 to 255: value(read(n)) + 100
";

#[test]
fn a_record_or_sum_is_passed_with_each_number_in_its_own_bits() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("aggregates.gin");
    std::fs::write(&path, AGGREGATES).unwrap();
    let text = emit(&path);
    let module = module_in(&text);
    for expected in [
        "@make(%arg0: i8 {llvm.zeroext}) -> (i8 {llvm.signext}, i8 {llvm.zeroext})",
        "@swap(%arg0_0: i8 {llvm.signext}, %arg0_1: i8 {llvm.zeroext}) -> (i8 {llvm.signext}, i8 {llvm.zeroext})",
        "@spread(%arg0_0: i8 {llvm.signext}, %arg0_1: i8 {llvm.zeroext}) -> (i16 {llvm.signext})",
        ": (i8, i8) -> (i8, i8)",
        "@frame(%arg0: i8 {llvm.zeroext}) -> (i8 {llvm.signext}, i8 {llvm.zeroext}, i16 {llvm.signext})",
        ": (i8, i8, i16) -> i16",
        // The tag needs one byte; the payload is a signed byte for one member, unsigned for the
        // other.
        "@step(%arg0: i8 {llvm.zeroext}) -> (i8 {llvm.zeroext}, i8 {llvm.signext})",
        "@size(%arg0_0: i8 {llvm.zeroext}, %arg0_1: i8 {llvm.signext}) -> (i16 {llvm.signext})",
        "@read(%arg0: i8 {llvm.zeroext}) -> (i8 {llvm.signext})",
        "arith.constant 101 : i8",
    ] {
        assert!(module.contains(expected), "{expected}\n{module}");
    }
    let paired = &module[module.find("@paired(").unwrap()..module.find("@frame(").unwrap()];
    assert!(!paired.contains("i64"), "{paired}");
    let size = &module[module.find("@size(").unwrap()..module.find("@stepped(").unwrap()];
    assert!(size.contains("arith.extsi %arg0_1 : i8 to i16"), "{size}");
    assert!(size.contains("arith.extui %arg0_1 : i8 to i16"), "{size}");
    run_every_input(module, &[], "paired", |n| (510 - 56 * n) / 3);
    run_every_input(module, &[], "framed", |n| 16 * n);
    run_every_input(module, &[], "stepped", |n| {
        if n < 5 { 14 * n } else { (523 - 28 * n) / 2 }
    });
    run_every_input(
        module,
        &[],
        "held",
        |n| if n == 0 { 201 } else { 25 * n - 25 },
    );
}

/// A record and a niche-carrying sum passed into another module and back keep their numbers:
/// both modules give them the same registers, extended alike.
#[test]
fn a_record_or_sum_passed_into_another_module_is_held_as_the_callee_holds_it() {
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
        "#unrestricted\n\
         Pair has low in -128 to 127, high in 0 to 255\n\
         \n\
         #unrestricted\n\
         Reading is in -100 to 100 or .Missing\n\
         \n\
         swap(pair Pair) Pair:\n\
         \x20   i in 0 to 10: 0\n\
         \x20   while i < 3 do\n\
         \x20       i :: i + 1\n\
         \x20   when i = 3 then Pair(low: pair.high - 128, high: pair.low + 128) else pair\n\
         \n\
         flip(reading Reading) Reading:\n\
         \x20   i in 0 to 10: 0\n\
         \x20   while i < 3 do\n\
         \x20       i :: i + 1\n\
         \x20   when i < 3 then return reading\n\
         \x20   when reading is\n\
         \x20       k in -100 to 100 then 0 - k\n\
         \x20       .Missing then .Missing\n",
    )
    .unwrap();
    std::fs::write(
        root.join("main.gin"),
        "app.util use Pair, Reading, swap, flip\n\
         \n\
         paired(n in 0 to 9) in 0 to 255:\n\
         \x20   pair := swap(Pair(low: n * 28 - 128, high: 255 - n * 28))\n\
         \x20   (pair.low - pair.high + 383) / 3\n\
         \n\
         read(n in 0 to 9) Reading: when n = 0 then .Missing else n * 25 - 125\n\
         \n\
         held(n in 0 to 9) in 0 to 255:\n\
         \x20   when flip(read(n)) is\n\
         \x20       k in -100 to 100 then k + 100\n\
         \x20       .Missing then 201\n",
    )
    .unwrap();
    let text = emit(root);
    let util = &text[text.find("// gin module: app.util").unwrap()..];
    let util = module_in(&util[..util.find("// gin module: app\n").unwrap()]);
    let app = module_in(&text[text.find("// gin module: app\n").unwrap()..]);
    for (declared, defined) in [
        (
            "@\"app.util.swap\"(i8 {llvm.signext}, i8 {llvm.zeroext}) -> (i8 {llvm.signext}, i8 {llvm.zeroext})",
            "@\"app.util.swap\"(%arg0_0: i8 {llvm.signext}, %arg0_1: i8 {llvm.zeroext}) -> (i8 {llvm.signext}, i8 {llvm.zeroext})",
        ),
        (
            "@\"app.util.flip\"(i8 {llvm.signext}) -> (i8 {llvm.signext})",
            "@\"app.util.flip\"(%arg0: i8 {llvm.signext}) -> (i8 {llvm.signext})",
        ),
    ] {
        assert!(
            app.contains(&format!("func.func private {declared}")),
            "{declared}\n{app}"
        );
        assert!(util.contains(defined), "{defined}\n{util}");
    }
    run_every_input(app, &[util], "\"app.paired\"", |n| (510 - 56 * n) / 3);
    run_every_input(app, &[util], "\"app.held\"", |n| {
        if n == 0 { 201 } else { 225 - 25 * n }
    });
}

/// `source` as the `main.gin` of a package `app` that has `core` and `os`, emitted as MLIR.
fn emit_package(root: &std::path::Path, source: &str) -> String {
    package::link_libraries(root);
    std::fs::write(root.join("mod.flask"), package::manifest("app")).unwrap();
    std::fs::write(root.join("main.gin"), source).unwrap();
    emit(root)
}

/// The `#entry` takes and gives back numbers in their own bits, as any function does.
#[test]
fn the_entry_passes_numbers_in_their_own_bits() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("entry.gin");
    std::fs::write(&path, "#entry\nstart(n in 0 to 9) in 0 to 255: n * 28\n").unwrap();
    let text = emit(&path);
    let module = module_in(&text);
    assert!(
        module.contains("@start(%arg0: i8 {llvm.zeroext}) -> (i8 {llvm.zeroext})"),
        "{module}"
    );
    run_every_input(module, &[], "start", |n| n * 28);
}

/// Machine code takes its parameters as its type says: a byte in eight bits, a `Word` in a whole
/// register because `os.arm64` declares it 64 bits wide.
#[test]
fn code_takes_numbers_in_their_own_bits_and_a_word_whole() {
    let directory = tempfile::tempdir().unwrap();
    let text = emit_package(
        directory.path(),
        "os.arm64 use Word, return_to_caller
os.macho use function

#unchecked
same: function('app.same', [return_to_caller()]) as (n in 0 to 255) in 0 to 255

#unchecked
whole: function('app.whole', [return_to_caller()]) as (n Word) Word

twice(n in 0 to 9) in 0 to 255: same(n * 28)

word(n in 0 to 9) Word: whole(n)
",
    );
    for expected in [
        "func.func private @\"app.same\"(i8 {llvm.zeroext}) -> (i8 {llvm.zeroext})",
        "func.func private @\"app.whole\"(i64) -> i64",
    ] {
        assert!(text.contains(expected), "{expected}\n{text}");
    }
}

/// A record wider than the registers is held in a stack slot with each number in its own bits,
/// one after another: eighteen bytes, a signed byte, then sixteen bits at the next even byte.
#[test]
fn a_record_in_a_stack_slot_holds_each_number_in_its_own_bits() {
    let bytes: Vec<String> = (0..18).map(|k| format!("a{k} in 0 to 255")).collect();
    let zeros: Vec<String> = (1..17).map(|k| format!("a{k}: 0")).collect();
    let source = format!(
        "#unrestricted
Wide has {}, low in -128 to 127, high in 0 to 1000

make(n in 0 to 9) Wide:
    Wide(a0: n, {}, a17: 255 - n, low: n * 28 - 128, high: n * 100)

measure(wide Wide) in -255 to 328: wide.a0 + wide.a17 - 255 + (wide.low + 128) / 4 + wide.high / 100

slotted(n in 0 to 9) in 0 to 255: (measure(make(n)) + 255) / 3
",
        bytes.join(", "),
        zeros.join(", ")
    );
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("slot.gin");
    std::fs::write(&path, source).unwrap();
    let text = emit(&path);
    let module = module_in(&text);
    let make = &module[module.find("@make(").unwrap()..module.find("@measure(").unwrap()];
    assert!(make.contains("llvm.mlir.constant(22 : i64)"), "{make}");
    assert!(
        make.contains("[20] : (!llvm.ptr) -> !llvm.ptr, i8"),
        "{make}"
    );
    assert!(make.contains(": i16, !llvm.ptr"), "{make}");
    let measure = &module[module.find("@measure(").unwrap()..module.find("@slotted(").unwrap()];
    assert!(measure.contains("!llvm.ptr -> i8"), "{measure}");
    assert!(!measure.contains("!llvm.ptr -> i64"), "{measure}");
    run_every_input(module, &[], "slotted", |n| (8 * n + 255) / 3);
}
