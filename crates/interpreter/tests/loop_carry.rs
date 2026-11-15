use std::hint::black_box;
use std::time::Instant;

use interpreter::{Interpreter, Program, Value};
use typecheck::{BodyResolver, CheckedSourceBody, CheckedSourceCallee, evaluate_body};

struct NoBodies;

impl BodyResolver for NoBodies {
    fn body(&self, _: CheckedSourceCallee) -> Option<&CheckedSourceBody> {
        None
    }
}

const SWAP: &str = "\
range(n in 0 to 10) in 0 to 99:
    left in 0 to 9: 2
    right in 0 to 9: 7
    for i in 1 to n do
        old: left
        left :: right
        right :: old
    return left * 10 + right
count(n in 0 to 10) in 0 to 99:
    left in 0 to 9: 2
    right in 0 to 9: 7
    i in 0 to 10: 0
    while i < n do
        old: left
        left :: right
        right :: old
        i :: i + 1
    return left * 10 + right
";

#[test]
fn each_iteration_reads_the_previous_carried_values() {
    let program = Program::from_source(SWAP).unwrap();
    let mut interpreter = Interpreter::new(&program);
    for count in [0, 1, 2, 3, 10, 1, 0] {
        let expected = if count % 2 == 0 { 27 } else { 72 };
        for function in ["range", "count"] {
            let result = interpreter
                .call(function, &[], &[Value::integer(count)])
                .unwrap();
            assert_eq!(result.value, Value::integer(expected));
            assert!(result.mutated.is_empty());
        }
        let body = range_body(&program);
        let folded = evaluate_body(body, &[count.into()], &NoBodies, &mut 10_000).unwrap();
        assert_eq!(folded.as_i128(), expected);
    }
}

fn range_body(program: &Program) -> &CheckedSourceBody {
    let checked = program.root().checked();
    let index = checked
        .functions
        .iter()
        .position(|function| function.name == "range")
        .unwrap();
    checked.bodies[index].as_ref().unwrap()
}

const COUNTING: &str = "\
range(n in 0 to 1000) in 0 to 1001:
    result in 0 to 1001: 0
    for i in 1 to n do
        result :: i
    return result
count(n in 0 to 1000) in 0 to 1001:
    i in 0 to 1001: 0
    while i < n do
        i :: i + 1
    return i
";

#[test]
#[ignore = "release performance measurement"]
fn loop_evaluation_performance() {
    let program = Program::from_source(COUNTING).unwrap();
    for count in [0, 10, 1000] {
        let arguments = [Value::integer(count)];
        for function in ["range", "count"] {
            let result = Interpreter::new(&program)
                .call(function, &[], &arguments)
                .unwrap();
            assert_eq!(result.value, Value::integer(count));
            measure(&format!("{function}-{count}"), count as u64, || {
                Interpreter::new(&program)
                    .call(black_box(function), &[], black_box(&arguments))
                    .unwrap()
                    .value
                    .as_integer()
                    .unwrap()
                    .as_u64()
            });
        }
        let body = range_body(&program);
        let arguments = [count.into()];
        measure(&format!("fold-{count}"), count as u64, || {
            evaluate_body(
                black_box(body),
                black_box(&arguments),
                &NoBodies,
                &mut 1_000_000,
            )
            .unwrap()
            .as_u64()
        });
    }
}

fn measure(name: &str, expected: u64, mut action: impl FnMut() -> u64) {
    const ITERATIONS: u64 = 100;
    assert_eq!(action(), expected);
    let mut samples_us = Vec::with_capacity(21);
    for _ in 0..21 {
        let start = Instant::now();
        let mut result = 0;
        for _ in 0..ITERATIONS {
            result += black_box(action());
        }
        samples_us.push(start.elapsed().as_secs_f64() * 1e6 / ITERATIONS as f64);
        assert_eq!(result, expected * ITERATIONS);
    }
    println!("{name}: microseconds per evaluation {samples_us:?}");
}
