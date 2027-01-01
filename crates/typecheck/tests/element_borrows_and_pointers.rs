//! `ref data.[index]` (a borrow of one element, bounds proved) and the `#unchecked` marker of
//! a method that views memory at an address.
use typecheck::{CheckedSourceFile, Limits, SourceCheckError, check_file};

fn check(text: &str) -> Result<CheckedSourceFile, SourceCheckError> {
    let file = parser::parse_strict(text).expect("strict fixture");
    check_file(&file, Limits::default())
}

fn view(methods: &str) -> String {
    format!(
        "#unrestricted\nLength is in 0 to 4096\n#unrestricted\nAddress is in 0 to 18446744073709551615\nView(element) has\n  len Length\n  data ref [element; len]\n\n{methods}main(): return\n"
    )
}

fn accepts(methods: &str) {
    let source = view(methods);
    assert!(
        check(&source).is_ok(),
        "{methods}: {:?}",
        check(&source).map(|_| ())
    );
}

fn rejects(methods: &str, error: SourceCheckError) {
    assert_eq!(check(&view(methods)).map(|_| ()), Err(error), "{methods}");
}

#[test]
fn an_element_is_borrowed_when_the_index_is_proved_in_range() {
    accepts(
        "  borrow(self ref, index Length where index < self.len) ref element:\n    self.data.[index]\n",
    );
}

#[test]
fn an_element_borrow_without_a_bounds_proof_is_unproved() {
    rejects(
        "  borrow(self ref, index Length) ref element:\n    self.data.[index]\n",
        SourceCheckError::Unproved,
    );
    rejects(
        "  borrow(self ref, index Length where index <= self.len) ref element:\n    self.data.[index]\n",
        SourceCheckError::Unproved,
    );
}

#[test]
fn an_element_of_an_owned_parameter_cannot_be_returned_borrowed() {
    rejects(
        "  take(self, index Length where index < self.len) ref element:\n    self.data.[index]\n",
        SourceCheckError::BorrowEscape,
    );
}

fn accepted_error(methods: &str) -> Option<SourceCheckError> {
    check(&view(methods)).err()
}

// `#unchecked`: a function whose body the checker stops proving says so at its declaration.

const VIEW: &str = "    region := address as ref [Length; 1]\n";

#[test]
fn a_view_of_an_address_in_an_unmarked_method_is_missing_acceptance() {
    assert_eq!(
        accepted_error(&format!(
            "  first(self ref, address Address) Length:\n{VIEW}    return region.[0]\n"
        )),
        Some(SourceCheckError::MissingAcceptance),
    );
}

#[test]
fn a_marked_method_does_not_force_its_callers() {
    accepts(&format!(
        "  #unchecked\n  raw(self ref, address Address) Length:\n{VIEW}    return region.[0]\n  caller(self ref, address Address) Length:\n    return self.raw(address)\n"
    ));
}

#[test]
fn a_fully_checked_method_is_not_marked() {
    for methods in [
        "  #unchecked\n  f(n in 0 to 100) Length: return n as Length\n",
        "  #unchecked\n  f(self ref, address Address) Address: return address\n",
    ] {
        assert_eq!(
            accepted_error(methods),
            Some(SourceCheckError::Malformed),
            "{methods}"
        );
    }
}

#[test]
fn the_marker_is_not_an_expression() {
    for methods in [
        "  f(n in 0 to 100) Length: return #unchecked(n as Length)\n",
        "  first(self ref, address Address) Length:\n    region := #unchecked(address as ref [Length; 1])\n    return region.[0]\n",
        "  #unchecked\n  first(self ref, address Address) Length:\n    region := #unchecked(address as ref [Length; 1])\n    return region.[0]\n",
        "  f(n in 0 to 100) Length: return #unchecked()\n",
        "  f(n in 0 to 100) Length: return #unchecked(n, n)\n",
    ] {
        assert_eq!(
            accepted_error(methods),
            Some(SourceCheckError::Type),
            "{methods}"
        );
    }
}

#[test]
fn checked_casts_stay_unmarked() {
    accepts("  f(n in 0 to 100) Length: return n as Length\n");
}

#[test]
fn the_marker_on_a_field_is_refused() {
    assert_eq!(accepted_error("  extra Length\n"), None);
    assert_eq!(
        accepted_error("  #unchecked\n  extra Length\n"),
        Some(SourceCheckError::Unsupported)
    );
}
