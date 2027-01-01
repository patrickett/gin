//! Moving a linear value through memory at an address: only through memory that is owned, which a
//! function marked `#unchecked` makes of an address, and never through a view.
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

fn marked(function: &str) -> String {
    format!("#unchecked\n{function}")
}

const PUT: &str = "put(address Address, value Token):\n    place: address as [Token; 1]\n    gone: place.[0]\n    gone.end\n";
const GET: &str = "get(address Address) Token:\n    place: address as [Token; 1]\n";

/// A view says nothing of what its memory holds, so no marker lets a linear value through one.
#[test]
fn a_linear_value_does_not_go_through_a_view() {
    for (kind, binds) in [("ref", " :="), ("mut", ":")] {
        for read in ["region.[0]", "region.[i]"] {
            assert_eq!(
                check(&marked(&format!(
                    "get(address Address, i in 0 to 0) Token:\n    region{binds} address as {kind} [Token; 1]\n    {read}\n"
                ))),
                Err(SourceCheckError::MoveOutOfBorrow),
                "{kind} {read}"
            );
        }
    }
    for (kind, binds, error) in [
        ("ref", " :=", SourceCheckError::Immutable),
        ("mut", ":", SourceCheckError::OverwriteLinear),
    ] {
        assert_eq!(
            check(&marked(&format!(
                "put(address Address, value Token):\n    region{binds} address as {kind} [Token; 1]\n    region.[0] :: value\n    return\n"
            ))),
            Err(error),
            "{kind}"
        );
    }
}

#[test]
fn a_linear_value_is_moved_through_memory_a_marked_function_owns() {
    let put =
        format!("{PUT}    place.[0] :: value\n    back: place.[0]\n    back.end\n    return\n");
    let get = format!("{GET}    place.[0]\n");
    for function in [put, get] {
        assert_eq!(check(&marked(&function)), Ok(()), "{function}");
        assert_eq!(
            check(&function),
            Err(SourceCheckError::MissingAcceptance),
            "{function}"
        );
    }
}

#[test]
fn what_is_at_the_address_is_owned_until_it_is_moved_out() {
    for (function, error) in [
        (format!("{GET}    place.[1]\n"), SourceCheckError::Unproved),
        (
            format!("{PUT}    place.[1] :: value\n    return\n"),
            SourceCheckError::Unproved,
        ),
        (
            format!("{PUT}    place.[0] :: value\n    return\n"),
            SourceCheckError::Unconsumed,
        ),
        (
            format!("{PUT}    place.[0] :: value\n    value.end\n    return\n"),
            SourceCheckError::UseAfterMove,
        ),
        (
            "drop(address Address):\n    place: address as [Token; 1]\n    return\n".to_owned(),
            SourceCheckError::Unconsumed,
        ),
        (
            format!(
                "{GET}    first: place.[0]\n    second: place.[0]\n    first.end\n    second\n"
            ),
            SourceCheckError::UseAfterMove,
        ),
    ] {
        assert_eq!(check(&marked(&function)), Err(error), "{function}");
    }
}

#[test]
fn a_value_that_borrows_is_not_owned_at_an_address() {
    let source = "Lent has\n    at mut Byte\n#unchecked\nget(address Address):\n    place: address as [Lent; 1]\n    return\n";
    assert_eq!(check(source), Err(SourceCheckError::BorrowEscape));
}

#[test]
fn the_expression_marker_is_refused() {
    assert_eq!(
        check(&marked(&format!("{GET}    #unchecked(place.[0])\n"))),
        Err(SourceCheckError::Type)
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
            "get(address Address, tokens ref [Token; 4]) Token:\n{view}    tokens.[0]\n"
        ))),
        Err(SourceCheckError::MoveOutOfBorrow)
    );
}

#[test]
fn a_fully_checked_function_is_not_marked() {
    assert_eq!(
        check(&marked("same(value Byte) Byte: value\n")),
        Err(SourceCheckError::Malformed)
    );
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
        region.[0]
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
        check(&format!("#unchecked\n#unchecked\n{GET}    place.[0]\n")),
        Err(SourceCheckError::Duplicate)
    );
}

const SLOTS: &str = "\
Empty(element) has
    _length Address where _length = #size(element)
    _bytes [Byte; _length]
Full(element) has
    _count in 1 to 1
    _place [element; _count]
Taken(element) has
    value element
    slot Empty(element)
fill(element Type, slot Empty(element), value element) Full(element):
    slot is Empty(length: _length, bytes: _bytes)
    place: bytes as [element; 1]
    place.[0] :: value
    Full(_count: 1, _place: place)
take(element Type, slot Full(element)) Taken(element):
    slot is Full(count: _count, place: _place)
    value: place.[0]
    size: #size(element)
    Taken(value: value, slot: Empty(_length: size, _bytes: place as [Byte; size]))
free(element Type, slot Empty(element)):
    slot is Empty(length: _length, bytes: _bytes)
    return
";

#[test]
fn slots_over_any_element_are_built_without_a_marker() {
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
