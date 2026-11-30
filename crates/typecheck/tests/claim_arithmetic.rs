//! Claims may add, subtract and multiply parameters and ask the size of a type:
//! `count * #size(element) <= limit`. At a concrete type the size is a known number and the claim
//! is proved or refused; for a type parameter it is only some number from 1 up, so a claim that
//! depends on it must be restated by the caller.
use typecheck::{Limits, SourceCheckError, check_file};

fn check(text: &str) -> Result<(), SourceCheckError> {
    let source = parser::parse_strict(text).expect("strict source syntax");
    check_file(&source, Limits::default()).map(|_| ())
}

const CELL: &str = "\
#unrestricted
Byte is in 0 to 255
#unrestricted
Wide is in 0 to 4294967295
limit := 1000

Cell(element) has
    count in 0 to 1000 where count * #size(element) <= limit

    release(self):
        Cell(count) := self
        return

";

fn with(tail: &str) -> String {
    format!("{CELL}{tail}\n")
}

#[test]
fn a_size_claim_is_proved_at_a_concrete_type() {
    check(&with("ok() Cell(Byte): return Cell(count: 900)")).unwrap();
    check(&with("fine() Cell(Wide): return Cell(count: 250)")).unwrap();
}

#[test]
fn a_size_claim_that_fails_at_the_type_is_refused() {
    // Four bytes each: 900 of them are 3600.
    assert_eq!(
        check(&with("bad() Cell(Wide): return Cell(count: 900)")),
        Err(SourceCheckError::Unproved)
    );
}

#[test]
fn for_a_type_parameter_the_claim_must_be_restated() {
    // The size of `element` is some number from 1 up: 10 of them may exceed the limit.
    assert_eq!(
        check(&with("make(element) Cell(element): return Cell(count: 10)")),
        Err(SourceCheckError::Unproved)
    );
}

#[test]
fn arithmetic_over_parameters_is_checked_at_a_call() {
    let text = "limit := 100\nspace(a in 0 to 100, b in 0 to 100 where a + b <= limit) in 0 to 100: return a\n\nuse_it() in 0 to 100: return space(30, 70)\n";
    check(text).unwrap();
    let wrong = "limit := 100\nspace(a in 0 to 100, b in 0 to 100 where a + b <= limit) in 0 to 100: return a\n\nuse_it() in 0 to 100: return space(30, 71)\n";
    assert_eq!(check(wrong), Err(SourceCheckError::Unproved));
}

#[test]
fn a_difference_and_a_product_of_constants_are_numbers() {
    check("cap := 1024\nf(n in 0 to 2000 where n <= cap - 4) in 0 to 1020: return n\n").unwrap();
    check("f(n in 0 to 2000 where n <= 8 * 100) in 0 to 800: return n\n").unwrap();
}

#[test]
fn where_begins_the_claim_of_a_field_and_of_a_parameter() {
    let text = "limit := 100\nSpan has\n    start in 0 to 100\n    length in 0 to 100 where start + length <= limit\n\nspan(start in 0 to 100, length in 0 to 100 where start + length <= limit) Span: Span(start: start, length: length)\n\nfine() Span: span(30, 70)\n";
    check(text).unwrap();
    let wrong = text.replace("span(30, 70)", "span(30, 71)");
    assert_eq!(check(&wrong), Err(SourceCheckError::Unproved));
    let direct = text.replace("span(30, 70)", "Span(start: 30, length: 71)");
    assert_eq!(check(&direct), Err(SourceCheckError::Unproved));
}

#[test]
fn where_after_a_result_is_still_the_contract_of_the_function() {
    check("f(v in 8 to 16 where v >= 9) out in 0 to 16 where out >= 9:\n  return v\n").unwrap();
    assert_eq!(
        check("f(v in 8 to 16) out in 0 to 16 where out >= 9:\n  return v\n"),
        Err(SourceCheckError::Unproved)
    );
}

const SPAN: &str = "\
#unrestricted
Address is in 0 to 18446744073709551615
top := 18446744073709551615

Span has
    start Address
    length Address where start + length <= top

";

#[test]
fn a_guard_on_a_sum_of_two_variables_proves_a_claim_on_that_sum() {
    let guarded = format!(
        "{SPAN}make(start Address, length Address) Span:\n    when start + length <= top then return Span(start: start, length: length)\n    return Span(start: 0, length: 0)\n"
    );
    check(&guarded).unwrap();
    let value = format!(
        "{SPAN}make(start Address, length Address) Span: when start + length <= top then Span(start: start, length: length) else Span(start: 0, length: 0)\n"
    );
    check(&value).unwrap();
    let call = format!(
        "{SPAN}build(start Address, length Address where start + length <= top) Span: Span(start: start, length: length)\nmake(start Address, length Address) Span:\n    when start + length <= top then return build(start, length)\n    return build(0, 0)\n"
    );
    check(&call).unwrap();
    // The guard must be the claim: a weaker one proves nothing.
    let weaker = guarded.replace("when start + length <= top", "when start <= top");
    assert_eq!(check(&weaker), Err(SourceCheckError::Unproved));
}

