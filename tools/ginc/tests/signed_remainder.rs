#[path = "support/call_main.rs"]
mod call_main;
use std::io::Write;
use std::process::{Command, Stdio};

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
    assert!(output.status.success(), "{program}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn emit(divisors: &str, body: &str) -> String {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("remainder.gin");
    let source = format!(
        "remainder(n in -9223372036854775808 to 9223372036854775807, \
         d in {divisors}) in -2 to 2: {body}\n"
    );
    std::fs::write(&path, source).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "mlir"])
        .arg(path)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8(output.stdout).unwrap();
    text[text.find("module {").unwrap()..text.rfind("\n}").unwrap() + 2].to_owned()
}

fn main_function(module: &str, divisors: &[i64]) -> String {
    let (parameters, (result, _)) = call_main::signature(module, "remainder");
    let (dividend_bits, divisor_bits) = (parameters[0].0, parameters[1].0);
    let mut body = String::from(
        "module {\n  func.func @main() -> i32 attributes {llvm.passthrough = [\"nounwind\", \"no-builtins\"]} {\n",
    );
    body.push_str("    %zero = arith.constant 0 : i32\n");
    let mut previous = "%zero".to_owned();
    let mut index = 0;
    for dividend in [i64::MIN, i64::MIN + 1, -7, -1, 0, 1, 7, i64::MAX] {
        for &divisor in divisors {
            let expected = if divisor == 0 {
                0
            } else {
                i128::from(dividend) % i128::from(divisor)
            };
            body.push_str(&format!(
                "    %n{index} = arith.constant {dividend} : i{dividend_bits}\n\
                 %d{index} = arith.constant {divisor} : i{divisor_bits}\n\
                 %r{index} = func.call @remainder(%n{index}, %d{index}) : (i{dividend_bits}, i{divisor_bits}) -> i{result}\n\
                 %e{index} = arith.constant {expected} : i{result}\n\
                 %bad{index} = arith.cmpi ne, %r{index}, %e{index} : i{result}\n\
                 %err{index} = arith.extui %bad{index} : i1 to i32\n\
                 %sum{index} = arith.addi {previous}, %err{index} : i32\n"
            ));
            previous = format!("%sum{index}");
            index += 1;
        }
    }
    body.push_str(&format!("    return {previous} : i32\n  }}\n"));
    body
}

fn verify(divisors: &str, values: &[i64], body: &str) {
    let mlir = emit(divisors, body);
    let mlir = mlir.replacen("module {", &main_function(&mlir, values), 1);
    let lowered = pipe(
        "mlir-opt",
        &[
            "--convert-scf-to-cf",
            "--convert-arith-to-llvm",
            "--convert-cf-to-llvm",
            "--convert-func-to-llvm",
            "--reconcile-unrealized-casts",
        ],
        &mlir,
    );
    let llvm = pipe("mlir-translate", &["--mlir-to-llvmir"], &lowered);
    let optimized = pipe("opt", &["-S", "-passes=default<O2>"], &llvm);
    assert!(!optimized.contains("poison"), "{optimized}");
    let directory = tempfile::tempdir().unwrap();
    for (name, program) in [("original", llvm), ("optimized", optimized)] {
        let path = directory.path().join(format!("{name}.ll"));
        std::fs::write(&path, program).unwrap();
        assert_eq!(
            Command::new("lli").arg(path).status().unwrap().code(),
            Some(0)
        );
    }
}

#[test]
fn signed_remainders_remain_defined_at_register_boundaries_after_optimization() {
    verify("-3 to -1", &[-3, -2, -1], "n % d");
    verify("1 to 3", &[1, 2, 3], "n % d");
}

#[test]
fn a_guarded_remainder_preserves_zero_and_negative_divisor_behavior() {
    verify(
        "-3 to 3",
        &[-3, -2, -1, 0, 1, 2, 3],
        "when d < 0 then n % d else when d > 0 then n % d else 0",
    );
}
