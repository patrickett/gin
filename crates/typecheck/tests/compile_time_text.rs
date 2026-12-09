//! Text that exists only at compile time: `Symbol.Putchar.to_string` folds to `'putchar'`.
//!
//! There is no name for the type of text, so nothing can be annotated, passed or stored as
//! text. A string literal is a text value, a function may return one (its result is
//! inferred, being unspellable).
use typecheck::{
    CheckedSourceBodyKind, CheckedSourceModule, Limits, SourceCheckError, SourceType, check_module,
};

const SYMBOL: &str = "\
#unrestricted
Symbol is .Putchar
       or .Labs

Symbol has
    to_string(self): when self is
        .Putchar then 'putchar'
        .Labs then 'labs'
";

fn module(text: &str) -> Result<CheckedSourceModule, SourceCheckError> {
    let source = parser::parse_strict(text).expect("valid syntax");
    check_module("case.text", &source, &[], Limits::default())
}

fn rejects(text: &str, expected: SourceCheckError) {
    assert_eq!(module(text).err(), Some(expected), "{text}");
}

#[test]
fn a_method_returns_text_and_its_result_is_inferred() {
    let module = module(SYMBOL).unwrap();
    let file = module.checked();
    let method = file
        .functions
        .iter()
        .find(|f| f.name == "Symbol.to_string")
        .unwrap();
    assert_eq!(method.result, SourceType::Text);
}

/// `Text` names compile-time text: a record may hold it, as a compile-time-only record. A bare
/// unannotated parameter is still a type parameter, not text.
#[test]
fn text_is_nameable_as_a_type() {
    assert!(module("Box has\n    value Text\n").is_ok());
    assert!(module("f(x Text) in 0 to 1: return 0\n").is_ok());
    assert!(module("Box has\n    value Other\n").is_err());
    // A bare name is a type parameter, not text.
    assert!(module("f(x) in 0 to 1: return 0\n").is_ok());
}

#[test]
fn text_is_not_a_number() {
    rejects("f() in 0 to 1: return 'a'\n", SourceCheckError::Type);
    let text = format!("{SYMBOL}f() in 0 to 9: return 1 + Symbol.Labs.to_string\n");
    rejects(&text, SourceCheckError::Type);
}

#[test]
fn the_arms_of_a_match_agree_on_text() {
    let mixed = "\
#unrestricted
Symbol is .Putchar or .Labs

Symbol has
    to_string(self): when self is
        .Putchar then 'putchar'
        .Labs then 1
";
    rejects(mixed, SourceCheckError::Type);
}

/// A function that returns text is never run: it has no machine form.
#[test]
fn a_text_function_has_a_recorded_body_and_a_text_result() {
    let module = module(SYMBOL).unwrap();
    let file = module.checked();
    let index = file
        .functions
        .iter()
        .position(|f| f.name == "Symbol.to_string")
        .unwrap();
    let body = file.bodies[index].as_ref().expect("a recorded body");
    assert!(
        body.expressions
            .iter()
            .any(|expr| matches!(&expr.kind, CheckedSourceBodyKind::Text(text) if text == "labs"))
    );
}

#[test]
fn an_unterminated_or_escaped_literal_is_refused() {
    rejects(
        "f() in 0 to 1:\n    x := 'a\\nb'\n    return 0\n",
        SourceCheckError::Unsupported,
    );
}
