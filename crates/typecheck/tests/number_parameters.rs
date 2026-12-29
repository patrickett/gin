//! A type parameter annotated by an integer domain (`capacity Length`) takes a number known at
//! check time. Instances with different numbers are different types; the number is also a value
//! inside the type's methods and the length of `[element; capacity]`.
use i256::I256;
use typecheck::{
    CheckedSourceBodyKind, CheckedSourceFile, Length, Limits, SourceCheckError, check_file,
};

fn check(text: &str) -> Result<(), SourceCheckError> {
    let source = parser::parse_strict(text).expect("strict source syntax");
    check_file(&source, Limits::default()).map(|_| ())
}

fn checked(text: &str) -> CheckedSourceFile {
    let source = parser::parse_strict(text).expect("strict source syntax");
    check_file(&source, Limits::default()).unwrap()
}

fn function(file: &CheckedSourceFile, name: &str) -> usize {
    file.functions
        .iter()
        .position(|function| function.name == name)
        .unwrap()
}

/// `constant` plus `coefficient` times the first type parameter.
fn of_first(constant: i32, coefficient: i32) -> Length {
    Length {
        constant: I256::from(constant),
        terms: vec![(0, I256::from(coefficient))],
    }
}

const BASE: &str = "\
#unrestricted
Byte is in 0 to 255
#unrestricted
Length is in 0 to 1000
size() in 16 to 16: return 16

Buf(element, capacity Length) has
    len in 0 to 1000

    room(self ref) Length: return capacity
    fits(self ref, n in 0 to 1000 where n <= capacity) Length: return n

";

fn with(tail: &str) -> String {
    format!("{BASE}{tail}\n")
}

#[test]
fn a_number_argument_applies_the_type() {
    check(&with("make() Buf(Byte, 16): Buf(len: 0)")).unwrap();
    check(&with("same(b Buf(Byte, 16)) Buf(Byte, 16): b")).unwrap();
}

#[test]
fn a_constant_is_a_number_argument() {
    check(&with("named(b Buf(Byte, size)) Buf(Byte, 16): b")).unwrap();
    // ... and it is that number, not another.
    assert_eq!(
        check(&with("named(b Buf(Byte, size)) Buf(Byte, 8): b")),
        Err(SourceCheckError::Type)
    );
}

#[test]
fn instances_with_different_numbers_are_different_types() {
    assert_eq!(
        check(&with("wrong(b Buf(Byte, 16)) Buf(Byte, 8): b")),
        Err(SourceCheckError::Type)
    );
    // The element still counts.
    assert_eq!(
        check(&with("wrong(b Buf(Byte, 16)) Buf(Length, 16): b")),
        Err(SourceCheckError::Type)
    );
}

#[test]
fn a_number_outside_the_parameters_range_is_refused() {
    assert_eq!(
        check(&with("big(b Buf(Byte, 2000)) Length: return 0")),
        Err(SourceCheckError::Type)
    );
    assert_eq!(
        check(&with("small(b Buf(Byte, -1)) Length: return 0")),
        Err(SourceCheckError::Type)
    );
    // The ends of the range are inside it.
    check(&with("edge(b ref Buf(Byte, 1000)) Length: return 0")).unwrap();
    check(&with("edge(b ref Buf(Byte, 0)) Length: return 0")).unwrap();
}

#[test]
fn a_number_is_not_a_type_and_a_type_is_not_a_number() {
    assert_eq!(
        check(&with("a(b Buf(Byte, Byte)) Length: return 0")),
        Err(SourceCheckError::Type)
    );
    assert_eq!(
        check(&with("b(b Buf(16, 16)) Length: return 0")),
        Err(SourceCheckError::Type)
    );
    // A number must be given: it has no default.
    assert!(check(&with("c(b Buf(Byte)) Length: return 0")).is_err());
}

