//! A `#wrap` domain providing core's `WrappingArithmetic` is always in its range: `+`, `-` and
//! `*` give the congruent value inside it, so what follows sees that value and never the exact
//! one. A domain that does not wrap cannot provide it.
use std::path::Path;

use package::{CheckedPackage, GraphLimits, Package, PackageError};
use typecheck::{
    BodyResolver, CheckedSourceBody, CheckedSourceCallee, CheckedSourceFile,
    CheckedSourceInstanceHead, Evaluated, Limits, SourceCheckError, SourceType, evaluate_value,
};

const BYTES: &str = "\
use core.ops WrappingArithmetic, ArithmeticFailure

#unrestricted, #wrap
Byte is in 0 to 255
Byte has WrappingArithmetic

#unrestricted, #wrap
Tiny is in -128 to 127
Tiny has WrappingArithmetic

quotient(a Byte, b Byte) Byte or ArithmeticFailure.DivideByZero: a / b

remainder(a Byte, b Byte) Byte or ArithmeticFailure.DivideByZero: a % b

ratio(a Tiny, b Tiny) Tiny or ArithmeticFailure.DivideByZero: a / b

zero() ArithmeticFailure.DivideByZero: ArithmeticFailure.DivideByZero

half(b Byte) in 0 to 127:
    doubled in 0 to 255: b + b
    doubled / 2

difference(a Byte, b Byte) in 0 to 255: a - b

product(a Byte, b Byte) in 0 to 255: a * b

carried(a Byte, b Byte) in 0 to 1: when a + b < a then 1 else 0
";

fn package(source: &str) -> (tempfile::TempDir, Result<CheckedPackage, PackageError>) {
    let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
    std::fs::create_dir_all(&target).unwrap();
    let directory = tempfile::Builder::new()
        .prefix("wrapping-integers-")
        .tempdir_in(target)
        .unwrap();
    let manifest =
        "#settings\nmodule: \"bytes\"\nversion: 0.1.0\n\n#dependencies\ncore: \"../../core\"\n";
    std::fs::write(directory.path().join("mod.flask"), manifest).unwrap();
    std::fs::write(directory.path().join("bytes.gin"), source).unwrap();
    let checked = Package::open(directory.path())
        .unwrap()
        .check(GraphLimits::default(), Limits::default());
    (directory, checked)
}

struct Bodies<'a>(&'a CheckedSourceFile);

impl BodyResolver for Bodies<'_> {
    fn body(&self, callee: CheckedSourceCallee) -> Option<&CheckedSourceBody> {
        match callee {
            CheckedSourceCallee::Local { function } => self.0.bodies[function as usize].as_ref(),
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
    let values = arguments
        .iter()
        .zip(&checked.functions[index].parameters)
        .map(|(&value, ty)| {
            let SourceType::Aggregate { id } = ty else {
                panic!("expected a Byte parameter, got {ty:?}");
            };
            let CheckedSourceInstanceHead::Nominal { schema } =
                checked.instances[*id as usize].head
            else {
                panic!("expected a nominal integer domain");
            };
            Evaluated::Record {
                schema,
                fields: vec![Evaluated::Integer(value.into())],
            }
        })
        .collect::<Vec<_>>();
    let body = checked.bodies[index]
        .as_ref()
        .unwrap_or_else(|| panic!("no body for {name}"));
    evaluate_value(body, &values, &Bodies(checked), &mut 10_000)
        .unwrap_or_else(|| panic!("{name}{arguments:?} did not evaluate"))
}

#[test]
fn wrapping_arithmetic_gives_the_value_inside_the_range_before_anything_else_sees_it() {
    let (_directory, checked) = package(BYTES);
    let checked = checked.expect("a wrapping domain provides WrappingArithmetic");
    let bytes = checked.capsules[checked.graph.root.unwrap()].checked();
    let integer = |value: i128| Evaluated::Integer(value.into());
    assert_eq!(evaluate(bytes, "half", &[200]), integer(72));
    assert_eq!(evaluate(bytes, "half", &[100]), integer(100));
    assert_eq!(evaluate(bytes, "difference", &[3, 5]), integer(254));
    assert_eq!(evaluate(bytes, "product", &[16, 17]), integer(16));
    assert_eq!(evaluate(bytes, "carried", &[200, 100]), integer(1));
    assert_eq!(evaluate(bytes, "carried", &[100, 100]), integer(0));
}

/// Division wraps only where the exact quotient leaves the range (`-128 / -1` in a signed byte)
/// and gives `DivideByZero` for a zero divisor.
#[test]
fn wrapping_division_wraps_its_one_overflow_and_reports_a_zero_divisor() {
    let (_directory, checked) = package(BYTES);
    let checked = checked.expect("a wrapping domain provides WrappingArithmetic");
    let bytes = checked.capsules[checked.graph.root.unwrap()].checked();
    let number = |name: &str, arguments: &[i128]| match evaluate(bytes, name, arguments) {
        Evaluated::Record { fields, .. } => fields,
        other => panic!("{name}{arguments:?} gave {other:?}"),
    };
    let integer = |value: i128| vec![Evaluated::Integer(value.into())];
    assert_eq!(number("quotient", &[200, 7]), integer(28));
    assert_eq!(number("remainder", &[200, 7]), integer(4));
    assert_eq!(number("ratio", &[-128, -1]), integer(-128));
    assert_eq!(number("ratio", &[-100, 7]), integer(-14));
    let zero = evaluate(bytes, "zero", &[]);
    assert_eq!(evaluate(bytes, "quotient", &[200, 0]), zero);
    assert_eq!(evaluate(bytes, "remainder", &[200, 0]), zero);
    assert_eq!(evaluate(bytes, "ratio", &[5, 0]), zero);
}

#[test]
fn a_domain_that_does_not_wrap_cannot_provide_wrapping_arithmetic() {
    let (_directory, checked) = package(&BYTES.replace("#unrestricted, #wrap", "#unrestricted"));
    let Err(PackageError::Check { failure, .. }) = checked else {
        panic!("a plain range would have to leave its range");
    };
    assert_eq!(failure.error, SourceCheckError::Unproved);
}
