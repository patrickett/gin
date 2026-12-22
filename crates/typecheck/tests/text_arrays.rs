//! A text literal where an array of numbers is declared is that array: `'hi'` is `[104, 105]`.
//! Each byte is checked as a written number is, so no byte type is known to the checker.
use i256::I256;
use typecheck::{
    BodyResolver, CheckedSourceBody, CheckedSourceCallee, Evaluated, Limits, SourceCheckError,
    check_file, check_file_diagnostic, check_module, evaluate_value,
};

const TYPES: &str = "\
#unrestricted
Byte is in 0 to 255

#unrestricted
Ascii is in 0 to 127

#unrestricted
Wide is in 0 to 70000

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

fn check(tail: &str) -> Result<(), SourceCheckError> {
    let source = parser::parse_strict(&format!("{TYPES}{tail}")).expect("valid syntax");
    check_file(&source, Limits::default()).map(|_| ())
}

fn refusal(tail: &str) -> String {
    let source = parser::parse_strict(&format!("{TYPES}{tail}")).expect("valid syntax");
    let failure = check_file_diagnostic(&source, Limits::default()).expect_err(tail);
    failure.detail.expect("a refusal says why")
}

/// The numbers of the array `f` returns.
fn numbers(tail: &str) -> Vec<Evaluated> {
    let source = parser::parse_strict(&format!("{TYPES}{tail}")).expect("valid syntax");
    let checked = check_file(&source, Limits::default()).expect(tail);
    let index = checked
        .functions
        .iter()
        .position(|f| f.name == "f")
        .unwrap();
    let body = checked.bodies[index].as_ref().expect("recorded");
    let value = evaluate_value(body, &[], &Bodies(&checked.bodies), &mut 10_000);
    let Some(Evaluated::Array(elements)) = value else {
        panic!("not an array: {value:?}");
    };
    let number = |element| match element {
        Evaluated::Record { mut fields, .. } if fields.len() == 1 => fields.remove(0),
        other => other,
    };
    elements.into_iter().map(number).collect()
}

fn ints(values: &[u32]) -> Vec<Evaluated> {
    let int = |value: &u32| Evaluated::Integer(I256::from(*value));
    values.iter().map(int).collect()
}

#[test]
fn a_text_is_the_array_its_place_declares() {
    for tail in [
        "f() [Byte; 2]: 'hi'\n",
        "f() [Ascii; 2]: 'hi'\n",
        "f() [Wide; 2]: 'hi'\n",
        "f() [Byte; 2]:\n    text [Byte; 2]: 'hi'\n    text\n",
        "f() [Byte; 2]:\n    text [Byte; 2] := 'hi'\n    text\n",
        "f() [Byte; 2]: ('hi')\n",
        "same(text [Byte; 2]) [Byte; 2]: text\nf() [Byte; 2]: same('hi')\n",
        "same(n in 1 to 9, text [Byte; n]) [Byte; n]: text\nf() [Byte; 2]: same('hi')\n",
    ] {
        assert_eq!(numbers(tail), ints(&[104, 105]), "{tail}");
    }
}

#[test]
fn its_length_is_the_length_of_its_utf8() {
    assert_eq!(numbers("f() [Byte; 2]: 'é'\n"), ints(&[0xC3, 0xA9]));
    assert_eq!(
        refusal("f() [Byte; 3]: 'hi'\n"),
        "'hi' is 2 bytes long, but an array of 3 is expected here"
    );
}

#[test]
fn a_byte_outside_the_element_type_is_refused() {
    assert_eq!(
        check("f() [Ascii; 2]: 'é'\n"),
        check("f() [Ascii; 2]: [195, 169]\n")
    );
    assert!(check("f() [Ascii; 2]: 'é'\n").is_err());
    let detail =
        refusal("#unrestricted\nPoint has\n    x Byte\n    y Byte\n\nf() [Point; 2]: 'hi'\n");
    assert!(detail.contains("a text is an array of numbers"), "{detail}");
}

#[test]
fn an_array_of_text_is_written_and_a_literal_is_not_lent_to_be_written() {
    assert_eq!(
        check("f() Byte:\n    text [Byte; 2]: 'hi'\n    text.[0] :: 72\n    text.[0]\n"),
        Ok(())
    );
    let detail = refusal(
        "set(text mut [Byte; 2]):\n    text.[0] :: 1\n    return\nf():\n    set('hi')\n    return\n",
    );
    assert!(detail.contains("nothing to lend `mut`"), "{detail}");
}