#[test]
fn the_number_is_a_value_in_the_types_methods() {
    // It ranges over what its annotation allows, so this is proved ...
    check(&with("")).unwrap();
    // ... and a bound tighter than that range is not.
    let tight = BASE.replace(
        "room(self ref) Length: return capacity",
        "room(self ref) in 0 to 10: return capacity",
    );
    assert_eq!(check(&tight), Err(SourceCheckError::Type));
}

#[test]
fn a_claim_over_the_number_is_checked_where_the_instance_is_known() {
    check(&with("ok(b ref Buf(Byte, 16)) Length: return b.fits(10)")).unwrap();
    check(&with("edge(b ref Buf(Byte, 16)) Length: return b.fits(16)")).unwrap();
    assert_eq!(
        check(&with("over(b ref Buf(Byte, 16)) Length: return b.fits(17)")),
        Err(SourceCheckError::Unproved)
    );
    // The same call on a larger instance is fine.
    check(&with("big(b ref Buf(Byte, 32)) Length: return b.fits(17)")).unwrap();
}

const VIEW: &str = "\
#unrestricted
Byte is in 0 to 255
#unrestricted
Length is in 0 to 1000

View(element, capacity Length) has
    len in 0 to 1000
    storage ref [element; len]

";

#[test]
fn an_array_of_capacity_elements_bounds_a_slice_of_it() {
    // `len <= capacity` is what lets `storage.[0; len]` be proved inside the array.
    check(&format!(
        "{VIEW}    new(storage ref [element; capacity], len in 0 to 1000 where len <= capacity) Self:\n        region ref [element; len] := storage.[0; len]\n        return Self(len: len, storage: region)\n"
    ))
    .unwrap();
}

#[test]
fn without_the_claim_the_slice_is_not_proved() {
    assert_eq!(
        check(&format!(
            "{VIEW}    new(storage ref [element; capacity], len in 0 to 1000) Self:\n        region ref [element; len] := storage.[0; len]\n        return Self(len: len, storage: region)\n"
        )),
        Err(SourceCheckError::Unproved)
    );
    // A claim that is too weak does not prove it either.
    assert_eq!(
        check(&format!(
            "{VIEW}    new(storage ref [element; capacity], len in 0 to 1000 where len <= 1000) Self:\n        region ref [element; len] := storage.[0; len]\n        return Self(len: len, storage: region)\n"
        )),
        Err(SourceCheckError::Unproved)
    );
}

#[test]
fn an_unnamed_number_is_not_a_parameter() {
    assert!(check(&format!(
        "{VIEW}    new(storage ref [element; other], len in 0 to 1000) Self:\n        region ref [element; len] := storage.[0; len]\n        return Self(len: len, storage: region)\n"
    ))
    .is_err());
}

const WINDOW: &str = "\
Win has
    len in 0 to 9

    at(self ref, n in 0 to 9 where n < self.len) in 0 to 8: return n

";

#[test]
fn a_claim_names_a_field_of_a_parameter_by_path() {
    // The body may rely on `n < self.len`, so `n` is at most 8.
    check(&WINDOW.to_string()).unwrap();
    // The caller must prove it.
    check(&format!(
        "{WINDOW}ok(w ref Win) in 0 to 8:\n    when w.len > 0 return w.at(0)\n    return 0\n"
    ))
    .unwrap();
    assert_eq!(
        check(&format!(
            "{WINDOW}bad(w ref Win) in 0 to 8: return w.at(0)\n"
        )),
        Err(SourceCheckError::Unproved)
    );
}

#[test]
fn a_path_claim_needs_a_field_that_exists() {
    let source = WINDOW.replace("n < self.len", "n < self.missing");
    assert!(check(&source).is_err());
}

