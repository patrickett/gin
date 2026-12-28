//! `address as ref [item; n]` in a function marked `#unchecked`: the one trusted step from an
//! origin to an array.
//! The view borrows the place the address is read from, so nothing that changes or ends that place
//! can run while the view lives.
use typecheck::{CheckedSourceFile, Limits, SourceCheckError, check_file, check_module_files};

fn check(text: &str) -> Result<CheckedSourceFile, SourceCheckError> {
    let file = parser::parse_strict(text).expect("strict fixture");
    check_file(&file, Limits::default())
}

const PRELUDE: &str = "\
#unrestricted
Byte is in 0 to 255
#unrestricted
Address is in 0 to 18446744073709551615
Win has
    len in 0 to 100
    data ref [Byte; len]
    at(self ref, index in 0 to 100 where index < self.len) Byte:
        return self.data.[index]
WinMut has
    len in 0 to 100
    data mut [Byte; len]
    put(self mut, index in 0 to 100 where index < self.len, value Byte):
        self.data.[index] :: value
        return
";

fn holder(methods: &str) -> String {
    format!(
        "{PRELUDE}Holder has\n    _base Address\n    _count in 0 to 100\n    length(self ref) in 0 to 100: return self._count\n    grow(self mut where self._count < 100) where self._count :: self._count + 1:\n        self._count :: self._count + 1\n        return\n    end(self):\n        self is Holder(base: _base, count: _count)\n        return\n{methods}"
    )
}

const PEEK: &str = "    #unchecked\n    peek(self ref) data Win where data.len = self.length:\n        region := self._base as ref [Byte; self._count]\n        return Win(len: self._count, data: region)\n    #unchecked\n    poke(self mut) data WinMut where data.len = self.length:\n        region: self._base as mut [Byte; self._count]\n        return WinMut(len: self._count, data: region)\n";

fn client(body: &str) -> String {
    format!(
        "{}use_it(h mut Holder where h.length > 0):\n{body}",
        holder(PEEK)
    )
}

#[test]
fn a_view_of_an_origin_is_accepted_and_indexed_with_the_ordinary_bound() {
    let source = client("    v: h.peek\n    b: v.at(0)\n    return\n");
    assert!(check(&source).is_ok(), "{:?}", check(&source));
}

#[test]
fn the_cast_needs_its_marker() {
    let unmarked = holder(&PEEK.replace("    #unchecked\n", ""));
    assert_eq!(check(&unmarked), Err(SourceCheckError::MissingAcceptance));
}

#[test]
fn a_number_or_a_linear_origin_is_not_an_address() {
    let plain = holder(&PEEK.replace("_base Address", "_base in 0 to 1000"));
    let plain = plain.replace(
        "Holder has\n    _base Address",
        "Holder has\n    _base in 0 to 1000",
    );
    assert_eq!(check(&plain), Err(SourceCheckError::Type));
}

// A view lends the memory behind its address, not the place the address is read from: a `ref`
// receiver's field, or a copy of it in any local, is viewed `mut`, and a caller that holds the
// owner `ref` may take such a view, which keeps the owner from changing while it lives.
#[test]
fn a_mut_view_is_made_from_an_address_read_from_any_place() {
    let shared = holder(&PEEK.replace("poke(self mut)", "poke(self ref)"));
    assert!(check(&shared).is_ok(), "{:?}", check(&shared));
    let held =
        format!("{shared}use_it(h ref Holder where h.length > 0):\n    w: h.poke\n    return\n");
    assert!(check(&held).is_ok(), "{:?}", check(&held));
    let grown = format!(
        "{shared}use_it(h mut Holder where h.length > 0 and h.length < 100):\n    w: h.poke\n    h.grow\n    k: w.len\n    return\n"
    );
    assert_eq!(check(&grown), Err(SourceCheckError::BorrowConflict));
    let unread = grown.replace("    k: w.len\n", "");
    assert!(check(&unread).is_ok(), "{:?}", check(&unread));
    for body in [
        "        at := self._base\n        bytes: at as mut [Byte; 1]\n",
        "        at: self._base\n        bytes: at as mut [Byte; 1]\n",
        "        bytes: self._base as mut [Byte; 1]\n",
    ] {
        let source = holder(&format!(
            "    #unchecked\n    store(self ref, value Byte):\n{body}        bytes.[0] :: value\n"
        ));
        assert!(check(&source).is_ok(), "{body}: {:?}", check(&source));
    }
}

