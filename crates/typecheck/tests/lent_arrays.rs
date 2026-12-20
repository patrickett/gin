//! An array held in a local or lent as a parameter: its slots are read as often as wanted when
//! the element is free to copy, and the whole array is lent on to another function.
use typecheck::{Limits, SourceCheckError, check_file, check_file_diagnostic};

fn check(text: &str) -> Result<(), SourceCheckError> {
    let file = parser::parse_strict(text).expect("strict fixture");
    check_file(&file, Limits::default()).map(|_| ())
}

const PRELUDE: &str = "\
#unrestricted
Byte is in 0 to 255
Token has
    n in 0 to 9
    end(self):
        self is Token(n)
        return
write(target mut [Byte; 8]):
    target.[0] :: 1
    return
read(source ref [Byte; 8]) Byte: deref source.[0]
";

const DRAIN: &str = "    for item in table do\n        ()\n";

fn local(body: &str) -> String {
    format!("{PRELUDE}f() Byte:\n    table: [0 as Byte; 8]\n{body}")
}

#[test]
fn a_local_array_of_plain_elements_is_written_read_lent_and_ended() {
    for body in [
        "    table.[0] :: 3\n    first: deref table.[0]\n    again: deref table.[0]\n",
        "    table.[0] :: 3\n    first: table.[0]\n    again: table.[0]\n",
        "    for i in 0 to 7 do\n        table.[i] :: 3\n",
        "    seen: read(table)\n",
        "    write(table)\n    seen: read(table)\n",
    ] {
        let source = local(&format!("{body}    return 1\n"));
        assert_eq!(check(&source), Ok(()), "{source}");
    }
}

#[test]
fn a_local_array_of_plain_elements_needs_no_ending_and_is_not_used_after_one() {
    assert_eq!(check(&local("    return 1\n")), Ok(()));
    assert_eq!(
        check(&local("    other: table\n    again: table\n    return 1\n")),
        Err(SourceCheckError::UseAfterMove)
    );
    // An array of linear elements still has each of them ended.
    let tokens = format!("{PRELUDE}f(a Token, b Token) Byte:\n    held: [a, b]\n    return 1\n");
    assert_eq!(check(&tokens), Err(SourceCheckError::Unconsumed));
    assert_eq!(
        check(&local(&format!("{DRAIN}{DRAIN}    return 1\n"))),
        Err(SourceCheckError::UseAfterMove)
    );
    assert_eq!(
        check(&local(&format!(
            "{DRAIN}    table.[0] :: 3\n    return 1\n"
        ))),
        Err(SourceCheckError::UseAfterMove)
    );
    // A view of the array lives to the end of the function, so the array cannot be ended first.
    assert_eq!(
        check(&local(&format!(
            "    view: ref table.[0; 4]\n{DRAIN}    return deref view.[0]\n"
        ))),
        Err(SourceCheckError::BorrowConflict)
    );
}

#[test]
fn a_slot_of_a_borrowed_array_is_read_more_than_once() {
    for passing in ["ref", "mut"] {
        let twice = format!(
            "{PRELUDE}f(source {passing} [Byte; 16]) Byte:\n    first: deref source.[0]\n    again: deref source.[0]\n    return again\n"
        );
        assert_eq!(check(&twice), Ok(()), "{twice}");
    }
    let looped = format!(
        "{PRELUDE}f(target mut [Byte; 16], source ref [Byte; 16]):\n    for i in 0 to 15 do\n        target.[i] :: deref source.[0]\n    return\n"
    );
    assert_eq!(check(&looped), Ok(()));
}

#[test]
fn a_slot_holding_a_linear_element_is_still_taken_once() {
    let twice = format!(
        "{PRELUDE}f(first Token, second Token):\n    pair: [first, second]\n    one: pair.[0]\n    again: pair.[0]\n    return\n"
    );
    assert_eq!(check(&twice), Err(SourceCheckError::UseAfterMove));
}