#[test]
fn the_length_may_be_held_in_a_named_domain() {
    // `len Length`: the array is as long as the number the domain holds.
    let source = "\
#unrestricted
Byte is in 0 to 255
#unrestricted
Length is in 0 to 1000

View(element, capacity Length) has
    len Length
    storage ref [element; len]

    new(storage ref [element; capacity], len Length where len <= capacity) Self:
        region ref [element; len] := storage.[0; len]
        return Self(len: len, storage: region)

    narrow(self ref) View(element, capacity):
        return View(len: self.len, storage: self.storage)
";
    check(source).unwrap();
    // The claim is still what proves the slice.
    assert_eq!(
        check(&source.replace(" where len <= capacity", "")),
        Err(SourceCheckError::Unproved)
    );
}

const FORWARD: &str = "\
#unrestricted
Byte is in 0 to 255
#unrestricted
Length is in 0 to 1000

View(element, capacity Length) has
    len in 0 to 1000
    storage ref [element; len]

    new(storage ref [element; capacity], len in 0 to 1000 where len <= capacity) Self:
        region ref [element; len] := storage.[0; len]
        return Self(len: len, storage: region)

";

#[test]
fn a_callers_abstract_number_proves_the_callees_claim() {
    // The caller claims `n <= capacity`, which is the callee's `len <= capacity` for its own
    // `capacity`.
    check(&format!(
        "{FORWARD}    again(self ref, storage ref [element; capacity], n in 0 to 1000 where n <= capacity) Self:\n        return View.new(storage, n)\n"
    ))
    .unwrap();
    // Without it the claim is not proved.
    assert_eq!(
        check(&format!(
            "{FORWARD}    again(self ref, storage ref [element; capacity], n in 0 to 1000) Self:\n        return View.new(storage, n)\n"
        )),
        Err(SourceCheckError::Unproved)
    );
    // A claim about some other bound is no help.
    assert_eq!(
        check(&format!(
            "{FORWARD}    again(self ref, storage ref [element; capacity], n in 0 to 1000 where n <= 1000) Self:\n        return View.new(storage, n)\n"
        )),
        Err(SourceCheckError::Unproved)
    );
}

#[test]
fn a_free_function_may_take_a_number_parameter() {
    let base = "#unrestricted\nByte is in 0 to 255\n#unrestricted\nLength is in 0 to 1000\n\nfirst(element, capacity Length, storage ref [element; capacity]) Length: return capacity\n\n";
    // Written ...
    check(&format!(
        "{base}use_it(s ref [Byte; 16]) Length: return first(Byte, 16, s)\n"
    ))
    .unwrap();
    // ... or read off the array.
    check(&format!(
        "{base}use_it(s ref [Byte; 16]) Length: return first(s)\n"
    ))
    .unwrap();
    // It is the array's number, not another.
    assert!(
        check(&format!(
            "{base}use_it(s ref [Byte; 16]) Length: return first(Byte, 8, s)\n"
        ))
        .is_err()
    );
}

const PAD: &str = "\
#unrestricted
Byte is in 0 to 255

pad(n in 1 to 255, words [Byte; n]) [Byte; 2 * n + 3]:
    file: [0 as Byte; 2 * n + 3]
    for k in 0 to n - 1 do
        file.[2 * k + 1] :: words.[k]
    file

";

#[test]
fn a_length_may_be_worked_out_from_number_parameters() {
    check(&format!(
        "{PAD}last(n in 1 to 255, words [Byte; n]) in 0 to 255:\n    padded: pad(words)\n    value in domain of Byte: padded.[2 * n + 2]\n    value\n"
    ))
    .unwrap();
    assert_eq!(
        check(&format!(
            "{PAD}past(n in 1 to 255, words [Byte; n]) in 0 to 255:\n    padded: pad(words)\n    value in domain of Byte: padded.[2 * n + 3]\n    value\n"
        )),
        Err(SourceCheckError::Unproved)
    );
}

#[test]
fn a_caller_gives_each_length_its_number() {
    check(&format!(
        "{PAD}use_it(words [Byte; 3]) in 0 to 255:\n    padded: pad(words)\n    value in domain of Byte: padded.[8]\n    value\n"
    ))
    .unwrap();
    assert!(
        check(&format!(
            "{PAD}use_it(words [Byte; 3]) in 0 to 255:\n    padded: pad(words)\n    value in domain of Byte: padded.[9]\n    value\n"
        ))
        .is_err()
    );
}

