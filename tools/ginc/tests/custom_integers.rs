//! Import the real core package and evaluate custom-integer bodies with Rust-supplied inputs.
//! LLVM execution is covered separately by `union_members_runtime`; this is evaluator coverage.
use std::path::Path;
use std::process::Command;

use package::{CheckedPackage, GraphLimits, Package};
use typecheck::{
    BodyResolver, CheckedSourceBody, CheckedSourceCallee, CheckedSourceFile,
    CheckedSourceInstanceHead, Evaluated, Limits, SourceType, evaluate_value,
};

fn fixture() -> tempfile::TempDir {
    let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
    std::fs::create_dir_all(&target).unwrap();
    let directory = tempfile::Builder::new()
        .prefix("custom-integers-")
        .tempdir_in(target)
        .unwrap();
    package(directory.path());
    directory
}

fn package(root: &Path) {
    // The temporary package lives under the repository's target directory.
    let manifest =
        "#settings\nmodule: \"custom\"\nversion: 0.1.0\n\n#dependencies\ncore: \"../../core\"\n";
    std::fs::write(root.join("mod.flask"), manifest).unwrap();
    std::fs::write(
        root.join("integers.gin"),
        include_str!("fixtures/custom_integers.gin"),
    )
    .unwrap();
}

fn check(root: &Path) -> CheckedPackage {
    // Six providers instantiate thirty default methods; allow a package-sized work budget.
    let limits = Limits {
        work_max: 1_000_000,
        ..Limits::default()
    };
    Package::open(root)
        .unwrap()
        .check(GraphLimits::default(), limits)
        .expect("custom integers import the real core package")
}

struct Bodies<'a>(&'a CheckedSourceFile);

impl BodyResolver for Bodies<'_> {
    fn body(&self, callee: CheckedSourceCallee) -> Option<&CheckedSourceBody> {
        match callee {
            CheckedSourceCallee::Local { function } => self.0.bodies[function as usize].as_ref(),
            // Imported trait defaults are checked and recorded in the providing module.
            CheckedSourceCallee::Dependency { .. } => None,
        }
    }
}

fn evaluate(checked: &CheckedSourceFile, name: &str, arguments: &[i128]) -> Evaluated {
    let index = checked
        .functions
        .iter()
        .position(|f| f.name == name)
        .unwrap();
    let function = &checked.functions[index];
    assert_eq!(arguments.len(), function.parameters.len());
    assert!(arguments.len() <= 3);
    let values: Vec<_> = arguments
        .iter()
        .zip(&function.parameters)
        .map(|(&value, ty)| {
            let integer = Evaluated::Integer(value.into());
            match ty {
                SourceType::Integer { .. } => integer,
                SourceType::Aggregate { id } => {
                    let CheckedSourceInstanceHead::Nominal { schema } =
                        checked.instances[*id as usize].head
                    else {
                        panic!("expected a nominal integer domain");
                    };
                    Evaluated::Record {
                        schema,
                        fields: vec![integer],
                    }
                }
                other => panic!("unexpected argument type: {other:?}"),
            }
        })
        .collect();
    let body = checked.bodies[index]
        .as_ref()
        .unwrap_or_else(|| panic!("no recorded body for {name}"));
    evaluate_value(body, &values, &Bodies(checked), &mut 10_000)
        .unwrap_or_else(|| panic!("{name}{arguments:?} did not evaluate"))
}

fn assert_arithmetic(
    checked: &CheckedSourceFile,
    name: &str,
    arguments: &[i128],
    expected: Result<i128, &str>,
) {
    let actual = evaluate(checked, name, arguments);
    match expected {
        Ok(value) => {
            let Evaluated::Record { fields, .. } = &actual else {
                panic!("{name}{arguments:?}: expected a result union, got {actual:?}");
            };
            assert_eq!(
                *fields,
                vec![Evaluated::Integer(value.into())],
                "{name}{arguments:?}"
            );
        }
        // Compare the actual case identity, not just its name: all operations and providers
        // must return the same imported ArithmeticFailure cases.
        Err(failure) => assert_eq!(
            actual,
            evaluate(checked, failure, &[]),
            "{name}{arguments:?}"
        ),
    }
}

#[test]
fn custom_integer_addition_evaluates_every_pair_in_small_ranges() {
    let directory = fixture();
    let package = check(directory.path());
    let checked = package.capsules[package.graph.root.unwrap()].checked();
    let mut count = 0;
    for (name, lower, upper) in [
        ("quarter", 0, 3),
        ("temperature", -5, 5),
        ("positive", 2, 5),
        ("negative", -5, -2),
    ] {
        for a in lower..=upper {
            for b in lower..=upper {
                let sum = a + b;
                let expected = if (lower..=upper).contains(&sum) {
                    sum
                } else {
                    99
                };
                assert_eq!(
                    evaluate(checked, name, &[a, b]),
                    Evaluated::Integer(expected.into()),
                    "{name}({a}, {b})"
                );
                count += 1;
            }
        }
    }
    assert_eq!(count, 169);
}