#[test]
fn an_array_is_lent_to_a_mut_parameter_from_a_local_a_parameter_and_a_field() {
    let passed_on = format!(
        "{PRELUDE}f(table mut [Byte; 8]) Byte:\n    write(table)\n    return read(table)\n"
    );
    assert_eq!(check(&passed_on), Ok(()));
    let field = format!(
        "{PRELUDE}Crate has\n    cells [Byte; 8]\nf(crate mut Crate) Byte:\n    write(crate.cells)\n    return read(crate.cells)\n"
    );
    assert_eq!(check(&field), Ok(()));
    // Shared access is not lent out as exclusive access.
    let shared = format!("{PRELUDE}f(table ref [Byte; 8]):\n    write(table)\n    return\n");
    assert!(check(&shared).is_err(), "{:?}", check(&shared));
}

const PARTS: &str = "\
front(view mut [Byte; 4]):
    view.[1] :: 5
    return
peek(view ref [Byte; 4]) Byte: deref view.[1]
";

fn part(header: &str, body: &str) -> Result<(), SourceCheckError> {
    check(&format!("{PRELUDE}{PARTS}{header}:\n{body}    return 1\n"))
}

#[test]
fn a_view_goes_where_a_fixed_length_array_is_expected_when_its_length_is_proved() {
    let fixed = "f(table mut [Byte; 8]) Byte";
    for body in [
        "    front(table.[4; 4])\n",
        "    seen: peek(table.[0; 4])\n",
        "    front(table.[0; 4])\n    seen: deref table.[1]\n",
    ] {
        assert_eq!(part(fixed, body), Ok(()), "{body}");
    }
    let counted = "f(table mut [Byte; 8], n in 0 to 8) Byte";
    let guarded = "    when n = 4 then front(table.[0; n])\n";
    assert_eq!(part(counted, guarded), Ok(()));
}

#[test]
fn a_view_of_another_or_an_unknown_length_is_not_that_array() {
    let fixed = "f(table mut [Byte; 8]) Byte";
    for body in ["    front(table.[0; 5])\n", "    front(table.[0; 3])\n"] {
        assert_eq!(part(fixed, body), Err(SourceCheckError::Type), "{body}");
    }
    let counted = "f(table mut [Byte; 8], n in 0 to 8) Byte";
    assert_eq!(
        part(counted, "    front(table.[0; n])\n"),
        Err(SourceCheckError::Type)
    );
}

#[test]
fn a_view_of_a_ref_parameter_is_not_lent_mut() {
    assert_eq!(
        part("f(table ref [Byte; 8]) Byte", "    front(table.[0; 4])\n"),
        Err(SourceCheckError::BorrowConflict)
    );
}

#[test]
fn a_borrow_written_as_an_argument_is_refused_since_the_parameter_decides_the_loan() {
    for header in ["f(table mut [Byte; 8]) Byte", "f(table ref [Byte; 8]) Byte"] {
        for (body, written) in [
            ("    write(mut table)\n", "table"),
            ("    write(ref table)\n", "table"),
            ("    seen: read(ref table)\n", "table"),
            ("    seen: read(mut table)\n", "table"),
            ("    front(mut table.[0; 4])\n", "table.[0; 4]"),
            ("    seen: peek(ref table.[0; 4])\n", "table.[0; 4]"),
        ] {
            let text = format!("{PRELUDE}{PARTS}{header}:\n{body}    return 1\n");
            let file = parser::parse_strict(&text).expect("strict fixture");
            let failure = check_file_diagnostic(&file, Limits::default()).expect_err(&text);
            assert_eq!(failure.error, SourceCheckError::Type, "{text}");
            let detail = failure.detail.unwrap_or_default();
            assert!(
                detail.contains(&format!("write `{written}`")),
                "{text}: {detail}"
            );
        }
    }
}

const ELEMENTS: &str = "\
set(cell mut Byte):
    cell :: 31
    return
keep(cell mut Byte):
    return
look(cell ref Byte) Byte: deref cell
swap(a mut Byte, b mut Byte):
    return
two(a mut [Byte; 4], b mut [Byte; 4]):
    return
";

