//! A call result takes a postfix call (`Div(kids: 0).child.child.end`), and a named result's
//! `where` claims let the next call prove its precondition.
use typecheck::{Limits, SourceCheckError, check_file};

fn check(text: &str) -> Result<(), SourceCheckError> {
    let source = parser::parse_strict(text).expect("strict source syntax");
    check_file(&source, Limits::default()).map(|_| ())
}

const DIV: &str = "\
Div has
    kids in 0 to 9
    child(self end where self.kids < 9) out Div where out.kids = self.kids + 1:
        self is Div(kids)
        Div(kids: kids + 1)
    end(self end) in 0 to 9:
        self is Div(kids)
        kids

";

#[test]
fn a_chain_on_call_results_proves_each_precondition_from_the_last_result() {
    let text = format!("{DIV}two() in 0 to 9: Div(kids: 0).child.child.end\n");
    assert_eq!(check(&text), Ok(()));
}

#[test]
fn separate_bindings_prove_the_same() {
    let text = format!(
        "{DIV}two() in 0 to 9:\n    a: Div(kids: 0)\n    b: a.child\n    c: b.child\n    c.end\n"
    );
    assert_eq!(check(&text), Ok(()));
}

#[test]
fn without_the_result_contract_the_second_link_is_unproved() {
    let text = format!("{DIV}two() in 0 to 9: Div(kids: 0).child.child.end\n")
        .replace(" out Div where out.kids = self.kids + 1", " Div");
    assert_eq!(check(&text), Err(SourceCheckError::Unproved));
}

#[test]
fn a_chain_too_long_for_the_precondition_is_refused() {
    let links = ".child".repeat(10);
    let text = format!("{DIV}two() in 0 to 9: Div(kids: 0){links}.end\n");
    assert!(check(&text).is_err());
}

#[test]
fn a_body_that_breaks_the_result_contract_is_refused() {
    let text = DIV.replace("kids: kids + 1", "kids: kids");
    assert_eq!(check(&text), Err(SourceCheckError::Unproved));
}

fn outcome(text: &str) -> Result<(), SourceCheckError> {
    check(text)
}

#[test]
fn a_chain_on_an_integer_result_is_refused() {
    let text = format!("{DIV}two() in 0 to 9: Div(kids: 0).end.child\n");
    assert!(outcome(&text).is_err());
}

#[test]
fn an_unknown_method_on_a_call_result_is_refused() {
    let text = format!("{DIV}two() in 0 to 9: Div(kids: 0).child.nope\n");
    assert!(outcome(&text).is_err());
}

#[test]
fn parenthesised_and_grouped_receivers_chain() {
    let grouped = format!("{DIV}two() in 0 to 9: (Div(kids: 0).child).child.end\n");
    assert_eq!(outcome(&grouped), Ok(()));
}

#[test]
fn a_chain_may_be_bound_part_way() {
    let text = format!("{DIV}two() in 0 to 9:\n    a: Div(kids: 0).child\n    a.child.end\n");
    assert_eq!(outcome(&text), Ok(()));
}

#[test]
fn a_result_claim_that_is_only_sometimes_true_is_refused() {
    let text = DIV.replace("out.kids = self.kids + 1", "out.kids = self.kids + 2");
    assert_eq!(outcome(&text), Err(SourceCheckError::Unproved));
}

#[test]
fn a_chain_ending_a_temporary_twice_is_refused() {
    let text = format!("{DIV}two() in 0 to 9:\n    a: Div(kids: 0)\n    a.end\n    a.end\n");
    assert!(outcome(&text).is_err());
}

#[test]
fn a_borrowing_receiver_on_a_temporary_is_left_unconsumed() {
    let text = "\
Div has
    kids in 0 to 9
    peek(self ref) in 0 to 9:
        self.kids
    make() Div: Div(kids: 1)

two() in 0 to 9: Div.make.peek
";
    assert_eq!(outcome(text), Err(SourceCheckError::Unconsumed));
}

const SYMBOL: &str = "\
#unrestricted
Symbol is .Putchar or .Labs

Symbol has
    flip(self) Symbol: when self is
        .Putchar then Symbol.Labs
        .Labs then Symbol.Putchar
    code(self) in 0 to 1: when self is
        .Putchar then 0
        .Labs then 1