const BOUNDED: &str = "\
Bounded has
    #inline
    max() Self:
        _lower to upper := domain of Self
        upper as Self

#unrestricted
Address is in 0 to 1000
Address has Bounded

Span has
    start Address
    length Address where start + length <= Address.max

span(start Address, length Address where start + length <= Address.max) Span: Span(start: start, length: length)

";

#[test]
fn a_claim_may_name_the_end_of_a_types_range() {
    check(&format!("{BOUNDED}fine() Span: span(400, 600)\n")).unwrap();
    assert_eq!(
        check(&format!("{BOUNDED}wrong() Span: span(400, 601)\n")),
        Err(SourceCheckError::Unproved)
    );
    assert_eq!(
        check(&format!(
            "{BOUNDED}wrong() Span: Span(start: 400, length: 601)\n"
        )),
        Err(SourceCheckError::Unproved)
    );
    // A name that is neither a parameter nor a type is still unknown.
    assert_eq!(
        check("f(n in 0 to 9 where n <= missing.max) in 0 to 9: return n\n"),
        Err(SourceCheckError::UnknownName)
    );
}

#[test]
fn a_claim_on_a_result_of_a_named_type_is_proved_or_refused() {
    check(&with(
        "same(value Byte where value = 2) Byte and = 2: value",
    ))
    .unwrap();
    assert_eq!(
        check(&with("any(value Byte) Byte and = 2: value")),
        Err(SourceCheckError::Unproved)
    );
    assert_eq!(
        check(&with(
            "held(value Byte):\n    kept Byte and = 2: value\n    return"
        )),
        Err(SourceCheckError::Unproved)
    );
}

#[test]
fn a_type_function_a_claim_names_is_checked_after_what_it_calls() {
    let source = "\
#unrestricted
Address is in 0 to 1000
Address has
    top() in 0 to 1000: limit()
limit() in 0 to 1000: 1000
Span has
    start Address
    length Address where start + length <= Address.top
fine() Span: Span(start: 400, length: 600)
";
    check(source).unwrap();
    assert_eq!(
        check(&source.replace("length: 600", "length: 601")),
        Err(SourceCheckError::Unproved)
    );
}

#[test]
fn a_claim_on_a_result_may_name_the_result() {
    check("f(x in 0 to 9) r in 0 to 9 and r >= x: return x\n").unwrap();
    assert_eq!(
        check("f(x in 0 to 9) r in 0 to 9 and r > x: return x\n"),
        Err(SourceCheckError::Unproved)
    );
    let named = "#unrestricted\nCell is in 0 to 9\nf(x Cell) r Cell and r >= x: return x\n";
    check(named).unwrap();
}

#[test]
fn a_misspelt_parameter_in_a_record_claim_is_an_unknown_name() {
    assert_eq!(
        check("Thing has\n    count in 0 to 9\n    n in 0 to 9 where n < cuont.max\n"),
        Err(SourceCheckError::UnknownName)
    );
}

const NARROWED: &str = "\
#unrestricted
Wide is in 0 to 100
#unrestricted
Narrow(element) is in 1 to 100
Holder has
    n Wide
Boxed(element) has
    n Narrow(element)
Picked(element) is .Got(Boxed(element)) or .Missed
pick(element Type, h Holder) Picked(element):
    Holder(n) := h
    when n > 0 then Picked.Got(Boxed(n: n as Narrow(element))) else Picked.Missed
unbox(element Type, b Boxed(element)) Wide:
    Boxed(n) := b
    n as Wide
";

#[test]
fn a_number_a_callee_narrowed_is_of_its_narrower_type_for_the_next_call() {
    // `pick` hands back its argument's number as a `Narrow(element)` in the world where it is
    // above 0, and `unbox` takes it as one. A holder of 0 cannot reach that world at all.
    let caller = "f(h Holder) Wide: when pick(Wide, h) is\n    .Got(b) then unbox(Wide, b)\n    .Missed then 0\n";
    check(&format!("{NARROWED}{caller}")).unwrap();
    let zero = "g() Wide: when pick(Wide, Holder(n: 0)) is\n    .Got(b) then unbox(Wide, b)\n    .Missed then 0\n";
    check(&format!("{NARROWED}{zero}")).unwrap();
}
