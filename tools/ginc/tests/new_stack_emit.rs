//! New-stack emission: parse -> check -> lower -> MLIR text, with no legacy path.
#[path = "support/package.rs"]
mod support;
use std::path::{Path, PathBuf};
use std::process::Command;

use ginc::cli::{Args, Emit};
use ginc::compile::{CompileResult, GinCompiler};
use ginc::reporting::CheckOptions;

const VALID: &str = include_str!("../../../crates/typecheck/examples/source-echo.gin");

fn fixture(text: &str) -> (tempfile::TempDir, PathBuf) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("input.gin");
    std::fs::write(&path, text).unwrap();
    (directory, path)
}

fn command(path: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ginc"));
    command
        .arg("--emit")
        .arg("mlir")
        .arg(path)
        .env_remove("GIN_PROFILE_JSON")
        .env_remove("GINC_TIMINGS")
        .env_remove("GINC_FAST_LLVM");
    command
}

fn files(directory: &Path) -> Vec<String> {
    let mut names: Vec<_> = std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn emits_verified_mlir_for_a_real_new_source_fixture() {
    let (directory, path) = fixture(VALID);
    let before = files(directory.path());
    let output = command(&path)
        .current_dir(directory.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("func.func @echo"), "{stdout}");
    assert!(
        stdout.contains("@echo(%arg0: i8 {llvm.zeroext}) -> (i8 {llvm.zeroext})"),
        "{stdout}"
    );
    assert!(stdout.contains("return %arg0 : i8"), "{stdout}");
    assert!(
        stdout.trim_start().starts_with("```mlir\nmodule {"),
        "{stdout}"
    );
    assert_eq!(files(directory.path()), before);
}

#[test]
fn emits_an_integer_constant_body() {
    let (_directory, path) = fixture("answer() in 0 to 5: return 3\n");
    let output = command(&path).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("func.func @answer"), "{stdout}");
    assert!(stdout.contains("arith.constant 3 : i8"), "{stdout}");
}

#[test]
fn emits_a_function_that_reassigns_and_loops() {
    // Mutation and unrolled loops are recorded as plain dataflow, so they lower with no
    // new operations: the function is arithmetic on its argument.
    let source = "total(a in 0 to 9) in 0 to 99:\n  s in 0 to 99: a\n  for i in 1 to 3 do\n    s +: i\n  s *: 2\n  return s\n";
    let (_directory, path) = fixture(source);
    let output = command(&path).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("func.func @total"), "{stdout}");
    assert!(stdout.contains("arith.addi"), "{stdout}");
    assert!(stdout.contains("arith.muli"), "{stdout}");
}

#[test]
fn a_loop_of_unknown_count_lowers_to_an_scf_for_carrying_its_locals() {
    let source = "total(n in 0 to 9) in 0 to 99:\n  s in 0 to 99: 0\n  for i in 1 to n do\n    s +: i\n  return s\n";
    let (_directory, path) = fixture(source);
    let output = command(&path).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("scf.for"), "{stdout}");
    assert!(stdout.contains("iter_args"), "{stdout}");
    assert!(stdout.contains("scf.yield"), "{stdout}");
    assert!(stdout.contains("arith.addi"), "{stdout}");
}

#[test]
fn nested_loops_with_several_carried_values_lower_to_nested_regions() {
    let source = "f(n in 0 to 4) in 0 to 999:\n  a in 0 to 400: 0\n  b in 0 to 400: 0\n  for i in 1 to n do\n    for j in 1 to i do\n      a +: 1\n    b +: i\n  return a + b\n";
    let (_directory, path) = fixture(source);
    let output = command(&path).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert_eq!(stdout.matches("scf.for").count(), 2, "{stdout}");
    assert!(stdout.contains("-> (i16, i16)"), "{stdout}");
}

#[test]
fn a_mut_number_is_handed_back_as_an_extra_result() {
    let source = "bump(x mut in 0 to 9, by in 0 to 3) in 0 to 9:\n  x :: when x < 6 then x + by else x\n  return by\nf(a in 0 to 6) in 0 to 18:\n  n in 0 to 9: a\n  r: bump(n, 2)\n  return n + r\n";
    let (_directory, path) = fixture(source);
    let output = command(&path).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    // The callee returns its result and then the new value of `x`; the caller reads both.
    assert!(
        stdout.contains("-> (i8 {llvm.zeroext}, i8 {llvm.zeroext})"),
        "{stdout}"
    );
    assert!(stdout.contains("%call"), "{stdout}");
    assert!(stdout.contains("#0") && stdout.contains("#1"), "{stdout}");
}

#[test]
fn a_function_that_only_changes_a_number_returns_just_that_number() {
    let source = "reset(x mut in 0 to 9):\n  x :: 0\n  return\nf(a in 0 to 9) in 0 to 9:\n  n in 0 to 9: a\n  reset(n)\n  return n\n";
    let (_directory, path) = fixture(source);
    let output = command(&path).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        stdout.contains("func.func @reset(%arg0: i8 {llvm.zeroext}) -> (i8 {llvm.zeroext})"),
        "{stdout}"
    );
}

#[test]
fn emits_a_call_to_an_associated_function_of_a_type() {
    let source = concat!(
        "Point has\n",
        "  x in 0 to 9\n",
        "  add(a in 0 to 5, b in 0 to 5) in 0 to 10: return a + b\n",
        "go(a in 0 to 5) in 0 to 10: return Point.add(a, 2)\n",
    );
    let (_directory, path) = fixture(source);
    let output = command(&path).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("func.func @Point.add"), "{stdout}");
    assert!(stdout.contains("func.call @Point.add"), "{stdout}");
}