#[test]
fn one_sum_written_in_any_order_is_one_length() {
    check(
        "#unrestricted\nByte is in 0 to 255\n\njoin(n in 1 to 9, m in 1 to 9) [Byte; n + m + 1]:\n    [0 as Byte; 1 + m + n]\n",
    )
    .unwrap();
}

#[test]
fn a_length_is_a_sum_of_number_parameters_each_times_a_constant() {
    assert_eq!(
        check(
            "#unrestricted\nByte is in 0 to 255\n\ngrid(n in 1 to 9, m in 1 to 9) [Byte; n * m]:\n    [0 as Byte; n * m]\n",
        ),
        Err(SourceCheckError::Unsupported)
    );
    // A call works out lengths from the numbers it gives, not numbers from a length.
    assert_eq!(
        check(
            "#unrestricted\nByte is in 0 to 255\n\nfirst(n in 1 to 9, words ref [Byte; n + 1]) in 0 to 255: n\n",
        ),
        Err(SourceCheckError::Unsupported)
    );
}

const SPELL: &str = "\
#unrestricted
Byte is in 0 to 255

second(n in 2 to 255, name ref [Byte; n]) in 0 to 255:
    value in domain of Byte: name.[1]
    value

scribble(name mut [Byte; 5]):
    name.[0] :: 1 as Byte

";

#[test]
fn a_text_lent_ref_is_an_array_of_its_bytes() {
    check(&format!("{SPELL}use_it() in 0 to 255: second('hello')\n")).unwrap();
    // One byte has no second.
    assert!(check(&format!("{SPELL}use_it() in 0 to 255: second('h')\n")).is_err());
    // Its bytes are read-only.
    assert_eq!(
        check(&format!(
            "{SPELL}use_it() in 0 to 255:\n    scribble('hello')\n    0\n"
        )),
        Err(SourceCheckError::Type)
    );
}

#[test]
fn only_a_literal_is_an_array_of_its_bytes() {
    let registers = "#unrestricted\nX16 is 'x16'\n#unrestricted\nNzcv is 'nzcv'\n#unrestricted\nRegister is X16 or Nzcv\n";
    assert_eq!(
        check(&format!(
            "{SPELL}{registers}use_it(register Register) in 0 to 255: second(register.value)\n"
        )),
        Err(SourceCheckError::Type)
    );
}

#[test]
fn a_free_functions_numbers_lie_in_their_ranges() {
    let base = "#unrestricted\nByte is in 0 to 255\n\nsecond(n in 2 to 9, words ref [Byte; n]) in 0 to 255:\n    value in domain of Byte: words.[1]\n    value\n\n";
    check(&format!(
        "{base}use_it(w ref [Byte; 2]) in 0 to 255: second(w)\n"
    ))
    .unwrap();
    // Read off the array, or written.
    assert_eq!(
        check(&format!(
            "{base}use_it(w ref [Byte; 1]) in 0 to 255: second(w)\n"
        )),
        Err(SourceCheckError::Type)
    );
    assert_eq!(
        check(&format!(
            "{base}use_it(w ref [Byte; 1]) in 0 to 255: second(1, w)\n"
        )),
        Err(SourceCheckError::Type)
    );
    // A caller's own number lies in it when its range does.
    check(&format!(
        "{base}use_it(m in 2 to 9, w ref [Byte; m]) in 0 to 255: second(w)\n"
    ))
    .unwrap();
    assert_eq!(
        check(&format!(
            "{base}use_it(m in 1 to 9, w ref [Byte; m]) in 0 to 255: second(w)\n"
        )),
        Err(SourceCheckError::Type)
    );
}