// What a `ref` receiver holds is still never lent `mut`: only the memory behind it is written.
#[test]
fn a_ref_receivers_address_is_never_lent_mut() {
    for (body, error) in [
        (
            "        bump(self._base)\n",
            SourceCheckError::BorrowConflict,
        ),
        (
            "        at mut Address: self._base\n",
            SourceCheckError::BorrowConflict,
        ),
        (
            "        self._base :: self._base\n",
            SourceCheckError::Immutable,
        ),
    ] {
        let source = format!(
            "{}bump(at mut Address): return\n",
            holder(&format!(
                "    #unchecked\n    store(self ref):\n{body}        return\n"
            ))
        );
        assert_eq!(check(&source), Err(error), "{body}");
    }
}

#[test]
fn the_view_cannot_outlive_a_change_to_its_owner() {
    let grown = client("    v: h.peek\n    h.grow\n    b: v.at(0)\n    return\n");
    assert_eq!(check(&grown), Err(SourceCheckError::BorrowConflict));
    // Control: with the view finished (in a callee) before the change, it is fine.
    let after = format!(
        "{}first(h ref Holder where h.length > 0):\n    v: h.peek\n    b: v.at(0)\n    return\nuse_it(h mut Holder where h.length > 0 and h.length < 100):\n    first(h)\n    h.grow\n    return\n",
        holder(PEEK)
    );
    assert!(check(&after).is_ok(), "{:?}", check(&after));
}

#[test]
fn a_mut_view_cannot_start_while_a_view_lives() {
    let both = client("    v: h.peek\n    w: h.poke\n    b: v.at(0)\n    return\n");
    assert_eq!(check(&both), Err(SourceCheckError::BorrowConflict));
}

#[test]
fn the_owner_cannot_end_while_a_view_lives() {
    let ended = format!(
        "{}use_it(h Holder where h.length > 0):\n    v: h.peek\n    h.end\n    b: v.at(0)\n    return\n",
        holder(PEEK)
    );
    assert!(check(&ended).is_err(), "{:?}", check(&ended));
}

#[test]
fn a_write_through_a_ref_view_is_refused_and_through_a_mut_view_is_not() {
    let through_ref = format!(
        "{}use_it(h mut Holder where h.length > 0):\n    v: h.peek\n    v.data.[0] :: 1\n    return\n",
        holder(PEEK)
    );
    assert!(check(&through_ref).is_err(), "{:?}", check(&through_ref));
    let started = client("    w: h.poke\n    return\n");
    assert!(check(&started).is_ok(), "{:?}", check(&started));
}

const CELLS: &str = "\
#unrestricted
Cell is in 0 to 9
#unrestricted
Address is in 0 to 18446744073709551615
";

fn views(header: &str, body: &str) -> Result<CheckedSourceFile, SourceCheckError> {
    check(&format!("{CELLS}#unchecked\n{header}:\n{body}    return\n"))
}

#[test]
fn two_views_of_one_address_are_held_together_only_when_both_read() {
    let one = "both(address Address)";
    let read = "    a: first.[0]\n    b: second.[0]\n";
    for (first, second) in [(": ", ": "), (": ", " := "), (" := ", ": ")] {
        let kind = |operator: &str| if operator == ": " { "mut" } else { "ref" };
        let body = format!(
            "    first{first}address as {} [Cell; 1]\n    second{second}address as {} [Cell; 1]\n",
            kind(first),
            kind(second)
        );
        let held = format!("{body}{read}");
        assert_eq!(
            views(one, &held).err(),
            Some(SourceCheckError::BorrowConflict),
            "{held}"
        );
        assert!(views(one, &body).is_ok(), "{body}: {:?}", views(one, &body));
    }
    let shared = format!(
        "    first := address as ref [Cell; 1]\n    second := address as ref [Cell; 1]\n{read}"
    );
    assert!(views(one, &shared).is_ok(), "{:?}", views(one, &shared));
}

