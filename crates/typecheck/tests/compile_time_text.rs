//! A text literal is the array of its bytes: a function's result, a record's field and a parameter
//! are declared as arrays or as a view of one, and no type is called text.
use typecheck::{CheckedSourceModule, Limits, SourceCheckError, SourceType, check_module};

const SYMBOL: &str = "\
#unrestricted
Byte is in 0 to 255

Words has
    len in 0 to 255
    data ref [Byte; len]

#unrestricted
Symbol is .Putchar
       or .Labs

Symbol has
    to_string(self) Words: when self is
        .Putchar then Words(len: 7, data: 'putchar')
        .Labs then Words(len: 4, data: 'labs')
";

fn module(text: &str) -> Result<CheckedSourceModule, SourceCheckError> {
    let source = parser::parse_strict(text).expect("valid syntax");
    check_module("case.text", &source, &[], Limits::default())
}

fn rejects(text: &str, expected: SourceCheckError) {
    assert_eq!(module(text).err(), Some(expected), "{text}");
}

fn index(module: &CheckedSourceModule, name: &str) -> usize {
    let functions = &module.checked().functions;
    functions.iter().position(|f| f.name == name).unwrap()
}

#[test]
fn a_function_returns_texts_of_different_lengths_as_a_view() {
    let module = module(SYMBOL).unwrap();
    let at = index(&module, "Symbol.to_string");
    assert!(module.checked().bodies[at].is_some());
}

#[test]
fn a_view_says_how_long_its_text_is() {
    rejects(&SYMBOL.replace("len: 4", "len: 5"), SourceCheckError::Type);
}

#[test]
fn an_inferred_result_is_the_array_a_text_is() {
    let module = module("f(): 'labs'\n").unwrap();
    let result = module.checked().functions[index(&module, "f")].result;
    assert!(matches!(result, SourceType::Array { .. }), "{result:?}");
}

#[test]
fn no_type_is_called_text() {
    assert!(module("Box has\n    value Text\n").is_err());
    assert!(module("f(x Text) in 0 to 1: return 0\n").is_err());
    // A bare name is a type parameter.
    assert!(module("f(x) in 0 to 1: return 0\n").is_ok());
}

#[test]
fn a_text_is_not_a_number() {
    rejects("f() in 0 to 1: return 'a'\n", SourceCheckError::Type);
    let text = format!("{SYMBOL}f() in 0 to 9: return 1 + Symbol.Labs.to_string\n");
    assert!(module(&text).is_err());
}

#[test]
fn the_arms_of_a_match_agree() {
    let mixed = SYMBOL.replace("Words(len: 4, data: 'labs')", "1");
    rejects(&mixed, SourceCheckError::Type);
}

#[test]
fn an_unterminated_or_escaped_literal_is_refused() {
    rejects(
        "f() in 0 to 1:\n    x := 'a\\qb'\n    return 0\n",
        SourceCheckError::Unsupported,
    );
}