#[test]
fn record_receivers_fail_closed_until_records_lower() {
    let source = concat!(
        "#unrestricted\n",
        "Point has\n",
        "  x in 0 to 9\n",
        "  keep(self): return\n",
        "go(p Point): p.keep\n",
        "  return\n",
    );
    let (_directory, path) = fixture(source);
    let output = command(&path).output().unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(!String::from_utf8_lossy(&output.stdout).contains("func.func"));
}

#[test]
fn unrecorded_bodies_fail_closed_without_a_legacy_fallback() {
    let (_directory, path) = fixture(
        "answer(n in 0 to 9) in 0 to 100000000000000000000000000000000000000000: n << 130\n",
    );
    let output = command(&path).output().unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stdout.contains("no executable body was recorded") || stderr.contains("lowering failed"),
        "{output:?}"
    );
    assert!(!stdout.contains("func.func"), "{stdout}");
}

#[test]
fn build_options_are_rejected_when_emitting_mlir() {
    let (directory, path) = fixture(VALID);
    let options: &[&[&str]] = &[
        &["--emit", "exe"],
        &["--profile", "release"],
        &["--target", "invalid-target"],
        &["--no-cache"],
        &["--fast-llvm"],
    ];
    for options in options {
        let output = command(&path)
            .current_dir(directory.path())
            .args(*options)
            .output()
            .unwrap();
        // MLIR text has no profile, cache or linker; `--output` and `--timings` are accepted.
        let code = output.status.code();
        assert!(matches!(code, Some(1 | 2)), "{options:?}: {output:?}");
        assert_eq!(files(directory.path()), ["input.gin"]);
    }
}

#[test]
fn programmatic_entry_points_emit_without_writing_artifacts() {
    let (directory, path) = fixture(VALID);
    for entry in 0..3 {
        let mut args = Args {
            input: path.clone(),
            emit: Emit::Mlir,
            ..Default::default()
        };
        let result = match entry {
            0 => GinCompiler::compile(&mut args),
            1 => GinCompiler::compile_cli(&mut args),
            2 => GinCompiler::check(&mut args, CheckOptions::default()),
            _ => unreachable!(),
        };
        assert!(matches!(result, CompileResult::Success { output: None }));
        assert_eq!(files(directory.path()), ["input.gin"]);
    }
}

const MANIFEST: &str = "#settings\nmodule: \"app\"\nversion: 0.1.0\ntarget: \"library\"\n";

fn package(files: &[(&str, &str)]) -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(
        directory.path().join("mod.flask"),
        format!("{MANIFEST}\n{}", support::DEPENDENCIES),
    )
    .unwrap();
    support::link_libraries(directory.path());
    for (path, text) in files {
        let path = directory.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    directory
}

#[test]
fn a_two_module_package_emits_one_mlir_module_per_gin_module() {
    let directory = package(&[
        (
            "main.gin",
            "app.util use id\nwrapped(x in 0 to 16) in 0 to 16: return id(x)\n",
        ),
        (
            "util/util.gin",
            "five() in 0 to 16: return 5\nid(x in 0 to 16) in 0 to 16: return x\n",
        ),
    ]);
    let before = files(directory.path());
    let output = command(directory.path()).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    let util = stdout.find("// gin module: app.util").expect("util block");
    let app = stdout.find("// gin module: app\n").expect("app block");
    assert!(util < app, "dependencies are emitted first: {stdout}");
    assert_eq!(stdout.matches("```mlir").count(), 2, "{stdout}");
    assert!(
        stdout.contains("func.func @\"app.util.five\"() -> (i8 {llvm.zeroext}) attributes"),
        "{stdout}"
    );
    // `id` is small and pure: the app holds a copy for LLVM to inline, not emitted itself.
    assert!(
        stdout[app..].contains(
            "func.func @\"app.util.id\"(%arg0: i8 {llvm.zeroext}) -> (i8 {llvm.zeroext}) attributes {llvm.linkage = #llvm.linkage<available_externally>"
        ),
        "{stdout}"
    );
    assert!(
        stdout.contains("func.call @\"app.util.id\"(%arg0) : (i8) -> i8"),
        "{stdout}"
    );
    assert!(
        stdout.contains(
            "func.func @\"app.wrapped\"(%arg0: i8 {llvm.zeroext}) -> (i8 {llvm.zeroext}) attributes"
        ),
        "{stdout}"
    );
    assert_eq!(files(directory.path()), before);
}

#[test]
fn a_package_with_an_unlowerable_body_fails_closed() {
    let directory = package(&[(
        "main.gin",
        "bound(n in 0 to 9) in 0 to 100000000000000000000000000000000000000000: n << 130\n",
    )]);
    let output = command(directory.path()).output().unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(!stdout.contains("func.func"), "{stdout}");
}

#[test]
fn package_emission_reports_check_failures_without_emitting() {
    let directory = package(&[("main.gin", "app.util use missing\n")]);
    let output = command(directory.path()).output().unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(!String::from_utf8_lossy(&output.stdout).contains("```mlir"));
}

fn exe_command(directory: &Path, output: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ginc"));
    command
        .args(["--emit", "exe", "--output"])
        .arg(output)
        .arg(directory)
        .env_remove("GIN_PROFILE_JSON")
        .env_remove("GINC_TIMINGS")
        .env_remove("GINC_FAST_LLVM");
    command
}

const UTIL: &str = "five() in 0 to 16: return 5\nid(x in 0 to 16) in 0 to 16: return x\n";

