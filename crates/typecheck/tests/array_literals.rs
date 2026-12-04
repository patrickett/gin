//! `[a, b, c]` is recorded element by element, so an array computed from constants is itself a
//! compile-time value.
use i256::I256;
use typecheck::{
    BodyResolver, CheckedSourceBody, CheckedSourceCallee, CheckedSourceFile, Evaluated, Limits,
    check_file, evaluate_value,
};

struct Bodies<'a>(&'a [Option<CheckedSourceBody>]);

impl BodyResolver for Bodies<'_> {
    fn body(&self, callee: CheckedSourceCallee) -> Option<&CheckedSourceBody> {
        match callee {
            CheckedSourceCallee::Local { function } => self.0[function as usize].as_ref(),
            CheckedSourceCallee::Dependency { .. } => None,
        }
    }
}

fn evaluated(text: &str, function: &str, arguments: &[Evaluated]) -> Option<Evaluated> {
    let file = parser::parse_strict(text).expect("valid syntax");
    let checked: CheckedSourceFile = check_file(&file, Limits::default()).expect("checks");
    let index = checked.functions.iter().position(|f| f.name == function)?;
    let body = checked.bodies[index].as_ref().expect("recorded");
    evaluate_value(body, arguments, &Bodies(&checked.bodies), &mut 10_000)
}

fn int(value: u32) -> Evaluated {
    Evaluated::Integer(I256::from(value))
}

const BYTE: &str = "#unrestricted\nByte is in 0 to 255\n";

/// The numbers of an array of domain values, each a record holding its integer.
fn numbers(value: Evaluated) -> Vec<Evaluated> {
    let Evaluated::Array(elements) = value else {
        panic!("not an array: {value:?}");
    };
    elements
        .into_iter()
        .map(|element| match element {
            Evaluated::Record { mut fields, .. } if fields.len() == 1 => fields.remove(0),
            other => other,
        })
        .collect()
}

#[test]
fn an_array_of_computed_elements_evaluates_to_its_elements() {
    let text = format!(
        "{BYTE}low(word in 0 to 0xFFFFFFFF) Byte: word % 256

bytes(word in 0 to 0xFFFFFFFF) [Byte; 4]:
    [low(word), low(word / 256), low(word / 65536), low(word / 16777216)]
"
    );
    let value = evaluated(&text, "bytes", &[int(0xD4001001)]).expect("evaluates");
    assert_eq!(
        numbers(value),
        vec![int(0x01), int(0x10), int(0x00), int(0xD4)]
    );
}

#[test]
fn an_unknown_element_leaves_the_array_unknown() {
    let text = format!("{BYTE}pair(a Byte) [Byte; 2]: [a, 1]\n");
    assert_eq!(evaluated(&text, "pair", &[]), None);
}