#[test]
fn a_ref_parameter_takes_a_text_whatever_its_number_type() {
    for element in ["Byte", "Ascii", "Wide"] {
        for tail in [
            format!("first(text ref [{element}; 2]) {element}: text.[0]\n"),
            format!("first(n in 1 to 9, text ref [{element}; n]) {element}: text.[0]\n"),
        ] {
            let tail = format!("{tail}f() {element}: first('hi')\n");
            assert_eq!(check(&tail), Ok(()), "{tail}");
        }
    }
}

const CONSTANTS: &str = "\
greeting [Byte; 2] := 'hi'
make() [Byte; 2]: 'hi'
made := make()
";

#[test]
fn a_module_array_is_indexed_by_its_name() {
    for name in ["greeting", "(greeting)", "made"] {
        for tail in [
            format!("f() Byte: {name}.[0]\n"),
            format!("f(n in 0 to 1) Byte: {name}.[n]\n"),
        ] {
            assert_eq!(check(&format!("{CONSTANTS}{tail}")), Ok(()), "{tail}");
        }
        let past = format!("{CONSTANTS}f(n in 0 to 2) Byte: {name}.[n]\n");
        assert_eq!(refusal(&past), "cannot prove the index is within the array");
    }
}

#[test]
fn a_module_array_is_indexed_where_it_is_imported() {
    let library = parser::parse_strict(&format!("{TYPES}{CONSTANTS}")).expect("valid syntax");
    let library = check_module("case.library", &library, &[], Limits::default()).expect("checks");
    let client = "case.library use greeting, Byte\nf(n in 0 to 1) Byte: greeting.[n]\n";
    let client = parser::parse_strict(client).expect("valid syntax");
    let checked = check_module("case.client", &client, &[&library], Limits::default());
    assert!(checked.is_ok(), "{:?}", checked.err());
}

#[test]
fn a_module_array_is_not_written() {
    let write = format!("{CONSTANTS}f() Byte:\n    greeting.[0] :: 1\n    1\n");
    assert!(check(&write).is_err());
}

#[test]
fn an_escape_is_the_character_it_stands_for() {
    assert_eq!(
        numbers("f() [Byte; 6]: 'a\\n\\r\\t\\0\\\\'\n"),
        ints(&[97, 10, 13, 9, 0, 92])
    );
    assert_eq!(numbers("f() [Byte; 2]: \"\\\"\\n\"\n"), ints(&[34, 10]));
    let detail = refusal("f() [Byte; 3]: 'a\\qb'\n");
    assert!(detail.contains("starts no escape"), "{detail}");
    assert!(detail.contains("`\\n`"), "{detail}");
}

#[test]
fn a_later_comparison_knows_what_an_earlier_one_told() {
    let f = |condition: &str| {
        format!(
            "f(n in 0 to 9, text mut [Byte; 4]):\n    when {condition} then\n        text.[0] :: 1\n    return\n"
        )
    };
    assert_eq!(check(&f("n < 4 and text.[n] = 7")), Ok(()));
    assert_eq!(check(&f("n > 3 or text.[n] = 7")), Ok(()));
    assert!(check(&f("text.[n] = 7 and n < 4")).is_err());
    assert!(check(&f("n < 4 or text.[n] = 7")).is_err());
}

#[test]
fn a_branch_knows_only_what_its_condition_tells() {
    let f = |condition: &str, then: &str, other: &str| {
        format!(
            "f(n in 0 to 9, text mut [Byte; 4]):\n    when {condition} then\n        text.[{then}] :: 1\n    else\n        text.[{other}] :: 2\n    return\n"
        )
    };
    assert_eq!(check(&f("n >= 0 and n < 4", "n", "0")), Ok(()));
    assert_eq!(check(&f("n > 3 or n = 0", "0", "n")), Ok(()));
    assert!(check(&f("n > 1 and n < 4", "n", "n")).is_err());
    assert!(check(&f("n < 4 or n = 9", "n", "0")).is_err());
}
