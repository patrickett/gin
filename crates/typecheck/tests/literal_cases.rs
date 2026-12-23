//! A text literal in an `or` list is a case that carries nothing and whose value is that text:
//! `Status is 'active' or 'disabled'` is `Status is .Active = 'active' or .Disabled = 'disabled'`
//! without names. The literal is written wherever the case is meant.
use i256::I256;
use typecheck::{
    CheckedSourceBodyKind, CheckedSourceFile, Discriminant, Limits, SourceCheckError,
    SourceCheckFailure, check_file_diagnostic, constant_numbers,
};

fn run(text: &str) -> Result<CheckedSourceFile, SourceCheckFailure> {
    let file = parser::parse_strict(text).unwrap_or_else(|d| panic!("{text}: {d:?}"));
    check_file_diagnostic(&file, Limits::default())
}

fn accepts(text: &str) -> CheckedSourceFile {
    run(text).unwrap_or_else(|failure| panic!("{text}\n{failure:?}"))
}

fn refuses(text: &str, error: SourceCheckError) {
    let failure = run(text).expect_err(text);
    assert_eq!(failure.error, error, "{text}: {failure:?}");
}

const STATUS: &str = "#unrestricted\nStatus is 'active' or 'disabled'\n";

const REGISTERS: &str = "\
#unrestricted
X16 is 'x16'
#unrestricted
Nzcv is 'nzcv'
#unrestricted
Register is X16 or Nzcv
";

fn discriminant(file: &CheckedSourceFile, name: &str) -> Option<Discriminant> {
    file.aggregates
        .iter()
        .find(|aggregate| aggregate.name == name)
        .unwrap_or_else(|| panic!("no `{name}`"))
        .discriminant
        .clone()
}

#[test]
fn each_literal_is_a_case_valued_by_its_text() {
    let file = accepts(STATUS);
    assert_eq!(
        discriminant(&file, "Status.'active'"),
        Some(Discriminant::Text("active".to_owned()))
    );
    assert_eq!(
        discriminant(&file, "Status.'disabled'"),
        Some(Discriminant::Text("disabled".to_owned()))
    );
}

#[test]
fn one_literal_is_a_type_of_one_value() {
    let file = accepts("#unrestricted\nX16 is 'x16'\n");
    assert_eq!(
        discriminant(&file, "X16.'x16'"),
        Some(Discriminant::Text("x16".to_owned()))
    );
}

#[test]
fn a_literal_is_listed_once() {
    refuses(
        "Status is 'active' or 'active'\n",
        SourceCheckError::Duplicate,
    );
}

#[test]
fn a_literal_is_written_where_its_case_is_meant() {
    accepts(&format!("{STATUS}start() Status: 'active'\n"));
    accepts(&format!("{REGISTERS}scratch() Register: 'x16'\n"));
    accepts(&format!("{REGISTERS}scratch() X16: 'x16'\n"));
}

#[test]
fn a_literal_that_is_no_case_is_refused() {
    assert!(run(&format!("{STATUS}start() Status: 'paused'\n")).is_err());
    assert!(run(&format!("{REGISTERS}scratch() X16: 'nzcv'\n")).is_err());
}

#[test]
fn a_literal_is_matched_as_its_case() {
    accepts(&format!(
        "{STATUS}on(s Status) in 0 to 1: when s is\n    'active' then 1\n    'disabled' then 0\n"
    ));
}

#[test]
fn a_match_must_cover_every_literal() {
    assert!(
        run(&format!(
            "{STATUS}on(s Status) in 0 to 1: when s is\n    'active' then 1\n"
        ))
        .is_err()
    );
}

#[test]
fn the_value_of_a_case_is_its_text() {
    let file = accepts(
        "#unrestricted\nRegister is 'x16' or 'x17'\nname(register Register): return register.value\n",
    );
    let index = file
        .functions
        .iter()
        .position(|f| f.name == "name")
        .unwrap();
    let body = file.bodies[index].as_ref().expect("recorded");
    let nodes = &body.expressions;
    let texts: Vec<Vec<I256>> = nodes
        .iter()
        .filter_map(|node| {
            let CheckedSourceBodyKind::StaticArray { elements } = &node.kind else {
                return None;
            };
            let mut numbers = Vec::new();
            for element in elements {
                constant_numbers(nodes, *element, &mut numbers)?;
            }
            Some(numbers)
        })
        .collect();
    for text in ["x16", "x17"] {
        let bytes = text.bytes().map(I256::from).collect();
        assert!(texts.contains(&bytes), "{text}: {body:?}");
    }
}
