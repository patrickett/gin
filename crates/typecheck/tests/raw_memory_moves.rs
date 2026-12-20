//! Moving a linear value through memory viewed from an address: the two operations the
//! checker cannot prove, each accepted only in a function marked `#unchecked` and only on such a
//! view.
use typecheck::{Limits, SourceCheckError, check_file};

const PRELUDE: &str = "\
#unrestricted
Address is in 0 to 18446744073709551615
#unrestricted
Byte is in 0 to 255
Token has
    n in 0 to 9
    end(self):
        self is Token(n)
        return
";

fn check(body: &str) -> Result<(), SourceCheckError> {
    let text = format!("{PRELUDE}{body}");
    let file = parser::parse_strict(&text).expect("strict fixture");
    check_file(&file, Limits::default()).map(|_| ())
}

const PUT: &str = "put(address Address, value Token):\n    region: address as mut [Token; 1]\n";
const GET: &str = "get(address Address) Token:\n    region: address as mut [Token; 1]\n";

fn marked(function: &str) -> String {
    format!("#unchecked\n{function}")
}

#[test]
fn a_linear_value_is_written_into_and_read_out_of_a_view_in_a_marked_function() {
    assert_eq!(
        check(&marked(&format!(
            "{PUT}    region.[0] :: value\n    return\n"
        ))),
        Ok(())
    );
    assert_eq!(
        check(&marked(&format!("{GET}    deref region.[0]\n"))),
        Ok(())
    );
}

#[test]
fn in_an_unmarked_function_both_are_refused() {
    assert_eq!(
        check(&format!("{PUT}    region.[0] :: value\n    return\n")),
        Err(SourceCheckError::MissingAcceptance)
    );
    assert_eq!(
        check(&format!("{GET}    deref region.[0]\n")),
        Err(SourceCheckError::MissingAcceptance)
    );
}

#[test]
fn the_expression_marker_is_refused() {
    assert_eq!(
        check(&marked(&format!(
            "{PUT}    region.[0] :: #unchecked(value)\n    return\n"
        ))),
        Err(SourceCheckError::Type)
    );
    assert_eq!(
        check(&marked(&format!("{GET}    #unchecked(deref region.[0])\n"))),
        Err(SourceCheckError::Type)
    );
}

#[test]
fn the_index_is_still_proved_within_the_view() {
    assert_eq!(
        check(&marked(&format!(
            "{PUT}    region.[1] :: value\n    return\n"
        ))),
        Err(SourceCheckError::Unproved)
    );
    assert_eq!(
        check(&marked(&format!("{GET}    deref region.[1]\n"))),
        Err(SourceCheckError::Unproved)
    );
}

#[test]
fn what_is_read_out_is_owed_an_ending_and_what_is_written_is_consumed() {
    assert_eq!(
        check(&marked(
            "get(address Address):\n    region: address as mut [Token; 1]\n    value: deref region.[0]\n    return\n"
        )),
        Err(SourceCheckError::Unconsumed)
    );
    assert_eq!(
        check(&marked(&format!(
            "{PUT}    region.[0] :: value\n    value.end\n    return\n"
        ))),
        Err(SourceCheckError::UseAfterMove)
    );
}

#[test]
fn a_shared_view_is_not_written_through() {
    assert_eq!(
        check(&marked(
            "put(address Address, value Token):\n    region := address as ref [Token; 1]\n    region.[0] :: value\n    return\n"
        )),
        Err(SourceCheckError::Immutable)
    );
}

#[test]
fn a_linear_value_is_not_taken_out_of_a_shared_view() {
    assert_eq!(
        check(&marked(
            "get(address Address) Token:\n    region := address as ref [Token; 1]\n    deref region.[0]\n"
        )),
        Err(SourceCheckError::Immutable)
    );
    assert_eq!(
        check(&marked(
            "get(address Address) Byte:\n    region := address as ref [Byte; 1]\n    deref region.[0]\n"
        )),
        Ok(())
    );
}