#[test]
fn two_views_are_held_together_when_they_are_proved_apart() {
    let made = "    first: low as mut [Cell; 4]\n    second: high as mut [Cell; 4]\n";
    let body = &format!("{made}    first.[0] :: 1\n    second.[0] :: 2\n");
    let unknown = views("both(low Address, high Address)", body);
    assert_eq!(unknown.err(), Some(SourceCheckError::BorrowConflict));
    let unread = views("both(low Address, high Address)", made);
    assert!(unread.is_ok(), "{unread:?}");
    for claim in ["low + 4 <= high", "high + 4 <= low"] {
        let header = format!("both(low Address, high Address where {claim})");
        assert!(views(&header, body).is_ok(), "{claim}");
    }
    // One element short of apart.
    let header = "both(low Address, high Address where low + 3 <= high)";
    assert_eq!(
        views(header, body).err(),
        Some(SourceCheckError::BorrowConflict)
    );
}

#[test]
fn a_when_test_proves_two_views_apart_for_the_code_it_guards() {
    let guarded = |test: &str| {
        format!(
            "{CELLS}#unchecked\nboth(low Address, high Address) in 0 to 1:\n    when {test}\n        first: low as mut [Cell; 4]\n        second: high as mut [Cell; 4]\n        first.[0] :: 1\n        second.[0] :: 2\n        return 1\n    0\n"
        )
    };
    for test in ["low + 4 <= high", "high + 4 <= low"] {
        assert!(check(&guarded(test)).is_ok(), "{test}");
    }
    assert_eq!(
        check(&guarded("low + 3 <= high")).err(),
        Some(SourceCheckError::BorrowConflict)
    );
    // The test proves nothing for the code after it.
    let after = format!(
        "{CELLS}#unchecked\nboth(low Address, high Address) in 0 to 1:\n    when low + 4 <= high return 1\n    first: low as mut [Cell; 4]\n    second: high as mut [Cell; 4]\n    first.[0] :: 1\n    0\n"
    );
    assert_eq!(check(&after).err(), Some(SourceCheckError::BorrowConflict));
    let unread = after.replace("    first.[0] :: 1\n", "");
    assert!(check(&unread).is_ok(), "{:?}", check(&unread));
}

#[test]
fn an_address_worked_out_from_another_is_proved_apart_through_the_arithmetic() {
    let header = "both(low Address where low <= 1000, count in 0 to 100)";
    let after = "    high Address: low + count\n    first: low as mut [Cell; count]\n    second: high as mut [Cell; 4]\n    when count > 0\n        first.[0] :: 1\n";
    assert!(views(header, after).is_ok(), "{:?}", views(header, after));
    let inside = after.replace("[Cell; count]", "[Cell; count + 1]");
    assert_eq!(
        views(header, &inside).err(),
        Some(SourceCheckError::BorrowConflict)
    );
    let unread = inside.replace("    when count > 0\n        first.[0] :: 1\n", "");
    assert!(
        views(header, &unread).is_ok(),
        "{:?}",
        views(header, &unread)
    );
    // Elements wider than a byte: the view is as long as the count times the element's size.
    let wide = "#unrestricted\nPair is in 0 to 65535\n";
    let scaled = "    high Address: low + count * 2\n    first: low as mut [Pair; count]\n    second: high as mut [Pair; 4]\n    when count > 0\n        first.[0] :: 1\n    return\n";
    let source = format!("{CELLS}{wide}#unchecked\n{header}:\n{scaled}");
    assert!(check(&source).is_ok(), "{:?}", check(&source));
    let short = source.replace("count * 2", "count");
    assert_eq!(check(&short).err(), Some(SourceCheckError::BorrowConflict));
    let unread = short.replace("    when count > 0\n        first.[0] :: 1\n", "");
    assert!(check(&unread).is_ok(), "{:?}", check(&unread));
}

#[test]
fn one_slot_of_a_view_is_read_more_than_once_and_what_was_written_is_not_assumed() {
    let twice = format!(
        "{CELLS}#unchecked\ntwice(address Address) in 0 to 1:\n    view: address as mut [Cell; 1]\n    before: deref view.[0]\n    after: deref view.[0]\n    when before = after then 1 else 0\n"
    );
    assert!(check(&twice).is_ok(), "{:?}", check(&twice));
    let assumed = format!(
        "{CELLS}#unchecked\nassumed(address Address) Cell and = 1:\n    view: address as mut [Cell; 1]\n    view.[0] :: 1\n    deref view.[0]\n"
    );
    assert_eq!(check(&assumed), Err(SourceCheckError::Unproved));
}