";

#[test]
fn a_chain_on_a_union_starts_at_a_variant_or_a_parameter() {
    let variant = format!("{SYMBOL}answer() in 0 to 1: Symbol.Labs.flip.flip.code\n");
    assert_eq!(outcome(&variant), Ok(()));
    let parameter = format!("{SYMBOL}answer(s Symbol) in 0 to 1: s.flip.flip.code\n");
    assert_eq!(outcome(&parameter), Ok(()));
    let grouped = format!("{SYMBOL}answer(s Symbol) in 0 to 1: (s.flip).flip.code\n");
    assert_eq!(outcome(&grouped), Ok(()));
}

#[test]
fn a_chain_on_a_union_is_checked_against_the_range_it_ends_in() {
    let text = format!("{SYMBOL}answer(s Symbol) in 0 to 0: s.flip.code\n");
    assert_eq!(outcome(&text), Err(SourceCheckError::Type));
}

const OUTCOME: &str = "\
#unrestricted
Count is in 0 to 9

Outcome is .Opened(Count) or .Failed

Outcome has
    size(self end) in 0 to 9: when self is
        .Opened(count) then 1
        .Failed then 0
    fail(self end) Outcome: when self is
        .Opened(count) then Outcome.Failed
        .Failed then Outcome.Failed

open(count Count) Outcome: .Opened(count)

";

#[test]
fn a_chain_may_start_at_a_function_and_pass_through_a_payload_union() {
    let text = format!("{OUTCOME}answer(count Count) in 0 to 9: open(count).fail.size\n");
    assert_eq!(outcome(&text), Ok(()));
}

#[test]
fn a_method_the_union_lacks_is_refused_mid_chain() {
    let text = format!("{OUTCOME}answer(count Count) in 0 to 9: open(count).nope.size\n");
    assert!(outcome(&text).is_err());
}

#[test]
fn a_variants_result_still_proves_the_claims_of_the_variant_it_returns() {
    let text = "#unrestricted\nCode is in 0 to 9\n\nok(n in 0 to 9) .Reserved(Code) where (n >= 1) or .Failed(Code):\n    return .Reserved(n as Code)\n";
    assert_eq!(outcome(text), Err(SourceCheckError::Unproved));
}

const GENERIC: &str = "\
Sized has
    size(self ref) in 0 to 9

#unrestricted
Leaf has Sized
    n in 0 to 9
    size(self ref) in 0 to 9: self.n

#unrestricted
Pair(first has Sized, second has Sized) has Sized
    left first
    right second
    size(self ref) in 0 to 9: (self.left.size + self.right.size) % 10

#unrestricted
Div(kids has Sized) has Sized
    inner kids
    more(self end) Div(Pair(kids, Leaf)):
        self is Div(inner)
        Div(inner: Pair(left: inner, right: Leaf(n: 1)))
    child(self end, next has Sized, value next) Div(Pair(kids, next)):
        self is Div(inner)
        Div(inner: Pair(left: inner, right: value))
    size(self ref) in 0 to 9: self.inner.size

div(n in 0 to 9) Div(Leaf): Div(inner: Leaf(n: n))

";

fn built(value: &str) -> Result<(), SourceCheckError> {
    check(&format!(
        "{GENERIC}answer() in 0 to 9:\n    page: {value}\n    page.size\n"
    ))
}

#[test]
fn a_chain_on_a_generic_record_reads_its_type_arguments_from_each_result() {
    for value in [
        "Div(inner: Leaf(n: 2)).more",
        "Div(inner: Leaf(n: 2)).more.more",
        "div(2).more",
        "div(2).child(Leaf(n: 3)).more",
        "Div(inner: Leaf(n: 2)).child(Leaf(n: 3)).child(Leaf(n: 4))",
        "Div(inner: Leaf(n: 2)).child(Leaf, Leaf(n: 3)).more",
        "(Div(inner: Leaf(n: 2)).child(Leaf(n: 3))).child(Leaf(n: 4))",
        "Div(inner: Leaf(n: 2)).child(Div(inner: Leaf(n: 3)).more)",
    ] {
        assert_eq!(built(value), Ok(()), "{value}");
    }
}