#[test]
fn a_two_module_package_links_into_an_executable_with_the_entry_status() {
    let main = support::exiting(
        "app",
        "app.util use id\napp.util use five\n#entry\nstart() in 0 to 16: return id(five())\n",
    );
    let directory = package(&[("main.gin", &main), ("util/util.gin", UTIL)]);
    let program = directory.path().join("program");
    let output = exe_command(directory.path(), &program).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let status = Command::new(&program).status().unwrap();
    assert_eq!(status.code(), Some(5));
}

#[test]
fn the_system_starts_the_program_with_the_arguments_through_its_entry() {
    let directory = package(&[(
        "main.gin",
        "os.macho use start\nos.process use Process\n\n#entry\n#unchecked\nmain: start('app.enter') as (process Process)\n\nenter(process Process):\n    count: process.count\n    words: process.arguments\n    environment: process.environment\n    status in 0 to 255: when words = 0 or environment = 0 then 255 else count % 256\n    process.exit(status)\n",
    )]);
    let program = directory.path().join("program");
    let output = exe_command(directory.path(), &program).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let status = Command::new(&program).args(["a", "b"]).status().unwrap();
    assert_eq!(status.code(), Some(3));
    let symbols = Command::new("nm").arg(&program).output().unwrap();
    let symbols = String::from_utf8(symbols.stdout).unwrap();
    assert!(symbols.contains(" _app.enter\n"), "{symbols}");
    assert!(symbols.contains(" T _main\n"), "{symbols}");
}

const NUMERIC: &str = "\
Numeric has
    #infix('+')
    add(self, rhs Self):
        a in domain of Self: self
        b in domain of Self: rhs
        return a + b
";

/// A `Byte` domain with `+`, a way to read it back, and the given entry arithmetic.
fn byte_program(markers: &str, entry_body: &str) -> String {
    // Only a wrapping domain can prove `x + 1` stays inside it.
    let inc = if markers.contains("#wrap") {
        "inc(x Byte) Byte: return x + 1\n"
    } else {
        ""
    };
    format!(
        "{NUMERIC}{markers}\nByte is in 0 to 255\nByte has Numeric\n    value(self) in 0 to 255: self\n{inc}unwrap(x Byte) in 0 to 255: return x.value\n#entry\nstart() in 0 to 255: {entry_body}\n"
    )
}

fn exit_code(source: &str) -> Option<i32> {
    let directory = package(&[("main.gin", &support::exiting("app", source))]);
    let program = directory.path().join("program");
    let output = exe_command(directory.path(), &program).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    Command::new(&program).status().unwrap().code()
}

#[test]
fn a_domain_lowers_to_its_integer_and_runs() {
    let source = byte_program("#unrestricted", "return unwrap(42)");
    assert_eq!(exit_code(&source), Some(42));
}

#[test]
fn a_wrapping_domain_reduces_modulo_its_width_at_run_time() {
    let wrapping = |value: u32| {
        byte_program(
            "#unrestricted, #wrap",
            &format!("return unwrap(inc({value}))"),
        )
    };
    assert_eq!(exit_code(&wrapping(254)), Some(255));
    assert_eq!(exit_code(&wrapping(255)), Some(0));
    assert_eq!(exit_code(&wrapping(0)), Some(1));
}

#[test]
fn a_domain_program_emits_modular_arithmetic_only_where_it_wraps() {
    let (_directory, path) = fixture(&byte_program(
        "#unrestricted, #wrap",
        "return unwrap(inc(7))",
    ));
    let output = command(&path).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("arith.remsi"), "{stdout}");
    let (_directory, path) = fixture(&format!(
        "{NUMERIC}#unrestricted\nByte is in 0 to 255\nByte has Numeric\nvalue(x Byte) Byte: return x\n"
    ));
    let output = command(&path).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(!String::from_utf8(output.stdout).unwrap().contains("remsi"));
}

/// `x + 1` of a 64-bit `Word` is computed in 128 bits and wrapped back by keeping its low 64.
#[test]
fn a_sum_past_a_64_bit_domain_wraps_back_into_it() {
    let source = format!(
        "{NUMERIC}#unrestricted, #wrap\nWord is in 0 to 18446744073709551615\nWord has Numeric\ninc(x Word) Word: x + 1\n"
    );
    let (_directory, path) = fixture(&source);
    let output = command(&path).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("arith.trunci"));
}

#[test]
fn a_conditional_lowers_to_a_comparison_and_a_branch() {
    let source = concat!(
        "max(a in 0 to 9, b in 0 to 9) in 0 to 9: return when a < b then b else a\n",
        "chain(a in 0 to 9) in 0 to 2:\n",
        "  return when a < 3 then 0 else when a < 6 then 1 else 2\n",
    );
    let (_directory, path) = fixture(source);
    let output = command(&path).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("arith.cmpi slt"), "{stdout}");
    assert_eq!(stdout.matches("scf.if").count(), 3, "{stdout}");
}

#[test]
fn building_without_an_entry_fails_without_writing_an_executable() {
    let directory = package(&[("main.gin", "start() in 0 to 16: return 1\n")]);
    let program = directory.path().join("program");
    let output = exe_command(directory.path(), &program).output().unwrap();
    assert!(!output.status.success(), "{output:?}");
    assert!(!program.exists());
}

#[test]
fn an_entry_outside_the_root_module_is_rejected() {
    let directory = package(&[
        (
            "main.gin",
            "app.util use five\n#entry\nstart() in 0 to 16: return five()\n",
        ),
        ("util/util.gin", "#entry\nfive() in 0 to 16: return 5\n"),
    ]);
    let program = directory.path().join("program");
    let output = exe_command(directory.path(), &program).output().unwrap();
    assert!(!output.status.success(), "{output:?}");
    assert!(!program.exists());
}

