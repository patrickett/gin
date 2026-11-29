use i256::I256;
use typecheck::{
    BodyResolver, CheckedSourceBody, CheckedSourceCallee, CheckedSourceFile, Evaluated, Limits,
    check_file_diagnostic, evaluate_value, evaluate_value_with,
};

const SOURCE: &str = "\
Add has
    #infix('+')
    add(self, rhs Self) Self or .Overflow:
        a in domain of Self: self
        b in domain of Self: rhs
        sum: a + b
        when sum is in domain of Self
            then sum as Self
            else .Overflow

#unrestricted
WideUnsigned is in 0 to 18446744073709551615
WideUnsigned has Add

wide_unsigned(a WideUnsigned, b WideUnsigned, expected in domain of WideUnsigned) in 0 to 2:
    when a + b is
        n in domain of WideUnsigned then when n = expected then 0 else 2
        .Overflow then 1
";

struct Bodies<'a>(&'a [Option<CheckedSourceBody>]);

impl BodyResolver for Bodies<'_> {
    fn body(&self, callee: CheckedSourceCallee) -> Option<&CheckedSourceBody> {
        match callee {
            CheckedSourceCallee::Local { function } => self.0[function as usize].as_ref(),
            CheckedSourceCallee::Dependency { .. } => None,
        }
    }
}

fn integer(value: u64) -> Evaluated {
    Evaluated::Integer(I256::from(value))
}

fn evaluate(checked: &CheckedSourceFile, arguments: &[u64]) -> Option<Evaluated> {
    let index = checked
        .functions
        .iter()
        .position(|function| function.name == "wide_unsigned")?;
    evaluate_value(
        checked.bodies[index].as_ref()?,
        &[
            Evaluated::Record {
                schema: 0,
                fields: vec![integer(arguments[0])],
            },
            Evaluated::Record {
                schema: 0,
                fields: vec![integer(arguments[1])],
            },
            integer(arguments[2]),
        ],
        &Bodies(&checked.bodies),
        &mut 10_000,
    )
}

#[test]
fn add_overflow_and_successful_sum_match_paths_evaluate() {
    let file = parser::parse_strict(SOURCE).expect("source parses");
    let checked = check_file_diagnostic(&file, Limits::default()).unwrap();
    let max = u64::MAX;

    assert_eq!(evaluate(&checked, &[max, 1, 0]), Some(integer(1)));
    assert_eq!(evaluate(&checked, &[40, 2, 42]), Some(integer(0)));
    assert_eq!(evaluate(&checked, &[40, 2, 43]), Some(integer(2)));
}

#[test]
fn ignoring_an_inactive_arm_does_not_bypass_execution_limits() {
    let file = parser::parse_strict(SOURCE).unwrap();
    let checked = check_file_diagnostic(&file, Limits::default()).unwrap();
    let index = checked
        .functions
        .iter()
        .position(|f| f.name == "wide_unsigned")
        .unwrap();
    let body = checked.bodies[index].as_ref().unwrap();
    let arguments = [
        Evaluated::Record {
            schema: 0,
            fields: vec![integer(u64::MAX)],
        },
        Evaluated::Record {
            schema: 0,
            fields: vec![integer(1)],
        },
        integer(0),
    ];
    assert_eq!(
        evaluate_value(body, &arguments, &Bodies(&checked.bodies), &mut 0),
        None
    );
    assert_eq!(
        evaluate_value_with(body, &arguments, &Bodies(&checked.bodies), &mut 10_000, 0),
        None,
    );
}