#[test]
fn custom_integer_addition_evaluates_full_width_boundaries() {
    let directory = fixture();
    let package = check(directory.path());
    let checked = package.capsules[package.graph.root.unwrap()].checked();
    let unsigned_max = i128::from(u64::MAX);
    let high_bit = 1i128 << 63;
    let signed_min = i128::from(i64::MIN);
    let signed_max = i128::from(i64::MAX);
    for (a, b, expected) in [
        (0, 0, Some(0)),
        (unsigned_max, 0, Some(unsigned_max)),
        (unsigned_max - 1, 1, Some(unsigned_max)),
        (high_bit, 1, Some(high_bit + 1)),
        (unsigned_max, 1, None),
        (unsigned_max, unsigned_max, None),
    ] {
        assert_arithmetic(
            checked,
            "WideUnsigned.add",
            &[a, b],
            expected.ok_or("overflow"),
        );
    }
    for (a, b, expected) in [
        (signed_min, 0, Some(signed_min)),
        (signed_max, 0, Some(signed_max)),
        (signed_min, signed_max, Some(-1)),
        (signed_min + 1, -1, Some(signed_min)),
        (signed_max - 1, 1, Some(signed_max)),
        (signed_min, -1, None),
        (signed_max, 1, None),
        (signed_min, signed_min, None),
        (signed_max, signed_max, None),
    ] {
        assert_arithmetic(
            checked,
            "WideSigned.add",
            &[a, b],
            expected.ok_or("overflow"),
        );
    }
}

#[test]
fn composed_arithmetic_evaluates_every_operation_and_shares_failure_cases() {
    let directory = fixture();
    let package = check(directory.path());
    let checked = package.capsules[package.graph.root.unwrap()].checked();
    let mut count = 0;
    for (domain, lower, upper) in [
        ("Quarter", 0, 3),
        ("Temperature", -5, 5),
        ("Positive", 2, 5),
        ("Negative", -5, -2),
    ] {
        for method in ["add", "subtract", "multiply", "divide", "remainder"] {
            let name = format!("{domain}.{method}");
            for a in lower..=upper {
                for b in lower..=upper {
                    let expected = arithmetic_result(method, a, b, lower, upper);
                    assert_arithmetic(checked, &name, &[a, b], expected);
                    count += 1;
                }
            }
        }
    }
    assert_eq!(count, 845);
}

fn arithmetic_result(
    method: &str,
    a: i128,
    b: i128,
    lower: i128,
    upper: i128,
) -> Result<i128, &'static str> {
    if matches!(method, "divide" | "remainder") && b == 0 {
        return Err("divide_by_zero");
    }
    let result = match method {
        "add" => a + b,
        "subtract" => a - b,
        "multiply" => a * b,
        "divide" => a / b,
        "remainder" => a % b,
        _ => panic!("unknown arithmetic method"),
    };
    if (lower..=upper).contains(&result) {
        Ok(result)
    } else {
        Err("overflow")
    }
}

#[test]
fn composed_arithmetic_checks_full_width_overflow_and_zero_divisors() {
    let directory = fixture();
    let package = check(directory.path());
    let checked = package.capsules[package.graph.root.unwrap()].checked();
    let unsigned_max = i128::from(u64::MAX);
    let signed_min = i128::from(i64::MIN);
    let signed_max = i128::from(i64::MAX);
    for (method, a, b, expected) in [
        ("WideUnsigned.subtract", 0, 1, Err("overflow")),
        (
            "WideUnsigned.subtract",
            unsigned_max,
            1,
            Ok(unsigned_max - 1),
        ),
        ("WideUnsigned.multiply", unsigned_max, 1, Ok(unsigned_max)),
        ("WideUnsigned.multiply", unsigned_max, 2, Err("overflow")),
        (
            "WideUnsigned.multiply",
            unsigned_max,
            unsigned_max,
            Err("overflow"),
        ),
        ("WideUnsigned.divide", unsigned_max, 1, Ok(unsigned_max)),
        (
            "WideUnsigned.divide",
            unsigned_max,
            0,
            Err("divide_by_zero"),
        ),
        ("WideUnsigned.remainder", unsigned_max, 2, Ok(1)),
        (
            "WideUnsigned.remainder",
            unsigned_max,
            0,
            Err("divide_by_zero"),
        ),
        ("WideSigned.subtract", signed_min, 1, Err("overflow")),
        ("WideSigned.subtract", signed_max, -1, Err("overflow")),
        ("WideSigned.multiply", signed_min, -1, Err("overflow")),
        ("WideSigned.multiply", signed_min, 1, Ok(signed_min)),
        (
            "WideSigned.multiply",
            signed_max,
            signed_max,
            Err("overflow"),
        ),
        ("WideSigned.divide", signed_min, -1, Err("overflow")),
        ("WideSigned.divide", signed_min, 1, Ok(signed_min)),
        ("WideSigned.divide", signed_min, 0, Err("divide_by_zero")),
        ("WideSigned.remainder", signed_min, -1, Ok(0)),
        ("WideSigned.remainder", signed_min, 0, Err("divide_by_zero")),
    ] {
        assert_arithmetic(checked, method, &[a, b], expected);
    }
}

#[test]
fn custom_integer_callers_cannot_ignore_overflow_or_supply_out_of_range_values() {
    let directory = fixture();
    for invalid in [
        "\nbad(a Quarter, b Quarter) Quarter: a + b\n",
        "\nbad() Quarter: 4\n",
    ] {
        let source = format!("{}{invalid}", include_str!("fixtures/custom_integers.gin"));
        parser::parse_strict(&source).expect("the negative control is valid syntax");
        std::fs::write(directory.path().join("integers.gin"), source).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
            .args(["--emit", "check", "--message-format=json"])
            .arg(directory.path())
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1), "{invalid}: {output:?}");
        let messages: Vec<serde_json::Value> = String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert!(
            messages
                .iter()
                .any(|message| message["reason"] == "diagnostic"),
            "{invalid}: {messages:?}"
        );
    }
}