#[test]
fn a_length_first_written_in_a_branch_is_the_same_length_after_it() {
    let at = |index: &str| {
        format!(
            "#unrestricted\nByte is in 0 to 255\n\nf(n in 1 to 9, w ref [Byte; n]) in 0 to 255:\n    when n > 3\n        a: [0 as Byte; n + 1]\n        a.[n] :: 1 as Byte\n    else\n        big: 200 - n\n        b: [0 as Byte; n + 1]\n        b.[{index}] :: 1 as Byte\n    0\n"
        )
    };
    check(&at("n")).unwrap();
    assert_eq!(check(&at("n + 50")), Err(SourceCheckError::Unproved));
}

#[test]
fn a_signature_holds_only_the_lengths_its_result_is_made_of() {
    let file = checked(&format!(
        "{PAD}last(n in 1 to 255, words [Byte; n]) in 0 to 255:\n    padded: pad(words)\n    value in domain of Byte: padded.[2 * n + 1]\n    value\n"
    ));
    let (pad, last) = (function(&file, "pad"), function(&file, "last"));
    assert_eq!(file.functions[pad].lengths, [of_first(3, 2)]);
    assert!(file.functions[last].lengths.is_empty());
    let body = file.bodies[last].as_ref().unwrap();
    assert_eq!(body.lengths, [of_first(3, 2)]);
    let given: Vec<usize> = body
        .expressions
        .iter()
        .filter_map(|expression| match &expression.kind {
            CheckedSourceBodyKind::Call { type_arguments, .. } => Some(type_arguments.len()),
            _ => None,
        })
        .collect();
    assert_eq!(given, [1]);
}

#[test]
fn an_edit_to_the_body_alone_leaves_the_signature_as_it_was() {
    let calling = checked(&format!(
        "{PAD}last(n in 1 to 255, words [Byte; n]) in 0 to 255:\n    padded: pad(words)\n    value in domain of Byte: padded.[2 * n + 1]\n    value\n"
    ));
    let reading = checked(&format!(
        "{PAD}last(n in 1 to 255, words [Byte; n]) in 0 to 255:\n    value in domain of Byte: words.[n - 1]\n    value\n"
    ));
    let last = |file: &CheckedSourceFile| file.functions[function(file, "last")].clone();
    let (calling, reading) = (last(&calling), last(&reading));
    assert_eq!(calling.lengths, reading.lengths);
    assert_eq!(calling.type_parameters, reading.type_parameters);
    assert_eq!(calling.number_ranges, reading.number_ranges);
}

#[test]
fn a_length_keeps_its_number_in_every_world() {
    let file = checked(
        "#unrestricted\nByte is in 0 to 255\n\nf(n in 1 to 9, w ref [Byte; n]) in 0 to 255:\n    when n > 3\n        a: [0 as Byte; n + 1]\n        a.[n] :: 1 as Byte\n        return 0\n    b: [0 as Byte; n + 30]\n    b.[n + 29] :: 9 as Byte\n    b.[n + 29]\n",
    );
    let body = file.bodies[function(&file, "f")].as_ref().unwrap();
    let mut sizes: Vec<Length> = body
        .expressions
        .iter()
        .filter_map(|expression| match expression.kind {
            CheckedSourceBodyKind::RepeatSized { generic, .. } => {
                Some(body.lengths[generic as usize - 1].clone())
            }
            _ => None,
        })
        .collect();
    sizes.sort();
    assert_eq!(sizes, [of_first(1, 1), of_first(30, 1)]);
}