#[test]
fn an_unchecked_marker_with_no_function_after_it_in_its_file_is_refused() {
    let files = |texts: &[&str]| {
        let files: Vec<_> = texts
            .iter()
            .enumerate()
            .map(|(index, text)| parser::parse_strict_file(text, index as u32).unwrap())
            .collect();
        check_module_files("app", &files, &[], Limits::default()).map(|_| ())
    };
    let poke = |marker: &str| {
        format!(
            "{CELLS}{marker}poke(address Address):\n    view: address as mut [Cell; 1]\n    view.[0] :: 1\n    return\n"
        )
    };
    // The marker ending the first file does not mark the second file's function.
    assert_eq!(
        files(&["five() in 0 to 9: 5\n#unchecked\n", &poke("")]),
        Err(SourceCheckError::Malformed)
    );
    assert_eq!(
        files(&["five() in 0 to 9: 5\n#unchecked\n"]),
        Err(SourceCheckError::Malformed)
    );
    assert!(files(&["five() in 0 to 9: 5\n", &poke("#unchecked\n")]).is_ok());
}

#[test]
fn running_out_of_budget_while_proving_two_views_apart_is_reported_as_the_budget() {
    let source = format!(
        "{CELLS}#unchecked\nboth(low Address, high Address where low + 4 <= high):\n    first: low as mut [Cell; 4]\n    second: high as mut [Cell; 4]\n    return\n"
    );
    let file = parser::parse_strict(&source).expect("strict fixture");
    let mut work = 1;
    loop {
        let limits = Limits {
            work_max: work,
            ..Limits::default()
        };
        match check_file(&file, limits) {
            Ok(_) => break,
            Err(error) => assert_eq!(error, SourceCheckError::Budget, "at {work}"),
        }
        work += 1;
        assert!(work < 100_000, "never accepted");
    }
}

const HELD: &str = "\
#unrestricted
Address is in 0 to 18446744073709551615
#unrestricted
Byte is in 0 to 255
Tag has
View has
    n Address
    b mut [Byte; n]
Kept has
    n Address
    b mut [Byte; n]
    _tag Tag
#unchecked
keep(at Address, n Address) Kept:
    b: at as mut [Byte; n]
    Kept(n: n, b: b, _tag: Tag)
#unchecked
view(at Address, n Address) View:
    b: at as mut [Byte; n]
    View(n: n, b: b)
";

fn held(body: &str) -> Result<(), SourceCheckError> {
    let file = parser::parse_strict(&format!("{HELD}{body}")).unwrap();
    typecheck::check_file(&file, typecheck::Limits::default()).map(|_| ())
}

#[test]
fn a_view_of_an_address_given_by_value_leaves_the_function_that_made_it() {
    for body in [
        "drop(v View): return\n",
        "set(at Address) Kept:\n    k: keep(at, 8)\n    k.b.[7] :: 1\n    k\n",
    ] {
        assert_eq!(held(body), Ok(()), "{body}");
    }
}

#[test]
fn a_record_that_holds_a_view_and_a_linear_field_is_not_dropped() {
    assert_eq!(
        held("drop(k Kept): return\n"),
        Err(SourceCheckError::Unconsumed)
    );
}

#[test]
fn a_view_does_not_outlive_what_it_may_belong_to() {
    for body in [
        "#unchecked\npeek(k mut Kept, at ref Address) View:\n    here: at\n    b: here as mut [Byte; 4]\n    View(n: 4, b: b)\n",
        "#unchecked\nlocal(at Address) View:\n    x [Byte; 4]: [0; 4]\n    View(n: 4, b: x.[0; 4])\n",
        "#unchecked\nstore(at Address, v mut View):\n    b: at as mut [Byte; 4]\n    v :: View(n: 4, b: b)\n    return\n",
    ] {
        assert_eq!(held(body), Err(SourceCheckError::BorrowEscape), "{body}");
    }
}