#[test]
fn an_ordinary_array_is_never_waived() {
    let view = "    region := address as ref [Byte; 1]\n";
    assert_eq!(
        check(&marked(&format!(
            "put(address Address, tokens mut [Token; 4], value Token):\n{view}    tokens.[0] :: value\n    return\n"
        ))),
        Err(SourceCheckError::OverwriteLinear)
    );
    assert_eq!(
        check(&marked(&format!(
            "get(address Address, tokens ref [Token; 4]) Token:\n{view}    deref tokens.[0]\n"
        ))),
        Err(SourceCheckError::MoveOutOfBorrow)
    );
}

#[test]
fn a_fully_checked_function_may_be_marked() {
    assert_eq!(check(&marked("same(value Byte) Byte: value\n")), Ok(()));
}

#[test]
fn the_marker_before_a_constant_is_refused() {
    assert_eq!(
        check(&marked("limit: 4\n")),
        Err(SourceCheckError::Malformed)
    );
}

#[test]
fn the_marker_goes_on_a_method_and_its_callers_are_not_marked() {
    let cell = "\
Cell has
    address Address
    #unchecked
    first(self ref) Byte:
        region := self.address as ref [Byte; 1]
        deref region.[0]
read(cell ref Cell) Byte: cell.first
";
    assert_eq!(check(cell), Ok(()));
    assert_eq!(
        check(&cell.replace("    #unchecked\n", "")),
        Err(SourceCheckError::MissingAcceptance)
    );
}

#[test]
fn the_marker_is_followed_by_the_function_it_marks() {
    assert_eq!(
        check("#unchecked\nPoint has x in 0 to 9\n"),
        Err(SourceCheckError::Malformed)
    );
    assert_eq!(
        check(&format!(
            "#unchecked\n#unchecked\n{GET}    deref region.[0]\n"
        )),
        Err(SourceCheckError::Duplicate)
    );
}

const SLOTS: &str = "\
Empty(element) has
    #private
    address Address
Full(element) has
    #private
    address Address
Taken(element) has
    value element
    slot Empty(element)
#unchecked
fill(element Type, slot Empty(element), value element) Full(element):
    slot is Empty(address)
    base: address
    region: base as mut [element; 1]
    region.[0] :: value
    Full(address: address)
#unchecked
take(element Type, slot Full(element)) Taken(element):
    slot is Full(address)
    base: address
    region: base as mut [element; 1]
    Taken(value: deref region.[0], slot: Empty(address: address))
free(element Type, slot Empty(element)):
    slot is Empty(address)
    return
";

#[test]
fn slot_tokens_over_any_element_are_built_from_the_two_moves() {
    assert_eq!(check(SLOTS), Ok(()));
    let round = "round(empty Empty(Token), token Token) Token:\n    full: fill(Token, empty, token)\n    take(Token, full) is Taken(value, slot)\n    free(Token, slot)\n    value\n";
    assert_eq!(check(&format!("{SLOTS}{round}")), Ok(()));
}

#[test]
fn a_slot_is_filled_once_taken_once_and_never_forgotten() {
    for (body, error) in [
        (
            "twice(empty Empty(Token), a Token, b Token):\n    first: fill(Token, empty, a)\n    second: fill(Token, empty, b)\n    return\n",
            SourceCheckError::UseAfterMove,
        ),
        (
            "again(full Full(Token)):\n    first: take(Token, full)\n    second: take(Token, full)\n    return\n",
            SourceCheckError::UseAfterMove,
        ),
        (
            "leak(empty Empty(Token), token Token):\n    full: fill(Token, empty, token)\n    return\n",
            SourceCheckError::Unconsumed,
        ),
        (
            "wrong(full Full(Token)):\n    free(Token, full)\n    return\n",
            SourceCheckError::Type,
        ),
    ] {
        assert_eq!(check(&format!("{SLOTS}{body}")), Err(error), "{body}");
    }
}