#[test]
fn an_executable_goes_to_the_default_output_and_needs_a_package_directory() {
    let main = support::exiting("app", "#entry\nstart() in 0 to 255: 0\n");
    let directory = package(&[("main.gin", &main)]);
    let without_output = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "exe"])
        .arg(directory.path())
        .output()
        .unwrap();
    assert!(without_output.status.success(), "{without_output:?}");
    assert!(directory.path().join("target/debug/app").is_file());
    let (single, file) = fixture("#entry\nstart() in 0 to 255: 0\n");
    let program = single.path().join("program");
    let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "exe", "--output"])
        .arg(&program)
        .arg(&file)
        .output()
        .unwrap();
    assert!(!output.status.success(), "{output:?}");
    assert!(!program.exists());
}

#[test]
fn an_unknown_directive_is_reported_as_an_unknown_compiler_query() {
    let directory = package(&[("main.gin", "#inline\nstart():\n    return\n")]);
    let program = directory.path().join("program");
    let output = exe_command(directory.path(), &program).output().unwrap();
    assert!(!output.status.success(), "{output:?}");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(text.contains("unknown compiler query"), "{text}");
    assert!(!program.exists());
}

fn emitted(text: &str) -> String {
    let (_directory, path) = fixture(text);
    let output = command(&path).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn arithmetic_on_unknown_values_lowers_to_machine_operations() {
    let mlir = emitted(
        "sum(a in 0 to 100, b in 0 to 100) in 0 to 200: return a + b\n\
         diff(a in 0 to 100, b in 0 to 100) in -100 to 100: return a - b\n\
         scaled(a in 0 to 10) in 0 to 30: return a * 3\n",
    );
    assert!(mlir.contains("arith.addi %arg0, %arg1 : i8"), "{mlir}");
    assert!(mlir.contains("arith.subi %arg0, %arg1 : i8"), "{mlir}");
    assert!(mlir.contains("arith.muli %arg0, %const"), "{mlir}");
}

#[test]
fn operations_on_known_values_never_reach_the_output() {
    let mlir = emitted(
        "five() in 0 to 16: return 5\n\
         again() in 0 to 16: return five() + 1\n\
         constant() in 0 to 16: return 2 + 3 * 4\n",
    );
    // `again` is the constant 6 and `constant` is 14; neither calls nor computes.
    assert!(mlir.contains("arith.constant 6 : i8"), "{mlir}");
    assert!(mlir.contains("arith.constant 14 : i8"), "{mlir}");
    for forbidden in ["func.call", "arith.addi", "arith.muli"] {
        assert!(!mlir.contains(forbidden), "{forbidden} in {mlir}");
    }
}

/// Two numbers below 2^63 sum to a number below 2^64: held in an unsigned register, the machine
/// addition is exact. A sum past 2^128 has no registers to be returned in, so it fails closed.
#[test]
fn arithmetic_is_exact_in_an_unsigned_register_and_fails_closed_past_it() {
    let (_directory, path) =
        fixture("wide(a in 0 to 9223372036854775807) in 0 to 18446744073709551614: return a + a\n");
    let output = command(&path).output().unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("arith.addi"));
    let (_directory, path) = fixture(
        "wide(a in 0 to 340282366920938463463374607431768211455) in 0 to 680564733841876926926749214863536422910: a + a\n",
    );
    let output = command(&path).output().unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(!String::from_utf8_lossy(&output.stdout).contains("func.func"));
}

#[test]
fn a_call_into_another_module_with_known_arguments_leaves_no_call_or_declaration() {
    let directory = package(&[
        (
            "main.gin",
            "app.util use id\napp.util use five\n\
             answer() in 0 to 16: return id(five())\n",
        ),
        ("util/util.gin", UTIL),
    ]);
    let output = command(directory.path()).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    let app = &stdout[stdout.find("// gin module: app\n").expect("app block")..];
    // The importer holds the value 5: no call, and so no private declaration to link.
    assert!(app.contains("arith.constant 5 : i8"), "{app}");
    for forbidden in ["func.call", "func.func private"] {
        assert!(!app.contains(forbidden), "{forbidden} in {app}");
    }
}

const PAIR: &str = "#unrestricted\nPair has\n  x in 0 to 9\n  y in 0 to 9\n";

#[test]
fn a_record_of_numbers_travels_as_registers() {
    let source = format!(
        "{PAIR}swap(p Pair) Pair: return Pair(x: p.y, y: p.x)\nf(a in 0 to 9, b in 0 to 9) in 0 to 9:\n  q: swap(Pair(x: a, y: b))\n  return q.x\n"
    );
    let (_directory, path) = fixture(&source);
    let output = command(&path).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    // One argument becomes two registers, and the result two, each in its own byte.
    assert!(
        stdout.contains(
            "@swap(%arg0_0: i8 {llvm.zeroext}, %arg0_1: i8 {llvm.zeroext}) -> (i8 {llvm.zeroext}, i8 {llvm.zeroext})"
        ),
        "{stdout}"
    );
    assert!(
        stdout.contains("return %arg0_1, %arg0_0 : i8, i8"),
        "{stdout}"
    );
}

/// A record of `count` fields, passed through `id`.
fn wide_record(count: usize) -> String {
    let fields: String = (0..count).map(|n| format!("  f{n} in 0 to 9\n")).collect();
    format!("#unrestricted\nBig has\n{fields}id(x Big) Big: return x\n")
}

