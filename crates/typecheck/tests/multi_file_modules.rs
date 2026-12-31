//! Folder modules: several source files checked as one module with exact file attribution.
#[path = "support/said.rs"]
mod said;
use ast::SourceFile;
use said::said;
use typecheck::{Limits, SourceCheckError, check_module_files, check_module_files_diagnostic};

const CALLEE: &str = "five() in 0 to 16: return 5\n";
const CALLER: &str = "app.callee use five\n\nagain() in 0 to 16: return five()\n";

fn files(texts: &[&str]) -> Vec<SourceFile> {
    texts
        .iter()
        .enumerate()
        .map(|(index, text)| {
            let name = match *text {
                CALLEE => "callee".to_owned(),
                FAILURE => "failure".to_owned(),
                _ => format!("file{index}"),
            };
            SourceFile {
                name: Some(name),
                ..parser::parse_strict_file(text, index as u32).expect("strict multi-file fixture")
            }
        })
        .collect()
}

#[test]
fn files_share_one_module_in_any_order() {
    for order in [[CALLEE, CALLER], [CALLER, CALLEE]] {
        let module = check_module_files("app", &files(&order), &[], Limits::default())
            .expect("a call may reach a callee it imports from another file");
        let names: Vec<_> = module
            .checked()
            .functions
            .iter()
            .map(|function| function.name.as_str())
            .collect();
        assert_eq!(names.len(), 2, "{order:?}");
        assert!(
            names.contains(&"five") && names.contains(&"again"),
            "{names:?}"
        );
    }
}

#[test]
fn bodies_stay_aligned_with_functions_across_files() {
    let module = check_module_files("app", &files(&[CALLEE, CALLER]), &[], Limits::default())
        .expect("two-file module checks");
    let checked = module.checked();
    assert_eq!(checked.functions.len(), checked.bodies.len());
}

#[test]
fn duplicate_names_across_files_are_rejected_and_attributed_to_the_later_file() {
    let failure = check_module_files_diagnostic(
        "app",
        &files(&[CALLEE, "five() in 0 to 16: return 6\n"]),
        &[],
        &[],
        Limits::default(),
    )
    .expect_err("one namespace cannot declare five twice");
    assert_eq!(failure.error, SourceCheckError::Duplicate);
    assert_eq!(failure.file, Some(1));
    assert!(failure.span.is_some());
}

#[test]
fn unknown_names_are_attributed_to_the_file_that_wrote_them() {
    let failure = check_module_files_diagnostic(
        "app",
        &files(&[CALLEE, CALLER, "broken() in 0 to 16: return missing()\n"]),
        &[],
        &[],
        Limits::default(),
    )
    .expect_err("missing is declared nowhere");
    assert_eq!(failure.file, Some(2));
}

#[test]
fn a_single_file_module_matches_the_one_file_entry_point() {
    let single = parser::parse_strict("five() in 0 to 16: return 5\n").expect("strict fixture");
    let one =
        typecheck::check_module("app", &single, &[], Limits::default()).expect("one-file module");
    let many = check_module_files("app", &[single], &[], Limits::default())
        .expect("same module through the multi-file entry");
    assert_eq!(one.checked(), many.checked());
}

#[test]
fn an_empty_file_list_is_malformed() {
    assert_eq!(
        check_module_files("app", &[], &[], Limits::default()).unwrap_err(),
        SourceCheckError::Malformed
    );
}

#[test]
fn a_file_parsed_for_another_slot_is_rejected_rather_than_misread() {
    // Both files carry file-0 ids, so the second would resolve against the first.
    let mixed = vec![
        parser::parse_strict(CALLEE).unwrap(),
        parser::parse_strict(CALLER).unwrap(),
    ];
    assert_eq!(
        check_module_files("app", &mixed, &[], Limits::default()).unwrap_err(),
        SourceCheckError::Malformed
    );
}

const FAILURE: &str = "#unrestricted\nFailure is .Overflow or .DivideByZero\n";
const UNIMPORTED: &str = "#unrestricted\nOutcome is .Done or .Flaw(Failure)\n";
const IMPORTED: &str =
    "app.failure use Failure\n\n#unrestricted\nOutcome is .Done or .Flaw(Failure)\n";

#[test]
fn a_type_from_a_sibling_file_must_be_imported_by_name() {
    let failure = check_module_files_diagnostic(
        "app",
        &files(&[FAILURE, UNIMPORTED]),
        &[],
        &[],
        Limits::default(),
    )
    .expect_err("Failure is declared in another file and never imported");
    assert_eq!(failure.error, SourceCheckError::UnknownName);
    assert_eq!(failure.file, Some(1));
    assert!(failure.span.is_some());
    let detail = said(&failure)
        .help
        .expect("the failure says what to import");
    assert!(detail.contains("app.failure use Failure"), "{detail}");
}

#[test]
fn a_type_imported_from_a_sibling_file_resolves() {
    for order in [[FAILURE, IMPORTED], [IMPORTED, FAILURE]] {
        check_module_files("app", &files(&order), &[], Limits::default())
            .expect("`app.failure use Failure` brings the sibling's type into this file");
    }
}

#[test]
fn a_sibling_import_must_name_something_a_sibling_declares() {
    let failure = check_module_files_diagnostic(
        "app",
        &files(&[
            FAILURE,
            "app.failure use Missing\n\nfive() in 0 to 16: return 5\n",
        ]),
        &[],
        &[],
        Limits::default(),
    )
    .expect_err("no file declares Missing");
    assert_eq!(failure.error, SourceCheckError::UnknownName);
    assert_eq!(failure.file, Some(1));
}

#[test]
fn a_function_from_a_sibling_file_must_be_imported_by_name() {
    let failure = check_module_files_diagnostic(
        "app",
        &files(&[CALLEE, "again() in 0 to 16: return five()\n"]),
        &[],
        &[],
        Limits::default(),
    )
    .expect_err("five is declared in another file and never imported");
    assert_eq!(failure.error, SourceCheckError::UnknownName);
    assert_eq!(failure.file, Some(1));
    let detail = said(&failure)
        .help
        .expect("the failure says what to import");
    assert!(detail.contains("app.callee use five"), "{detail}");
}

#[test]
fn a_local_named_like_a_sibling_function_needs_no_import() {
    check_module_files(
        "app",
        &files(&[
            CALLEE,
            "twice(five in 0 to 8) in 0 to 16: return five + five\n",
        ]),
        &[],
        Limits::default(),
    )
    .expect("the parameter five is not the sibling's function five");
}

#[test]
fn a_module_path_reads_the_same_however_it_is_spaced() {
    let library = parser::parse_strict("seven() in 0 to 9: return 7\n").unwrap();
    let library = check_module_files("core.lib", &[library], &[], Limits::default()).unwrap();
    for path in [
        "core.lib.seven()",
        "core.lib .seven()",
        "core. lib.seven()",
        "core.lib\n    .seven()",
    ] {
        let client = parser::parse_strict(&format!("f() in 0 to 9: return {path}\n")).unwrap();
        check_module_files("app", &[client], &[&library], Limits::default())
            .unwrap_or_else(|error| panic!("{path:?}: {error:?}"));
    }
}