#[test]
fn a_claim_on_the_length_of_an_array_is_proved_at_the_call_and_known_in_the_body() {
    let base = "#unrestricted\nByte is in 0 to 255\n\
        g(m in 0 to 100, n in 0 to 50 where <= m, b ref [Byte; n], c ref [Byte; m]) in 0 to 255:\n    when n > 0 return c.[n - 1]\n    0\n";
    for (call, proved) in [
        (
            "go(b ref [Byte; 8], c ref [Byte; 9]) in 0 to 255: g(9, 8, b, c)\n",
            true,
        ),
        (
            "go(b ref [Byte; 8], c ref [Byte; 7]) in 0 to 255: g(7, 8, b, c)\n",
            false,
        ),
        (
            "go(x in 0 to 50, z in 0 to 50, b ref [Byte; x], c ref [Byte; z]) in 0 to 255: g(z, x, b, c)\n",
            false,
        ),
        (
            "go(x in 0 to 50, z in 0 to 50, b ref [Byte; x], c ref [Byte; z]) in 0 to 255:\n    when x <= z return g(z, x, b, c)\n    0\n",
            true,
        ),
    ] {
        let file = parser::parse_strict(&format!("{base}{call}")).unwrap();
        let checked = typecheck::check_file(&file, typecheck::Limits::default()).map(|_| ());
        let expected = if proved {
            Ok(())
        } else {
            Err(typecheck::SourceCheckError::Unproved)
        };
        assert_eq!(checked, expected, "{call}");
    }
}

#[test]
fn a_length_claimed_a_multiple_is_shown_to_be_one() {
    let base = "#unrestricted\nByte is in 0 to 255\n\
        f(n in 0 to 64 where n % 4 = 0, b ref [Byte; n]) in 0 to 255: 0\n";
    for (call, proved) in [
        ("g(b ref [Byte; 8]) in 0 to 255: f(8, b)\n", true),
        ("g(b ref [Byte; 7]) in 0 to 255: f(7, b)\n", false),
        (
            "g(m in 0 to 64 where m % 8 = 0, b ref [Byte; m]) in 0 to 255: f(m, b)\n",
            true,
        ),
        (
            "g(m in 0 to 64 where m % 2 = 0, b ref [Byte; m]) in 0 to 255: f(m, b)\n",
            false,
        ),
        (
            "g(m in 0 to 64, b ref [Byte; m]) in 0 to 255: f(m, b)\n",
            false,
        ),
    ] {
        let file = parser::parse_strict(&format!("{base}{call}")).unwrap();
        let checked = typecheck::check_file(&file, typecheck::Limits::default()).map(|_| ());
        let expected = if proved {
            Ok(())
        } else {
            Err(typecheck::SourceCheckError::Unproved)
        };
        assert_eq!(checked, expected, "{call}");
    }
}

#[test]
fn a_remainder_known_to_be_zero_shows_a_multiple() {
    let base = "f(n in 0 to 64 where n % 4 = 0) in 0 to 255: 0\ng(m in 0 to 64) in 0 to 255:\n";
    for (body, proved) in [
        ("    when m % 4 = 0 then f(m) else 1\n", true),
        ("    when m % 8 = 0 then f(m) else 1\n", true),
        ("    when m % 4 < 1 then f(m) else 1\n", true),
        ("    when not m % 4 = 0 return 1\n    f(m)\n", true),
        (
            "    rest: m % 4\n    when rest = 0 then f(m) else 1\n",
            true,
        ),
        ("    when m % 4 = 0 then 1 else f(m)\n", false),
        ("    when m % 2 = 0 then f(m) else 1\n", false),
        ("    when m % 4 = 1 then f(m) else 1\n", false),
        ("    when m > 3 or m % 4 = 0 then f(m) else 1\n", false),
        ("    when m % 4 = 0\n        f(m)\n    f(m)\n", false),
        (
            "    k in 0 to 64: m\n    rest: k % 4\n    k :: 7\n    when rest = 0 then f(k) else 1\n",
            false,
        ),
    ] {
        let file = parser::parse_strict(&format!("{base}{body}")).unwrap();
        let checked = typecheck::check_file(&file, typecheck::Limits::default()).map(|_| ());
        let expected = if proved {
            Ok(())
        } else {
            Err(typecheck::SourceCheckError::Unproved)
        };
        assert_eq!(checked, expected, "{body}");
    }
}
