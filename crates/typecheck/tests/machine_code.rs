//! `exit: code as (status Word)`: a function that is machine code. Its callers are checked
//! against the function type; its code is a Gin value folded while compiling into the bytes and
//! the registers a call uses.
use typecheck::{
    CheckedSourceFile, Limits, MachineCode, SourceCheckError, SourceCheckFailure,
    check_file_diagnostic,
};

fn run(text: &str) -> Result<CheckedSourceFile, SourceCheckFailure> {
    let file = parser::parse_strict(text).unwrap_or_else(|d| panic!("{text}: {d:?}"));
    check_file_diagnostic(&file, Limits::default())
}

const MACHINE: &str = "\
#unrestricted
Byte is in 0 to 255
#unrestricted
Word is in 0 to 255
#unrestricted
X0 is 'x0'
#unrestricted
X16 is 'x16'
#unrestricted
Register is X0 or X16

Calls has
    arguments [Register; 1]
    results [Register; 1]
    destroyed [Register; 2]

Code has
    bytes [Byte; 4]
    calls Calls

exit: Code(
    bytes: [1, 16, 0, 212]
    calls: Calls(arguments: ['x0'], results: ['x0'], destroyed: ['x0', 'x16'])
) as (status Word)
";

#[test]
fn the_code_is_folded_into_bytes_and_register_names() {
    let file = run(MACHINE).unwrap_or_else(|failure| panic!("{failure:?}"));
    let exit = file
        .functions
        .iter()
        .find(|function| function.name == "exit")
        .unwrap();
    assert_eq!(
        exit.code,
        Some(MachineCode {
            bytes: vec![1, 16, 0, 212],
            arguments: vec!["x0".to_owned()],
            results: vec!["x0".to_owned()],
            destroyed: vec!["x0".to_owned(), "x16".to_owned()],
        })
    );
    assert_eq!(exit.parameters.len(), 1);
}

#[test]
fn a_call_is_checked_against_the_function_type() {
    run(&format!("{MACHINE}stop(n Word): exit(n)\n")).unwrap();
    assert!(run(&format!("{MACHINE}stop(): exit(300)\n")).is_err());
    assert!(run(&format!("{MACHINE}stop(n Word): exit(n, n)\n")).is_err());
}

#[test]
fn a_value_that_is_not_machine_code_is_refused() {
    let text = "\
#unrestricted
Word is in 0 to 255
#unrestricted
Plain has
    n in 0 to 9

exit: Plain(n: 1) as (status Word)
";
    let failure = run(text).expect_err("not machine code");
    assert_eq!(failure.error, SourceCheckError::Type);
    assert!(
        failure
            .detail
            .as_deref()
            .is_some_and(|detail| detail.contains("not machine code")),
        "{failure:?}"
    );
}
