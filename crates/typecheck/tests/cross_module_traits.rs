//! A trait of another module: a capsule keeps its exported traits' declarations, and an
//! importer that names one gets it as its own, so `Type has Trait` works as in the defining
//! module. A trait the importer does not name is still unknown.
use typecheck::{CheckedSourceModule, InfixOperator, Limits, SourceCheckError, check_module};

fn check(
    name: &str,
    text: &str,
    dependencies: &[&CheckedSourceModule],
) -> Result<CheckedSourceModule, SourceCheckError> {
    let source = parser::parse_strict(text).expect("valid syntax");
    check_module(name, &source, dependencies, Limits::default())
}

const OPS: &str = "\
Closes has
    close(self)

Numeric has
    #infix('+')
    add(self, rhs Self):
        a in domain of Self: self
        b in domain of Self: rhs
        return a + b

Add(result) has
    #infix('+')
    add(self, rhs Self) result

Width has
    width(self) in 0 to 9: return 4
";

fn ops() -> CheckedSourceModule {
    check("lib.ops", OPS, &[]).unwrap()
}

fn function<'a>(
    module: &'a CheckedSourceModule,
    name: &str,
) -> &'a typecheck::CheckedSourceFunction {
    module
        .checked()
        .functions
        .iter()
        .find(|f| f.name == name)
        .unwrap_or_else(|| panic!("no function {name}"))
}

#[test]
fn a_trait_of_another_module_can_be_provided() {
    let client =
        "lib.ops use Closes\nCount is in 0 to 9\nCount has Closes\n    close(self): return\n";
    let checked = check("app", client, &[&ops()]).unwrap();
    assert!(
        checked
            .checked()
            .functions
            .iter()
            .any(|f| f.name == "Count.close")
    );
}

#[test]
fn a_required_method_must_be_written() {
    let client = "lib.ops use Closes\nCount is in 0 to 9\nCount has Closes\n";
    assert_eq!(
        check("app", client, &[&ops()]).err(),
        Some(SourceCheckError::MissingBody)
    );
}

#[test]
fn a_default_body_is_used_and_its_result_inferred_per_provider() {
    let client = "lib.ops use Numeric\nCount is in 0 to 9\nCount has Numeric\nWide is in 0 to 99\nWide has Numeric\n";
    let checked = check("app", client, &[&ops()]).unwrap();
    assert!(function(&checked, "Count.add").infix == Some(InfixOperator::Add));
    assert!(function(&checked, "Wide.add").infix == Some(InfixOperator::Add));
}

#[test]
fn an_infix_operator_of_an_imported_trait_is_usable() {
    let client = "lib.ops use Numeric\nCount is in 0 to 9\nCount has Numeric\ntotal(a Count, b Count) in 0 to 18: return a + b\n";
    check("app", client, &[&ops()]).unwrap();
    let narrow = client.replace("0 to 18", "0 to 17");
    assert!(check("app", &narrow, &[&ops()]).is_err());
}

#[test]
fn an_imported_default_checks_addition_against_each_providers_range() {
    let ops = check(
        "core.ops",
        include_str!("../../../core/ops/arithmetic.gin"),
        &[],
    )
    .unwrap();
    let client = "\
core.ops use Add
#unrestricted
Small is in 0 to 9
Small has Add
#unrestricted
Signed is in -10 to 10
Signed has Add
";
    let checked = check("app", client, &[&ops]).unwrap();
    for name in ["Small.add", "Signed.add"] {
        assert_eq!(function(&checked, name).infix, Some(InfixOperator::Add));
    }
    assert_ne!(
        function(&checked, "Small.add").result,
        function(&checked, "Signed.add").result
    );
    assert_eq!(
        checked
            .checked()
            .aggregates
            .iter()
            .filter(|aggregate| aggregate.name.ends_with(".Overflow"))
            .count(),
        1,
        "both providers must use the shared failure case"
    );

    let unchecked = include_str!("../../../core/ops/arithmetic.gin").replace(
        "when sum is in domain of Self\n            then sum as Self\n            else ArithmeticFailure.Overflow",
        "sum as Self",
    );
    let ops = check("core.ops", &unchecked, &[]).unwrap();
    assert_eq!(
        check("app", client, &[&ops]).err(),
        Some(SourceCheckError::Unproved)
    );
}

#[test]
fn a_parameterized_imported_trait_takes_its_arguments() {
    // The result of `add` is the trait's argument, `Wide`: left off, it is supplied.
    let client = "lib.ops use Add\nCount is in 0 to 9\n#unrestricted\nWide is in 0 to 18\nCount has Add(Wide)\n    add(self, rhs Self):\n        a in domain of Self: self\n        b in domain of Self: rhs\n        return (a + b) as Wide\n";
    let checked = check("app", client, &[&ops()]).unwrap();
    assert_eq!(
        function(&checked, "Count.add").infix,
        Some(InfixOperator::Add)
    );
    let wrong = "lib.ops use Add\nCount is in 0 to 9\nCount has Add\n    add(self, rhs Self) in 0 to 18: return 0\n";
    assert_eq!(
        check("app", wrong, &[&ops()]).err(),
        Some(SourceCheckError::Type)
    );
}

#[test]
fn a_bound_may_name_an_imported_trait() {
    let client = "lib.ops use Width\nMine is in 0 to 9\nMine has Width\nBox(element has Width) has\n    item element\nhold(x Mine) Box(Mine): return Box(item: x)\n";
    check("app", client, &[&ops()]).unwrap();
    let bad = client.replace("Mine has Width\n", "");
    assert!(check("app", &bad, &[&ops()]).is_err());
}

#[test]
fn a_trait_the_importer_did_not_name_is_unknown() {
    let client = "lib.ops use Closes\nCount is in 0 to 9\nCount has Numeric\n";
    assert_eq!(
        check("app", client, &[&ops()]).err(),
        Some(SourceCheckError::UnknownName)
    );
    let none = "Count is in 0 to 9\nCount has Closes\n    close(self): return\n";
    assert_eq!(
        check("app", none, &[&ops()]).err(),
        Some(SourceCheckError::UnknownName)
    );
}

#[test]
fn an_unknown_member_of_the_module_is_still_unknown() {
    let client = "lib.ops use Missing\n";
    assert_eq!(
        check("app", client, &[&ops()]).err(),
        Some(SourceCheckError::UnknownName)
    );
}

#[test]
fn a_local_name_clashing_with_an_imported_trait_is_a_duplicate() {
    let client = "lib.ops use Closes\nCloses has\n    close(self)\n";
    assert_eq!(
        check("app", client, &[&ops()]).err(),
        Some(SourceCheckError::Duplicate)
    );
}

#[test]
fn the_importer_does_not_reexport_the_trait() {
    let middle = check(
        "mid",
        "lib.ops use Closes\nCount is in 0 to 9\nCount has Closes\n    close(self): return\n",
        &[&ops()],
    )
    .unwrap();
    let top = "mid use Closes\n";
    assert_eq!(
        check("app", top, &[&middle]).err(),
        Some(SourceCheckError::UnknownName)
    );
}

#[test]
fn an_imported_traits_range_bounds_the_providers() {
    let provider = |range: &str| {
        let client = format!(
            "lib.ops use Width\n#unrestricted\nCount is in 0 to 9\nCount has Width\n    width(self) {range}: 4\n"
        );
        check("app", &client, &[&ops()]).map(|_| ())
    };
    provider("in 0 to 9").unwrap();
    provider("in 4 to 4").unwrap();
    assert_eq!(provider("in 0 to 100"), Err(SourceCheckError::Type));
}
