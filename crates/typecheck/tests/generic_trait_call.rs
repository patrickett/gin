//! A method call on a field whose type is a trait-bounded parameter.
use typecheck::{Limits, SourceCheckError, check_file_diagnostic};

fn html(div_size: &str) -> String {
    format!(
        "\
#unrestricted
Size is in 0 to 65535

Html has
    size(self ref) Size

#unrestricted
Text has Html
    length in 0 to 1000
    size(self ref) Size: self.length

Div(child has Html) has Html
    inner child
    size(self ref) Size: {div_size}
"
    )
}

fn check(text: &str) -> Result<(), SourceCheckError> {
    let file = parser::parse_strict(text).expect("strict fixture");
    check_file_diagnostic(&file, Limits::default())
        .map(|_| ())
        .map_err(|failure| failure.error)
}

#[test]
fn a_method_call_on_a_field_of_a_bounded_parameter_checks() {
    assert_eq!(check(&html("self.inner.size")), Ok(()));
}

#[test]
fn the_sum_over_a_domain_result_is_a_type_error_not_an_unsupported_call() {
    assert_eq!(
        check(&html("11 + self.inner.size")),
        Err(SourceCheckError::Type)
    );
}

#[test]
fn one_size_throughout_with_the_sum_clamped() {
    let text = "\
#unrestricted
Size is in 0 to 65524

Html has
    size(self ref) Size

#unrestricted
Text has Html
    length in 0 to 1000
    size(self ref) Size: self.length

Div(child has Html) has Html
    inner child
    size(self ref) Size:
        reported in domain of Size: self.inner.size
        total in 0 to 65535: 11 + reported
        return when total is in 0 to 65524 then total else 65524
";
    assert_eq!(check(text), Ok(()));
}
