use typecheck::{CheckedSourceModule, Limits, SourceCheckError, check_module_files_diagnostic};

fn check(
    name: &str,
    texts: &[&str],
    dependencies: &[&CheckedSourceModule],
) -> Result<CheckedSourceModule, typecheck::SourceCheckFailure> {
    let files: Vec<_> = texts
        .iter()
        .enumerate()
        .map(|(index, text)| parser::parse_strict_file(text, index as u32).unwrap())
        .collect();
    check_module_files_diagnostic(name, &files, dependencies, &[], Limits::default())
}

#[test]
fn imported_empty_cases_accept_linear_type_arguments() {
    let union = "Slot(element) is .Empty or .Full(element)\n";
    let body = "Payload has number in 0 to 16\nempty() Slot(Payload): .Empty\n";
    check("local", &[&format!("{union}{body}")], &[]).unwrap();
    let library = check("lib", &[union], &[]).unwrap();
    check("app", &[&format!("lib use Slot\n{body}")], &[&library]).unwrap();
}

#[test]
fn constant_and_function_names_conflict_in_both_orders() {
    for text in [
        "same := 1\nsame() in 0 to 9: 2\n",
        "same() in 0 to 9: 2\nsame := 1\n",
    ] {
        assert_eq!(
            check("app", &[text], &[]).unwrap_err().error,
            SourceCheckError::Duplicate
        );
    }
}

#[test]
fn distinct_alias_imports_conflict_in_both_orders() {
    let left = check(
        "left",
        &["#unrestricted\nByte is in 0 to 15\nPointer is [Byte; 2]\n"],
        &[],
    )
    .unwrap();
    let right = check(
        "right",
        &["#unrestricted\nByte is in 0 to 255\nPointer is [Byte; 2]\n"],
        &[],
    )
    .unwrap();
    for text in [
        "left use Pointer\nright use Pointer\n",
        "right use Pointer\nleft use Pointer\n",
    ] {
        assert_eq!(
            check("app", &[text], &[&left, &right]).unwrap_err().error,
            SourceCheckError::Duplicate
        );
    }
}

#[test]
fn repeated_imports_of_constants_and_aliases_are_idempotent() {
    let library = check(
        "lib",
        &["answer := 5\n#unrestricted\nByte is in 0 to 9\nPointer is [Byte; 2]\n"],
        &[],
    )
    .unwrap();
    let first = "lib use answer, Pointer\na(p Pointer) Pointer: p\nx() in 5 to 5: answer\n";
    let second = "lib use answer, Pointer\nb(p Pointer) Pointer: p\ny() in 5 to 5: answer\n";
    check("app", &[first, second], &[&library]).unwrap();
}

#[test]
fn equal_constants_from_different_modules_still_conflict() {
    let left = check("left", &["answer := 5\n"], &[]).unwrap();
    let right = check("right", &["answer := 5\n"], &[]).unwrap();
    assert_eq!(
        check(
            "app",
            &["left use answer\nright use answer\n"],
            &[&left, &right]
        )
        .unwrap_err()
        .error,
        SourceCheckError::Duplicate
    );
}

#[test]
fn dependency_imports_are_visible_only_in_the_importing_file() {
    let library = check("lib", &["five() in 0 to 16: 5\n"], &[]).unwrap();
    let first = "lib use five\na() in 0 to 16: five()\n";
    let second = "b() in 0 to 16: five()\n";
    let failure = check("app", &[first, second], &[&library]).unwrap_err();
    assert_eq!(failure.error, SourceCheckError::UnknownName);
    assert_eq!(failure.file, Some(1));
    check(
        "app",
        &[first, &format!("lib use five\n{second}")],
        &[&library],
    )
    .unwrap();
}

#[test]
fn shared_transitive_imports_retain_each_function_once() {
    let mut modules = Vec::new();
    for index in 0usize..24 {
        let mut source = String::new();
        for previous in index.saturating_sub(2)..index {
            source.push_str(&format!("m{previous} use f{previous}\n"));
        }
        source.push_str(&format!("f{index}(x in 0 to 9) in 0 to 9: x\n"));
        let dependencies: Vec<_> = modules.iter().skip(index.saturating_sub(2)).collect();
        let module = check(&format!("m{index}"), &[&source], &dependencies).unwrap();
        assert!(module.function_home(index).is_some());
        assert!(module.function_home(index + 1).is_none());
        modules.push(module);
    }
}

#[test]
fn independently_checked_modules_with_the_same_name_keep_distinct_functions() {
    let first = check("base", &["f() in 0 to 9: 1\n"], &[]).unwrap();
    let second = check("base", &["f() in 0 to 9: 2\n"], &[]).unwrap();
    let left = check("left", &["base use f\nwest() in 0 to 9: f()\n"], &[&first]).unwrap();
    let right = check(
        "right",
        &["base use f\neast() in 0 to 9: f()\n"],
        &[&second],
    )
    .unwrap();
    let app = check(
        "app",
        &["left use west\nright use east\ntotal() in 3 to 3: west() + east()\n"],
        &[&left, &right],
    )
    .unwrap();
    assert!(app.function_home(4).is_some());
    assert!(app.function_home(5).is_none());
}

#[test]
fn a_shared_function_keeps_its_body_when_also_imported_directly() {
    let base = check("base", &["identity(x in 0 to 8) in 0 to 8: x\nincrement(x in 0 to 8) in 1 to 9: identity(x) + 1\n"], &[]).unwrap();
    let left = check(
        "left",
        &["base use increment\nidentity(x in 0 to 8) in 1 to 9: increment(x)\n"],
        &[&base],
    )
    .unwrap();
    for dependencies in [[&left, &base], [&base, &left]] {
        let app = check(
            "app",
            &["left use identity\nbase use increment\nanswer() in 1 to 9: increment(5)\n"],
            &dependencies,
        )
        .unwrap();
        let body = app.checked().bodies[0].as_ref().unwrap();
        let typecheck::CheckedSourceBodyKind::Integer(value) =
            body.expressions[body.root as usize].kind
        else {
            panic!("the shared callee should still fold");
        };
        assert_eq!(value.to_string(), "6");
    }
}

#[test]
fn forward_call_chains_fit_the_default_budget_in_both_orders() {
    let mut declarations: Vec<_> = (0..200)
        .map(|index| {
            let body = if index == 199 {
                "x".to_owned()
            } else {
                format!("f{:04}(x)", index + 1)
            };
            format!("f{index:04}(x in 0 to 9) in 0 to 9: {body}\n")
        })
        .collect();
    check("app", &[&declarations.concat()], &[]).unwrap();
    declarations.reverse();
    check("app", &[&declarations.concat()], &[]).unwrap();
}