#[test]
fn a_record_up_to_sixteen_registers_travels_in_them_and_one_over_goes_by_address() {
    // Sixteen registers stay flattened; wider records travel by stack-slot address.
    let text = emitted(&wide_record(16));
    assert!(text.contains("%arg0_15: i8 {llvm.zeroext})"), "{text}");
    // Seventeen no longer fail: the record is held in a stack slot and passed by its address
    // (option B of Q7, built). The exact values are round-tripped by
    // `a_record_wider_than_the_registers_round_trips_through_a_slot`.
    let text = emitted(&wide_record(17));
    assert!(
        text.contains("%arg0: i64, %sret0: i64")
            && text.contains("scf.for %cpi")
            && !text.contains("%arg0_16"),
        "{text}"
    );
}

#[test]
fn a_mut_record_is_handed_back_as_its_registers() {
    let source = format!(
        "{PAIR}shift(p mut Pair):\n  p.x :: p.y\n  return\nf(a in 0 to 9, b in 0 to 9) in 0 to 9:\n  q: Pair(x: a, y: b)\n  shift(q)\n  return q.x\n"
    );
    let (_directory, path) = fixture(&source);
    let output = command(&path).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        stdout.contains(
            "@shift(%arg0_0: i8 {llvm.zeroext}, %arg0_1: i8 {llvm.zeroext}) -> (i8 {llvm.zeroext}, i8 {llvm.zeroext})"
        ),
        "{stdout}"
    );
}

#[test]
fn a_mut_call_into_another_module_declares_the_extra_result() {
    let directory = package(&[
        (
            "main.gin",
            "app.util use reset\nf(a in 0 to 9) in 0 to 9:\n  n in 0 to 9: a\n  reset(n)\n  return n\n",
        ),
        (
            "util/util.gin",
            "reset(x mut in 0 to 9):\n  x :: 0\n  return\n",
        ),
    ]);
    let output = command(directory.path()).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("func.func private"), "{stdout}");
    assert!(
        stdout.contains("(i8 {llvm.zeroext}) -> (i8 {llvm.zeroext})"),
        "{stdout}"
    );
}

#[test]
fn a_read_and_a_write_through_an_address_lower_to_typed_llvm_memory_operations() {
    let source = "#unrestricted\nByte is in 0 to 255\n\n#unrestricted\nAddress is in 0 to 18446744073709551615\n\n#unchecked\nswap(address Address, from in 0 to 15, into in 0 to 15):\n    region: address as mut [Byte; 16]\n    value: deref region.[from]\n    region.[into] :: value\n    return\n";
    let (_directory, path) = fixture(source);
    let output = command(&path).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    // A byte is eight bits in memory and in its register; an index is widened to the address's.
    for expected in [
        "func.func @swap(%arg0: i64, %arg1: i8 {llvm.zeroext}, %arg2: i8 {llvm.zeroext})",
        "llvm.inttoptr %arg0 : i64 to !llvm.ptr",
        "-> !llvm.ptr, i8",
        "!llvm.ptr -> i8",
        "arith.extui %arg1 : i8 to i64",
        "llvm.store %load3, %addr6 : i8, !llvm.ptr",
    ] {
        assert!(stdout.contains(expected), "{expected}\n{stdout}");
    }
    // A function that touches no memory emits nothing of the kind.
    let (_directory, path) = fixture("answer() in 0 to 5: return 3\n");
    let stdout = String::from_utf8(command(&path).output().unwrap().stdout).unwrap();
    assert!(!stdout.contains("llvm.load") && !stdout.contains("llvm.store"));
}

/// The kernel-call pattern (a domain result chosen by `core.target`'s triple, each arm a call of
/// code), written out so it is a fixture and not the library.
const KERNEL_PATTERN: &str = include_str!("fixtures/kernel_pattern.gin");

/// A package whose program is `main`, with `core` and `os` beside it.
fn package_with_os(main: &str) -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    support::link_libraries(directory.path());
    std::fs::write(
        directory.path().join("mod.flask"),
        format!(
            "#settings\nmodule: 'app'\nversion: 0.1.0\ntarget: 'aarch64-apple-darwin'\n\n{}",
            support::DEPENDENCIES
        ),
    )
    .unwrap();
    std::fs::write(
        directory.path().join("main.gin"),
        support::entered("app", main),
    )
    .unwrap();
    directory
}

#[test]
fn a_target_chosen_domain_result_calls_the_code_of_its_target() {
    let source =
        format!("{KERNEL_PATTERN}\n#entry\nmain() in 0 to 255:\n    got: send(1, 0, 0)\n    0\n");
    let directory = package_with_os(&source);
    let output = command(directory.path()).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    // The target's arm is the body: its code is called, the other targets' is not, and `else 0`
    // (a conversion into the domain on a path that never runs) left no trace.
    assert!(stdout.contains("call @\"app.write_darwin\""), "{stdout}");
    assert!(stdout.contains("call @\"app.read_darwin\""), "{stdout}");
    assert!(!stdout.contains("call @\"app.write_x86\""), "{stdout}");
    assert!(!stdout.contains("call @\"app.read_x86\""), "{stdout}");
    assert!(stdout.contains("func.func @\"app.send\""), "{stdout}");
    assert!(stdout.contains("func.func @\"app.receive\""), "{stdout}");
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn a_built_executable_reads_stdin_and_writes_it_back_through_the_wrappers() {
    // Run: a page is mapped, four bytes are read into it and written back, through a file
    // standing in for a pipe.
    let reserve = "#unchecked\nreserve_darwin: import('app.reserve_darwin', 'mmap', '-lSystem')\n    as (address Address, length Size, protection Size, flags Size, file Size, offset Size) Address\n";
    let source = format!(
        "{KERNEL_PATTERN}\n{reserve}\n#entry\nmain() in 0 to 255:\n    address: reserve_darwin(0, 64, 3, 4098, 18446744073709551615, 0)\n    got: receive(0, address, 16)\n    echoed: send(1, address, 4)\n    0\n"
    );
    let directory = package_with_os(&source);
    let executable = directory.path().join("echo");
    let built = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "exe", "--output"])
        .arg(&executable)
        .arg(directory.path())
        .output()
        .unwrap();
    assert!(built.status.success(), "{built:?}");
    let input = directory.path().join("input.txt");
    std::fs::write(&input, "xyz\n").unwrap();
    let result = Command::new(&executable)
        .stdin(std::fs::File::open(&input).unwrap())
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    assert_eq!(result.stdout, b"xyz\n");
}