/// `Div(inner)` gives the field `inner` the local of that name, so it is a value too.
#[test]
fn a_chain_may_start_at_a_record_built_from_locals() {
    for value in [
        "Div(inner).more",
        "Div(inner).child(Leaf(n: 3))",
        "Div(inner).child(Leaf(n: 3)).more",
    ] {
        let text = format!(
            "{GENERIC}answer() in 0 to 9:\n    inner: Leaf(n: 2)\n    page: {value}\n    page.size\n"
        );
        assert_eq!(check(&text), Ok(()), "{value}");
    }
}

/// In a generic body the leaves are of a type parameter.
#[test]
fn a_chain_in_a_generic_body_reads_its_type_arguments_too() {
    for value in ["Div(inner).more.more", "Div(inner: inner).more.more"] {
        let text = format!(
            "{GENERIC}wrap(kids has Sized, inner kids) Div(Pair(Pair(kids, Leaf), Leaf)): {value}\n"
        );
        assert_eq!(check(&text), Ok(()), "{value}");
    }
}

#[test]
fn a_chain_on_a_generic_record_has_the_type_its_links_build() {
    let typed = |ty: &str| {
        check(&format!(
            "{GENERIC}answer() in 0 to 9:\n    page {ty}: Div(inner: Leaf(n: 2)).more.more\n    page.size\n"
        ))
    };
    assert_eq!(typed("Div(Pair(Pair(Leaf, Leaf), Leaf))"), Ok(()));
    assert!(typed("Div(Pair(Leaf, Leaf))").is_err());
}

#[test]
fn a_chain_on_a_generic_record_refuses_what_a_binding_would() {
    for value in [
        "Div(inner: Leaf(n: 2)).missing",
        "Div(inner: Leaf(n: 2)).more.missing",
        "Div(inner: Leaf(n: 2)).child",
        "Div(inner: Leaf(n: 2)).child(4)",
    ] {
        assert!(built(value).is_err(), "{value}");
    }
}

const COUNTED: &str = "\
#unrestricted
Leaf has
    n in 0 to 9

#unrestricted
Count(kids) has
    inner kids
    links in 0 to 9
    more(self end where self.links < 9) out Count(kids) where out.links = self.links + 1:
        self is Count(inner, links)
        Count(inner: inner, links: links + 1)

";

/// What a link proves of its result is known to the next link, as it is when each is bound.
#[test]
fn a_link_of_a_generic_chain_keeps_the_claims_of_its_result() {
    for body in [
        "    a: Count(inner: Leaf(n: 1), links: 0)\n    b: a.more\n    c: b.more\n    c.links\n",
        "    c: Count(inner: Leaf(n: 1), links: 0).more.more\n    c.links\n",
    ] {
        let text = format!("{COUNTED}two() in 2 to 2:\n{body}");
        assert_eq!(check(&text), Ok(()), "{body}");
    }
}

#[test]
fn a_generic_chain_too_long_for_the_precondition_is_refused() {
    let text = format!(
        "{COUNTED}ten() in 0 to 9:\n    c: Count(inner: Leaf(n: 1), links: 8).more.more\n    c.links\n"
    );
    assert_eq!(check(&text), Err(SourceCheckError::Unproved));
}

/// Leaving the type argument out does not let a `ref` borrow be written through.
#[test]
fn a_ref_borrow_is_not_lent_mut_whether_or_not_the_type_argument_is_written() {
    for (call, borrow, expected) in [
        ("clear(Leaf, count)", "mut", Ok(())),
        ("clear(count)", "mut", Ok(())),
        (
            "clear(Leaf, count)",
            "ref",
            Err(SourceCheckError::BorrowConflict),
        ),
        ("clear(count)", "ref", Err(SourceCheckError::BorrowConflict)),
    ] {
        let text = format!(
            "{COUNTED}clear(kids, count mut Count(kids)):\n    count.links :: 0\n    return\n\nouter(count {borrow} Count(Leaf)):\n    {call}\n    return\n"
        );
        assert_eq!(check(&text), expected, "{call} {borrow}");
    }
}
