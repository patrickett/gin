use package::check_recovering;
use parser::{ParseLimits, ParseOptions};
use typecheck::{Limits, SourceCheckError, check_module_files_diagnostic};

fn deeply_grouped_file() -> ast::SourceFile {
    let source = format!(
        "good() in 0 to 9: {}1{}\n",
        "(".repeat(130),
        ")".repeat(130)
    );
    assert!(parser::parse_strict(&source).is_err());
    let parsed = parser::parse_file(
        &source,
        0,
        ParseOptions {
            limits: ParseLimits {
                parentheses_max: 192,
                ..ParseLimits::default()
            },
            ..ParseOptions::default()
        },
    )
    .unwrap();
    assert!(!parsed.has_errors());
    parsed.file
}

#[test]
fn recovery_checks_the_supplied_ast_without_reapplying_default_parser_limits() {
    let files = vec![deeply_grouped_file()];
    let direct = check_module_files_diagnostic("app", &files, &[], &[], Limits::default()).unwrap();
    for removals_max in [0, 32] {
        let recovery = check_recovering(
            "app",
            &files,
            &[],
            &[],
            Limits::default(),
            removals_max,
            &[],
        );
        assert!(recovery.failures.is_empty());
        assert!(recovery.removed.is_empty());
        assert_eq!(recovery.checked.unwrap().checked(), direct.checked());
    }
}

#[test]
fn recovering_one_file_preserves_other_files_parsed_with_custom_limits() {
    let bad = parser::parse_strict_file("bad() in 0 to 9: missing\n", 1).unwrap();
    let files = vec![deeply_grouped_file(), bad];
    let recovery = check_recovering("app", &files, &[], &[], Limits::default(), 1, &[]);
    assert_eq!(recovery.failures.len(), 1);
    assert_eq!(recovery.failures[0].file, Some(1));
    assert_eq!(
        recovery.failures[0].failure.error,
        SourceCheckError::UnknownName
    );
    assert_eq!(recovery.removed[0].name, "bad");
    assert!(recovery.checked.is_some());
}
