use typecheck::{Limits, SourceCheckError, check_module_files_diagnostic};

const SIBLING: &str = "five() in 0 to 16: 5\n";

fn check(texts: &[&str]) -> Result<(), typecheck::SourceCheckFailure> {
    let files: Vec<_> = texts
        .iter()
        .enumerate()
        .map(|(index, text)| parser::parse_strict_file(text, index as u32).expect(text))
        .collect();
    check_module_files_diagnostic("app", &files, &[], Limits::default()).map(|_| ())
}

fn missing_import(text: &str) {
    let failure = check(&[SIBLING, text]).expect_err("five needs an import");
    assert_eq!(failure.error, SourceCheckError::UnknownName);
    assert_eq!(failure.file, Some(1));
    assert!(failure.detail.unwrap().contains("use five"));
    check(&[SIBLING, &format!("use five\n{text}")]).unwrap();
}

#[test]
fn dotted_cases_do_not_refer_to_sibling_types() {
    let sibling = "#unrestricted\nCollision is in 0 to 9\n#unrestricted\nEmpty is in 0 to 9\n";
    let cases = "#unrestricted\nChoice is .Collision or .Empty\nf() Choice: .Collision\n";
    for files in [[sibling, cases], [cases, sibling]] {
        check(&files).unwrap();
    }
}

#[test]
fn dotted_payload_types_still_require_imports() {
    let sibling = "#unrestricted\nCollision is in 0 to 9\n";
    let cases = "#unrestricted\nChoice is .Value(Collision) or .Empty\n";
    let failure = check(&[sibling, cases]).unwrap_err();
    assert_eq!(failure.error, SourceCheckError::UnknownName);
    assert!(failure.detail.unwrap().contains("use Collision"));
    check(&[sibling, &format!("use Collision\n{cases}")]).unwrap();
}

#[test]
fn a_later_local_does_not_hide_an_earlier_sibling_call() {
    missing_import(
        "again() in 0 to 16:\n    result in 0 to 16: five()\n    five in 0 to 16: 0\n    result\n",
    );
}

#[test]
fn a_local_does_not_hide_a_sibling_in_its_own_initializer() {
    missing_import("again() in 0 to 16:\n    five in 0 to 16: five()\n    five\n");
}

#[test]
fn an_earlier_local_shadows_a_sibling_in_the_same_block() {
    check(&[
        SIBLING,
        "again() in 0 to 16:\n    five in 0 to 16: 7\n    five\n",
    ])
    .unwrap();
}

#[test]
fn a_local_in_a_returning_branch_does_not_hide_a_sibling_afterward() {
    missing_import(concat!(
        "again(n in 0 to 1) in 0 to 16:\n",
        "    when n = 0 then\n",
        "        five in 0 to 16: 7\n",
        "        return five\n",
        "    return five()\n",
    ));
}

#[test]
fn a_loop_binder_does_not_hide_a_sibling_after_the_loop() {
    missing_import("again() in 0 to 16:\n    for five in 0 to 1 do\n        ()\n    five()\n");
}

#[test]
fn a_pattern_binder_does_not_hide_a_sibling_in_another_arm() {
    missing_import(concat!(
        "#unrestricted\n",
        "Small is in 0 to 16\n",
        "#unrestricted\n",
        "Choice is .Value(Small) or .Empty\n",
        "\n",
        "again(value Choice) in 0 to 16:\n",
        "    when value is\n",
        "        .Value(five) then five\n",
        "        .Empty then five()\n",
    ));
}

#[test]
fn an_unknown_current_import_is_rejected_even_with_one_file() {
    let text = "use Missing\nf() in 0 to 9: 1\n";
    for files in [vec![text], vec![text, ""]] {
        let failure = check(&files).unwrap_err();
        assert_eq!(failure.error, SourceCheckError::UnknownName);
        assert_eq!(failure.file, Some(0));
    }
}

#[test]
fn a_parameter_of_one_method_does_not_hide_a_sibling_in_another_method() {
    missing_import(
        "Trait has\n    one(five in 0 to 16) in 0 to 16: five\n    two() in 0 to 16: five()\n",
    );
}