fn element(header: &str, body: &str) -> Result<(), SourceCheckError> {
    check(&format!("{PRELUDE}{ELEMENTS}{header}:\n{body}"))
}

#[test]
fn an_element_lent_to_a_mut_parameter_is_no_longer_known_to_hold_what_it_held() {
    let lent = "    values: [2 as Byte, 30 as Byte]\n    set(values.[1])\n    deref values.[1]\n";
    assert_eq!(element("f() in 0 to 30", lent), Err(SourceCheckError::Type));
    assert_eq!(element("f() in 0 to 255", lent), Ok(()));
    let kept = "    values: [2 as Byte, 30 as Byte]\n    keep(values.[1])\n    deref values.[1]\n";
    assert_eq!(element("f() in 0 to 30", kept), Ok(()));
    let parameter = "    set(values.[n % 2])\n    deref values.[1]\n";
    assert_eq!(
        element("f(values mut [Byte; 2], n in 0 to 9) Byte", parameter),
        Ok(())
    );
}

#[test]
fn an_element_is_lent_mut_only_from_an_array_that_may_be_written() {
    assert_eq!(
        element(
            "f(values ref [Byte; 2]) Byte",
            "    set(values.[1])\n    1\n"
        ),
        Err(SourceCheckError::BorrowConflict)
    );
    assert_eq!(
        element(
            "f() Byte",
            "    values := [2 as Byte, 30 as Byte]\n    set(values.[1])\n    1\n"
        ),
        Err(SourceCheckError::Immutable)
    );
    assert_eq!(
        element("f(values ref [Byte; 2]) Byte", "    look(values.[1])\n"),
        Ok(())
    );
    let tokens = format!(
        "{PRELUDE}bump(token mut Token):\n    return\nf(a Token, b Token):\n    held: [a, b]\n    bump(held.[0])\n    held.[0].end()\n    held.[1].end()\n"
    );
    assert_eq!(check(&tokens), Err(SourceCheckError::Unsupported));
}

#[test]
fn one_call_lends_two_parts_of_an_array_only_when_they_are_written_apart() {
    let header = "f(t mut [Byte; 8]) Byte";
    for body in [
        "    swap(t.[1], t.[2])\n    1\n",
        "    two(t.[0; 4], t.[4; 4])\n    1\n",
    ] {
        assert_eq!(element(header, body), Ok(()), "{body}");
    }
    for body in [
        "    swap(t.[1], t.[1])\n    1\n",
        "    swap(t.[1], t.[n])\n    1\n",
        "    two(t.[0; 4], t.[3; 4])\n    1\n",
        "    two(t.[0; 4], t.[0; 4])\n    1\n",
    ] {
        let header = "f(t mut [Byte; 8], n in 0 to 7) Byte";
        assert_eq!(
            element(header, body),
            Err(SourceCheckError::BorrowConflict),
            "{body}"
        );
    }
}

#[test]
fn an_array_of_plain_elements_taken_out_of_a_record_needs_no_ending() {
    let bag = |body: &str| {
        check(&format!(
            "{PRELUDE}Bag has\n    storage [Byte; 8]\n    release(self):\n{body}        return\n"
        ))
    };
    assert_eq!(bag("        self is Bag(storage)\n"), Ok(()));
    assert_eq!(bag("        self is Bag(_)\n"), Ok(()));
    // The record itself is still linear, and an array of linear elements is still owed.
    assert_eq!(bag(""), Err(SourceCheckError::Unconsumed));
    let tokens = format!(
        "{PRELUDE}Pair has\n    held [Token; 2]\n    release(self):\n        self is Pair(_)\n        return\n"
    );
    assert_eq!(check(&tokens), Err(SourceCheckError::Unconsumed));
    // An array passed to an owner is moved there, not copied.
    let twice = format!(
        "{PRELUDE}take(t [Byte; 8]):\n    return\nf():\n    table: [0 as Byte; 8]\n    take(table)\n    take(table)\n    return\n"
    );
    assert_eq!(check(&twice), Err(SourceCheckError::UseAfterMove));
}
