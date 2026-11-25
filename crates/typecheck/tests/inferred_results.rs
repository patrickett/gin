//! A function that writes no result (a trait's default body, a constant) takes the type of the
//! value it returns. Each path through it may return a different one: the result is their
//! join, not whichever path the checker happened to explore first.
use i256::I256;
use typecheck::{CheckedSourceFile, Limits, SourceCheckError, SourceType, check_file};

fn check(text: &str) -> Result<CheckedSourceFile, SourceCheckError> {
    let source = parser::parse_strict(text).expect("strict source syntax");
    check_file(&source, Limits::default())
}

fn default_body(returned: &str) -> String {
    format!(
        "Pick has
    #infix('+')
    add(self, rhs Self):
        a in domain of Self: self
        b in domain of Self: rhs
        return {returned}

#unrestricted
U8 is in 0 to 255
U8 has Pick
"
    )
}

fn result_of(checked: &CheckedSourceFile, name: &str) -> SourceType {
    checked
        .functions
        .iter()
        .find(|function| function.name == name)
        .unwrap_or_else(|| panic!("no function {name}"))
        .result
}

fn interval(lower: i64, upper: i64) -> SourceType {
    SourceType::Integer {
        lower: I256::from(lower),
        upper: I256::from(upper),
    }
}

#[test]
fn a_default_body_whose_paths_return_different_numbers_returns_their_hull() {
    let body = default_body("when a > b then 1 else 0");
    let checked = check(&body).unwrap();
    assert_eq!(result_of(&checked, "U8.add"), interval(0, 1));
    check(&format!("{body}t(a U8, b U8) in 0 to 1: return a + b\n")).unwrap();
    // Negative control: one path's result alone is too narrow for a caller.
    assert_eq!(
        check(&format!("{body}t(a U8, b U8) in 1 to 1: return a + b\n")).err(),
        Some(SourceCheckError::Type)
    );
}

#[test]
fn the_hull_spans_the_gap_between_the_paths() {
    let body = default_body("when a + b is in domain of Self then 9 else 5");
    let checked = check(&body).unwrap();
    assert_eq!(result_of(&checked, "U8.add"), interval(5, 9));
    check(&format!("{body}t(a U8, b U8) in 5 to 9: return a + b\n")).unwrap();
    assert_eq!(
        check(&format!("{body}t(a U8, b U8) in 6 to 9: return a + b\n")).err(),
        Some(SourceCheckError::Type)
    );
}

#[test]
fn a_path_returning_a_value_and_one_returning_a_literal_join() {
    let body = default_body("when a > b then a else 0");
    let checked = check(&body).unwrap();
    assert_eq!(result_of(&checked, "U8.add"), interval(0, 255));
}

#[test]
fn paths_returning_different_variants_need_the_result_written() {
    let source = "#unrestricted
Tag is .Yes or .No

Pick has
    pick(self, rhs Self):
        a in domain of Self: self
        b in domain of Self: rhs
        return when a > b then Tag.Yes else Tag.No

#unrestricted
U8 is in 0 to 255
U8 has Pick
";
    assert_eq!(check(source).err(), Some(SourceCheckError::Type));
    let written = source.replace("pick(self, rhs Self):", "pick(self, rhs Self) Tag:");
    check(&written).unwrap();
}
