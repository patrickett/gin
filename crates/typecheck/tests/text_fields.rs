//! A record may hold texts (register names, banks) as arrays of their bytes.
use typecheck::{Limits, SourceCheckError, check_file};

fn check(text: &str) -> Result<(), SourceCheckError> {
    let source = parser::parse_strict(text).expect("strict source syntax");
    check_file(&source, Limits::default()).map(|_| ())
}

const REGISTER: &str = "\
#unrestricted
Byte is in 0 to 255

Register has
    architecture [Byte; 7]
    bank [Byte; 7]
    index in 0 to 255

";

#[test]
fn a_record_with_text_fields_is_built_by_a_nullary_function() {
    check(&format!(
        "{REGISTER}x0 Register: Register(architecture: 'aarch64', bank: 'general', index: 0)\n"
    ))
    .unwrap();
    // Double-quoted text without holes is the same text.
    check(&format!(
        "{REGISTER}x0 Register: Register(architecture: \"aarch64\", bank: \"general\", index: 0)\n"
    ))
    .unwrap();
}

#[test]
fn its_text_is_read_while_compiling() {
    check(&format!(
        "{REGISTER}is_general(r ref Register) in 0 to 1:\n    return when r.bank is\n        'general' then 1\n        else 0\n"
    ))
    .unwrap();
}

#[test]
fn a_text_field_takes_text_not_a_number() {
    assert_eq!(
        check(&format!(
            "{REGISTER}x0 Register: Register(architecture: 1, bank: 'general', index: 0)\n"
        )),
        Err(SourceCheckError::Type)
    );
}

#[test]
fn a_text_as_long_as_its_field_is_needed() {
    assert_eq!(
        check(&format!(
            "{REGISTER}x0 Register: Register(architecture: 'x86', bank: 'general', index: 0)\n"
        )),
        Err(SourceCheckError::Type)
    );
}

#[test]
fn a_field_must_be_given() {
    assert!(
        check(&format!(
            "{REGISTER}x0 Register: Register(architecture: 'aarch64', index: 0)\n"
        ))
        .is_err()
    );
}
