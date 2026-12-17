//! A body's locals are found by name, not by searching all of them: a long body with an arm per
//! local checks within the budget a short one leaves room for.
use typecheck::{Limits, check_module};

/// `count` locals, then an arm for each that returns it.
fn arms(count: usize) -> String {
    let mut text = "f(x in 0 to 9) in 0 to 9:\n".to_owned();
    for at in 0..count {
        text += &format!("    a{at}: x\n");
    }
    for at in 0..count {
        text += &format!("    when x > {} then\n        return a{at}\n", at % 9);
    }
    text + "    x\n"
}

#[test]
fn a_body_of_many_locals_and_arms_checks() {
    let source = parser::parse_strict(&arms(256)).expect("valid syntax");
    let checked = check_module("case.arms", &source, &[], Limits::default());
    assert!(checked.is_ok(), "{:?}", checked.err());
}
