//! `lower to upper := domain of T`: the bounds a type declares, as numbers known at compile time.
//! The compiler has no `.min` or `.max` of its own; those are library code (`range_values.rs`).
//! The queries `#size(x)` and `#index_bits(x)` parse but are not defined; `#target` is, and has
//! its own tests (`target_facts.rs`).
use typecheck::{
    CheckedSourceBodyKind, CheckedSourceModule, Limits, SourceCheckError, check_module,
};

fn check(text: &str) -> Result<CheckedSourceModule, SourceCheckError> {
    let source = parser::parse_strict(text).expect("valid syntax");
    check_module("case.bounds", &source, &[], Limits::default())
}

const BYTE: &str = "#unrestricted\nByte is in 0 to 255\n";

#[test]
fn the_declared_bounds_are_numbers() {
    let source = format!(
        "{BYTE}\ntop() in 255 to 255:\n    _lower to upper := domain of Byte\n    return upper\nbottom() in 0 to 0:\n    lower to _upper := domain of Byte\n    return lower\n"
    );
    let checked = check(&source);
    assert!(checked.is_ok(), "{:?}", checked.err());
}

/// They are exact: a result that does not hold the bound is refused.
#[test]
fn a_bound_is_exact() {
    let source = format!(
        "{BYTE}\ntop() in 0 to 254:\n    _lower to upper := domain of Byte\n    return upper\n"
    );
    assert!(check(&source).is_err());
}

#[test]
fn a_bound_takes_part_in_arithmetic_and_folds() {
    let source = format!(
        "{BYTE}\nbelow() in 254 to 254:\n    _lower to upper := domain of Byte\n    return upper - 1\n"
    );
    let module = check(&source).expect("checks");
    let file = module.checked();
    let body = file.bodies[0].as_ref().expect("recorded");
    assert!(
        body.expressions.iter().any(|e| matches!(
            &e.kind,
            CheckedSourceBodyKind::Integer(value) if *value == 254.into()
        )),
        "{:?}",
        body.expressions
    );
}

#[test]
fn a_plain_range_has_bounds_too() {
    let source = "#unrestricted\nSmall is in -3 to 40\n\nhigh() in 40 to 40:\n    _lower to upper := domain of Small\n    return upper\nlow() in -3 to -3:\n    lower to _upper := domain of Small\n    return lower\n";
    let checked = check(source);
    assert!(checked.is_ok(), "{:?}", checked.err());
}

/// The compiler knows no `.min` or `.max` of a domain, nor any `Range` type: they are library code.
#[test]
fn the_compiler_has_no_min_or_max() {
    for member in ["min", "max", "mid"] {
        let source = format!("{BYTE}\nf() in 0 to 255: return (domain of Byte).{member}\n");
        assert!(check(&source).is_err(), "{member}");
    }
}

#[test]
fn a_type_without_a_range_has_no_bounds() {
    let source = "Pair has\n    a in 0 to 9\n\nbad() in 0 to 9:\n    _lower to upper := domain of Pair\n    return upper\n";
    assert!(check(source).is_err());
}

/// The ends are read by taking the range apart, not by a query of their own.
#[test]
fn the_bound_queries_are_gone() {
    for query in ["#lower(Byte)", "#upper(Byte)"] {
        let source = format!("{BYTE}\nf() in 0 to 255: return {query}\n");
        assert!(
            matches!(check(&source), Err(SourceCheckError::Unsupported)),
            "{query}: {:?}",
            check(&source).err()
        );
    }
}

#[test]
fn an_end_is_discarded_with_an_underscore() {
    let source = format!(
        "{BYTE}\ntop() in 255 to 255:\n    _ to upper := domain of Byte\n    return upper\n"
    );
    let checked = check(&source);
    assert!(checked.is_ok(), "{:?}", checked.err());
}

#[test]
fn a_written_range_is_taken_apart_too() {
    let source = "f() in 14 to 14:\n    lower to upper := 5 to 9\n    return lower + upper\n";
    let checked = check(source);
    assert!(checked.is_ok(), "{:?}", checked.err());
}

#[test]
fn compile_time_queries_are_not_defined_yet() {
    for body in ["#size(x)", "#size(x) + 1", "#index_bits(x)"] {
        let source = format!("f(x in 0 to 9) in 0 to 99: return {body}\n");
        assert!(
            matches!(check(&source), Err(SourceCheckError::Unsupported)),
            "{body}"
        );
    }
}
