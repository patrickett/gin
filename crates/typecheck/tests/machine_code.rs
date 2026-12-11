//! `exit: code as (status Word)`: a function whose code is given. Its callers are checked
//! against the function type; its code is an array folded while compiling, whose memory image
//! is an object file that defines it. What is in the file is the linker's to judge.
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

bytes() [Byte; 8]: [48, 0, 128, 210, 192, 3, 95, 214]

#unchecked
exit: bytes() as (status Word)
";

#[test]
fn the_code_is_folded_into_its_numbers() {
    let file = run(MACHINE).unwrap_or_else(|failure| panic!("{failure:?}"));
    let exit = file
        .functions
        .iter()
        .find(|function| function.name == "exit")
        .unwrap();
    assert_eq!(
        exit.code,
        Some(MachineCode {
            unit: 1,
            units: vec![48, 0, 128, 210, 192, 3, 95, 214],
        })
    );
    assert_eq!(exit.parameters.len(), 1);
}

#[test]
fn each_number_takes_the_bytes_its_type_does() {
    let text = "\
#unrestricted
Word is in 0 to 255
#unrestricted
Instruction is in 0 to 0xFFFFFFFF

words() [Instruction; 2]: [0xD2800030 as Instruction, 0xD65F03C0 as Instruction]

#unchecked
exit: words() as (status Word)
";
    let file = run(text).unwrap_or_else(|failure| panic!("{failure:?}"));
    let exit = file
        .functions
        .iter()
        .find(|function| function.name == "exit")
        .unwrap();
    assert_eq!(
        exit.code,
        Some(MachineCode {
            unit: 4,
            units: vec![0xD2800030, 0xD65F03C0],
        })
    );
}

#[test]
fn a_call_is_checked_against_the_function_type() {
    run(&format!("{MACHINE}stop(n Word): exit(n)\n")).unwrap();
    assert!(run(&format!("{MACHINE}stop(): exit(300)\n")).is_err());
    assert!(run(&format!("{MACHINE}stop(n Word): exit(n, n)\n")).is_err());
}

#[test]
fn code_is_unproved_and_must_say_so() {
    let text = MACHINE.replace("#unchecked\n", "");
    let failure = run(&text).expect_err("not marked unchecked");
    assert_eq!(failure.error, SourceCheckError::Malformed);
    assert!(
        failure
            .detail
            .as_deref()
            .is_some_and(|detail| detail.contains("#unchecked")),
        "{failure:?}"
    );
}

#[test]
fn a_value_that_is_not_an_object_files_bytes_is_refused() {
    for value in ["Plain(n: 1)", "[1, 18446744073709551616]"] {
        let text = format!(
            "\
#unrestricted
Word is in 0 to 255
#unrestricted
Plain has
    n in 0 to 9

#unchecked
exit: {value} as (status Word)
"
        );
        let failure = run(&text).expect_err("not an object file");
        assert_eq!(failure.error, SourceCheckError::Type, "{value}");
        assert!(
            failure
                .detail
                .as_deref()
                .is_some_and(|detail| detail.contains("not an object file")),
            "{failure:?}"
        );
    }
}