// `deref x` of a borrowed number is a read of the parameter, and a statement before the final
// `return` (a call made for its effect) lowers.
const COPYING: &str = "\
#unrestricted
Small is in 0 to 255
Small has
    copy_of(self ref) Small: return deref self
    value(self) in 0 to 255: self
    release(self):
        return
";

#[test]
fn a_deref_of_a_ref_parameter_is_a_read_of_it() {
    let mlir = emitted(&format!(
        "{COPYING}twice(x Small) Small: return x.copy_of\n"
    ));
    assert!(
        mlir.contains("func.func @Small.copy_of(%arg0: i8 {llvm.zeroext}) -> (i8 {llvm.zeroext})"),
        "{mlir}"
    );
    assert!(
        mlir.contains("func.call @Small.copy_of(%arg0) : (i8) -> i8"),
        "{mlir}"
    );
}

#[test]
fn a_copy_call_runs_natively() {
    let source = format!(
        "{COPYING}#entry\nstart() in 0 to 255:\n    a Small: 42\n    b: a.copy_of\n    return b.value\n"
    );
    assert_eq!(exit_code(&source), Some(42));
}

#[test]
fn a_call_for_its_effect_before_the_return_lowers() {
    let source = "note(x in 0 to 9):\n    return\npick(a in 0 to 9, b in 0 to 9) in 0 to 9:\n    note(a)\n    return b\n#entry\nstart() in 0 to 9: return pick(1, 6)\n";
    assert_eq!(exit_code(source), Some(6));
    // Control: a guard that returns early still picks the right result.
    let early = "pick(a in 0 to 9) in 0 to 9:\n    when a < 5 then\n        return 1\n    return 2\n#entry\nstart() in 0 to 9: return pick(7)\n";
    assert_eq!(exit_code(early), Some(2));
}

#[test]
fn a_deref_that_would_move_a_linear_value_is_refused() {
    let linear = "Token has\n    n in 0 to 9\n    take(self ref) Token: return deref self\n    end(self):\n        return\n";
    let (_directory, path) = fixture(linear);
    let output = command(&path).output().unwrap();
    assert!(!output.status.success(), "{output:?}");
}

/// The draft `core` library lowers and links whole, and a program over it runs.
#[test]
fn the_whole_core_package_lowers_and_links() {
    let directory = tempfile::tempdir().unwrap();
    support::write_program(
        directory.path(),
        "probe",
        "#entry\nstart() in 0 to 9:\n    return 4\n",
    );
    let program = directory.path().join("program");
    let output = exe_command(directory.path(), &program).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(Command::new(&program).status().unwrap().code(), Some(4));
}

// A borrowed array is the address of its first element plus the sibling length: two registers
// for a view, and an element read is a typed load at `base + index * size`.
const VIEW: &str = "\
#unrestricted
Byte is in 0 to 255
Bytes has
    len in 0 to 1000
    data ref [Byte; len]
    at(self ref, index in 0 to 1000 where index < self.len) Byte:
        return deref self.data.[index]
    peek(self ref, index in 0 to 1000 where index < self.len) ref Byte:
        return ref self.data.[index]
";

#[test]
fn an_element_of_a_borrowed_array_lowers_to_a_typed_load() {
    let mlir = emitted(&format!(
        "{VIEW}first(b ref Bytes where b.len > 0) Byte: return b.at(0)\n"
    ));
    assert!(
        mlir.contains("(%arg0_0: i16 {llvm.zeroext}, %arg0_1: i64, %arg1: i16 {llvm.zeroext})"),
        "{mlir}"
    );
    assert!(mlir.contains("llvm.getelementptr %base"), "{mlir}");
    assert!(mlir.contains("llvm.load %addr"), "{mlir}");
    assert!(mlir.contains("!llvm.ptr -> i8"), "{mlir}");
    let peeked = emitted(&format!(
        "{VIEW}first(b ref Bytes where b.len > 0) ref Byte: return b.peek(0)\n"
    ));
    assert!(peeked.contains("llvm.load"), "{peeked}");
}

#[test]
fn an_unproved_index_never_reaches_lowering() {
    let source = VIEW.replace(" where index < self.len", "");
    let (_directory, path) = fixture(&source);
    let output = command(&path).output().unwrap();
    assert!(!output.status.success(), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stdout).is_empty(),
        "{output:?}"
    );
}

