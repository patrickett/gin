//! A call result takes a postfix call (`Div(kids: 0).child.child.end`), and an unnamed result is
//! called `result` in its function's `where` claims so the next call can prove its precondition.
use typecheck::{Limits, SourceCheckError, check_file};

fn check(text: &str) -> Result<(), SourceCheckError> {
    let source = parser::parse_strict(text).expect("strict source syntax");
    check_file(&source, Limits::default()).map(|_| ())
}

const DIV: &str = "\
Div has
    kids in 0 to 9
    child(self end where self.kids < 9) Div where result.kids = self.kids + 1:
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
        .replace(" where result.kids = self.kids + 1", "");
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
fn a_parameter_named_result_keeps_its_name() {
    let text = "f(result in 0 to 9) out in 0 to 9 where out = result:\n    return result\n";
    assert_eq!(outcome(text), Ok(()));
    let text = "f(result in 0 to 9) in 0 to 9 where result = result:\n    return result\n";
    assert_eq!(outcome(text), Ok(()));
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
    let text = DIV.replace("result.kids = self.kids + 1", "result.kids = self.kids + 2");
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
