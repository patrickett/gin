use diagnostic::code::SourceCheckCode;
use std::path::Path;

use diagnostic::{Category, Diagnostic, DiagnosticCode, DiagnosticPathExt, Span};

#[test]
fn diagnostic_report_path_is_relative_to_normalized_base() {
    let cwd = std::env::current_dir().unwrap();
    let path = cwd.join("src").join("..").join("src").join("lib.rs");

    assert_eq!(path.diagnostic_report_path(&cwd), "src/lib.rs");
}

#[test]
fn normalize_diagnostic_path_makes_relative_paths_absolute() {
    let normalized = Path::new("src/../src/lib.rs").normalize_diagnostic_path();

    assert!(normalized.is_absolute());
    assert!(normalized.ends_with(Path::new("src/lib.rs")));
}

#[test]
fn builder_basics() {
    let diag = Diagnostic::new(
        SourceCheckCode::TypeMismatch,
        "test message",
        diagnostic::Support::Missing,
    )
    .with_arg("key", "val")
    .with_help("helpful text")
    .at_span(Span::new(5, 10));

    assert_eq!(
        diag.code,
        DiagnosticCode::SourceCheck(SourceCheckCode::TypeMismatch)
    );
    assert_eq!(diag.error_code(), "type-mismatch");
    assert_eq!(diag.code.to_string(), "type-mismatch");
    assert_eq!(diag.message, "test message");
    assert_eq!(diag.arg("key"), Some("val"));
    assert_eq!(diag.help.as_deref(), Some("helpful text"));
    assert_eq!(diag.span, Span::new(5, 10));
}

#[test]
fn with_category_sets_category() {
    let diag = Diagnostic::new(
        SourceCheckCode::TypeMismatch,
        "y",
        diagnostic::Support::Missing,
    )
    .with_category(Category::Warn);
    assert_eq!(diag.category, Category::Warn);
}

#[test]
fn diagnostic_category_names_use_gin_terms() {
    assert_eq!(Category::Flaw.as_str(), "flaw");
    assert_eq!(Category::Warn.as_str(), "warn");
    assert_eq!(Category::Help.as_str(), "help");
}

#[test]
fn diagnostic_codes_have_unique_kebab_case_slugs() {
    let mut slugs = std::collections::HashSet::new();
    for code in DiagnosticCode::all() {
        let slug = code.slug();
        assert!(
            slugs.insert(slug.clone()),
            "duplicate diagnostic code: {slug}"
        );
        assert!(
            slug.split('-').all(|part| {
                !part.is_empty()
                    && part
                        .bytes()
                        .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
            }),
            "invalid diagnostic code: {slug}"
        );
        assert_eq!(code.to_string(), slug);
    }
}

mod category_from_code {
    use super::SourceCheckCode;
    use diagnostic::code::{Code, LexCode};
    use diagnostic::{Category, Diagnostic, DiagnosticCode};

    #[test]
    fn a_code_decides_its_default_category() {
        let warn = Diagnostic::new(
            SourceCheckCode::RedundantTerminal,
            "redundant",
            diagnostic::Support::Missing,
        );
        assert_eq!(warn.category, Category::Warn);
        let flaw = Diagnostic::new(
            SourceCheckCode::TypeMismatch,
            "mismatch",
            diagnostic::Support::Missing,
        );
        assert_eq!(flaw.category, Category::Flaw);
    }

    #[test]
    fn a_producer_may_still_override_the_category() {
        let help = Diagnostic::new(
            SourceCheckCode::RedundantTerminal,
            "redundant",
            diagnostic::Support::Missing,
        )
        .with_category(Category::Help);
        assert_eq!(help.category, Category::Help);
    }

    #[test]
    fn stages_without_a_warning_code_stay_flaws() {
        let lex = Diagnostic::new(
            LexCode::all().next().unwrap(),
            "lex",
            diagnostic::Support::Missing,
        );
        assert_eq!(lex.category, Category::Flaw);
    }

    #[test]
    fn only_the_codes_that_say_so_are_not_flaws() {
        let warnings: Vec<_> = DiagnosticCode::all()
            .filter(|code| code.category() != Category::Flaw)
            .map(DiagnosticCode::slug)
            .collect();
        assert_eq!(
            warnings,
            [
                "redundant-terminal",
                "unreachable-code",
                "hole",
                "unused-value",
                "redundant-return"
            ]
        );
        let _ = SourceCheckCode::RedundantTerminal.name();
    }
}