#[test]
fn element_writes_store_values_and_mutable_element_results_return_addresses() {
    let writer = "#unrestricted\nByte is in 0 to 255\nBytes has\n    len in 0 to 1000\n    data mut [Byte; len]\n    put(self mut, index in 0 to 1000 where index < self.len, value Byte):\n        self.data.[index] :: value\n        return\n";
    let mlir = emitted(writer);
    assert!(
        mlir.contains("llvm.store %arg2, %addr4 : i8, !llvm.ptr"),
        "{mlir}"
    );
    assert!(mlir.contains("-> (i16 {llvm.zeroext}, i64)"), "{mlir}");
    // Negative control: no bound, no store.
    let unbounded = writer.replace(" where index < self.len", "");
    let (_directory, path) = fixture(&unbounded);
    let output = command(&path).output().unwrap();
    assert!(!output.status.success(), "{output:?}");
    // A `mut` borrow of an element hands out its address, followed by `self`'s registers.
    let borrow = "#unrestricted\nByte is in 0 to 255\nBytes has\n    len in 0 to 1000\n    data mut [Byte; len]\n    slot(self mut, index in 0 to 1000 where index < self.len) mut Byte:\n        return mut self.data.[index]\n";
    let mlir = emitted(borrow);
    assert!(mlir.contains("-> (i64, i16 {llvm.zeroext}, i64)"), "{mlir}");
    assert!(mlir.contains("llvm.ptrtoint"), "{mlir}");
    assert!(mlir.contains("return %sint"), "{mlir}");
}

#[test]
fn comparisons_of_address_sized_numbers_preserve_unsigned_and_mixed_ranges() {
    let unsigned = "pick(a in 0 to 18446744073709551615, b in 0 to 18446744073709551615) in 0 to 1:\n    when a > b then\n        return 1\n    return 0\n";
    assert!(
        emitted(unsigned).contains("arith.cmpi ugt"),
        "{}",
        emitted(unsigned)
    );
    // Different register interpretations are extended exactly before comparing.
    let mixed = "pick(a in 0 to 18446744073709551615, b in -9223372036854775808 to 9223372036854775807) in 0 to 1:\n    when a > b then\n        return 1\n    return 0\n";
    let text = emitted(mixed);
    assert!(text.contains("arith.extui"), "{text}");
    assert!(text.contains("arith.extsi"), "{text}");
    assert!(text.contains("arith.cmpi sgt"), "{text}");
    assert!(text.contains(": i128"), "{text}");
}

#[test]
fn a_while_loop_carries_a_record_as_its_registers() {
    // `rest` is two registers carried through every pass; the loop pops five times.
    let source = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/record_loop.gin"
    ))
    .unwrap();
    assert_eq!(exit_code(&source), Some(5));
    // Control: a loop that never runs leaves the record as it was.
    let none = source.replace("Stack(n: 5, top: 2)", "Stack(n: 0, top: 2)");
    assert_eq!(exit_code(&none), Some(0));
}

/// A range `for` with an invariant carries a record through its passes, and the invariant gives
/// the total effect: five pops of five leave nothing, four pops leave one.
#[test]
fn a_for_loop_carries_a_record_and_its_invariant_gives_the_total_effect() {
    let source = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/record_for_loop.gin"
    ))
    .unwrap();
    assert_eq!(exit_code(&source), Some(0));
    let four = source.replace("for i in 0 to 4 where", "for i in 0 to 3 where");
    assert_eq!(exit_code(&four), Some(1));
    // Negative control: a wrong invariant is refused at entry.
    let wrong = source.replace("rest.count + i = 5", "rest.count + i = 4");
    let (_directory, path) = fixture(&wrong);
    assert!(!command(&path).output().unwrap().status.success());
}

const SLOTTED_ARRAY: &str = "#unrestricted\nByte is in 0 to 255\nByte has\n    as_num(self) in 0 to 255: self\nBag has\n    storage [Byte; 8]\n\n    new() Self: return Self(storage: [0 as Byte; 8])\n\n    get(self ref, index in 0 to 7) Byte: return self.storage.[index]\n\n    put(self mut, index in 0 to 7, value Byte):\n        self.storage.[index] :: value\n        return\n\n    release(self):\n        self is Bag(storage)\n        return\n\n#entry\nstart() in 0 to 255:\n    b: Bag.new\n    b.put(3, 42 as Byte)\n    v: b.get(3)\n    b.release\n    return v.as_num\n";

const SLOTTED_RECORD: &str = "#unrestricted\nByte is in 0 to 255\nByte has\n    as_num(self) in 0 to 255: self\n#unrestricted\nWide has\n    a0 in 0 to 1000\n    a1 in 0 to 1000\n    a2 in 0 to 1000\n    a3 in 0 to 1000\n    a4 in 0 to 1000\n    a5 in 0 to 1000\n    a6 in 0 to 1000\n    a7 in 0 to 1000\n    a8 in 0 to 1000\n    a9 in 0 to 1000\n    a10 in 0 to 1000\n    a11 in 0 to 1000\n    a12 in 0 to 1000\n    a13 in 0 to 1000\n    a14 in 0 to 1000\n    a15 in 0 to 1000\n    a16 in 0 to 1000\n    a17 in 0 to 1000\n    a18 in 0 to 1000\n    a19 in 0 to 1000\n\nmake(x in 0 to 100) Wide: return Wide(a0: x + 0, a1: x + 1, a2: x + 2, a3: x + 3, a4: x + 4, a5: x + 5, a6: x + 6, a7: x + 7, a8: x + 8, a9: x + 9, a10: x + 10, a11: x + 11, a12: x + 12, a13: x + 13, a14: x + 14, a15: x + 15, a16: x + 16, a17: x + 17, a18: x + 18, a19: x + 19)\n\ntotal(w ref Wide) in 0 to 2000: return w.a0 + w.a19\n\nbump(w mut Wide):\n    w.a5 :: 7\n    return\n\n#entry\nmain in 0 to 255:\n    w: make(3)\n    bump(w)\n    return (total(w) + w.a5 + w.a6) % 256\n";

fn run_status(source: &str) -> Option<i32> {
    let directory = package(&[("main.gin", &support::exiting("app", source))]);
    let program = directory.path().join("program");
    let output = exe_command(directory.path(), &program).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    Command::new(&program).status().unwrap().code()
}

fn refused_to_build(source: &str) {
    let directory = package(&[("main.gin", &support::exiting("app", source))]);
    let output = exe_command(directory.path(), &directory.path().join("program"))
        .output()
        .unwrap();
    assert!(!output.status.success(), "{output:?}");
}

/// An owned array of a known length lives in a stack slot and is passed by its address: made in
/// `new` (whose slot ends with it, so it is copied into a slot of the caller's), written in place
/// through a `mut` receiver, read back. Controls: an array made in a loop body (each pass would
/// write over the last) and a sum that would carry one out are refused; an index past the length is
/// unproved by the checker.
#[test]
fn an_owned_array_is_held_in_a_stack_slot_and_passed_by_its_address() {
    assert_eq!(run_status(SLOTTED_ARRAY), Some(42));
    let looped = SLOTTED_ARRAY.replace(
        "#entry\n",
        "churn(n in 0 to 5):\n    for i in 1 to n do\n        c: Bag.new\n        c.release\n    return\n\n#entry\n",
    ).replace("    b.release\n    return v.as_num\n", "    churn(v.as_num % 6)\n    b.release\n    return v.as_num\n");
    refused_to_build(&looped);
    let past = SLOTTED_ARRAY.replace(
        "get(self ref, index in 0 to 7)",
        "get(self ref, index in 0 to 8)",
    );
    let directory = package(&[("main.gin", past.as_str())]);
    let output = exe_command(directory.path(), &directory.path().join("p"))
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("source-check-unproved"),
        "{output:?}"
    );
}

/// A record of twenty numbers, wider than the sixteen registers: held in a slot, passed by address,
/// a field written through `mut` (the callee's new record is copied back into the caller's slot),
/// and every value read back exactly (3 + 22 + 7 + 9). A record of a few numbers still travels in
/// registers.
#[test]
fn a_record_wider_than_the_registers_round_trips_through_a_slot() {
    assert_eq!(run_status(SLOTTED_RECORD), Some(41));
    let directory = package(&[("main.gin", SLOTTED_RECORD)]);
    let mlir = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "mlir"])
        .arg(directory.path())
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&mlir.stdout);
    assert!(
        text.contains("total\"(%arg0: i64) -> (i16 {llvm.zeroext})"),
        "{text}"
    );
    assert!(text.contains("llvm.alloca"), "{text}");
    let small = "#unrestricted\nPair has\n    a in 0 to 9\n    b in 0 to 9\n\nsum(p Pair) in 0 to 18: return p.a + p.b\n\n#entry\nstart() in 0 to 255: return sum(Pair(a: 4, b: 5))\n";
    let directory = package(&[("main.gin", small)]);
    let mlir = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "mlir"])
        .arg(directory.path())
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&mlir.stdout);
    assert!(
        text.contains("sum\"(%arg0_0: i8 {llvm.zeroext}, %arg0_1: i8 {llvm.zeroext})")
            && !text.contains("llvm.alloca"),
        "{text}"
    );
    assert_eq!(run_status(small), Some(9));
}

const SLOT_OWNER: &str = "#unrestricted\nByte is in 0 to 255\n#unrestricted\nAddress is in 0 to 18446744073709551615\nByte has\n    as_num(self) in 0 to 255: self\nBag has\n    storage [Byte; 8]\n\n    new() Self: return Self(storage: [0 as Byte; 8])\n\n    get(self ref, index in 0 to 7) Byte: return self.storage.[index]\n\n    put(self mut, index in 0 to 7, value Byte):\n        self.storage.[index] :: value\n        return\n\n    view(self ref) ref [Byte; 8]: return ref self.storage\n\n    release(self):\n        self is Bag(storage)\n        return\n\n";

/// The address of a slotted value is a loan on its owner: a view of the owned array cannot outlive
/// it (used after the owner ends, or returned out of the function that owns it), and the owner
/// cannot be moved while the view is held.
#[test]
fn a_view_of_a_slotted_array_cannot_outlive_or_move_its_owner() {
    let cases = [
        (
            "#entry\nmain in 0 to 255:\n    b: Bag.new\n    v: b.view\n    b.release\n    x: v.[2]\n    return 0\n",
            "borrow-conflict",
        ),
        (
            "leak() ref [Byte; 8]:\n    b: Bag.new\n    v: b.view\n    b.release\n    return v\n\n#entry\nmain in 0 to 255:\n    return 0\n",
            "borrow-conflict",
        ),
        (
            "consume(b Bag):\n    b.release\n    return\n\n#entry\nmain in 0 to 255:\n    b: Bag.new\n    v: b.view\n    consume(b)\n    x: v.[2]\n    return 0\n",
            "source-check-",
        ),
        (
            "#entry\nmain in 0 to 255:\n    b: Bag.new\n    b.release\n    q: b.get(0)\n    return 0\n",
            "use-after-move",
        ),
    ];
    for (tail, code) in cases {
        let source = format!("{SLOT_OWNER}{tail}");
        let (_directory, path) = fixture(&source);
        let output = command(&path).output().unwrap();
        assert_eq!(output.status.code(), Some(1), "{tail}: {output:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(code),
            "{tail}: {output:?}"
        );
    }
}
