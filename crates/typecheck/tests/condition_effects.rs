//! What a condition may consume, and what is known after one that may not have run.
use typecheck::{Limits, SourceCheckError, check_file};

fn check(text: &str) -> Result<(), SourceCheckError> {
    let source = parser::parse_strict(text).expect("strict source syntax");
    check_file(&source, Limits::default()).map(|_| ())
}

#[test]
fn a_guard_that_may_fail_consumes_nothing() {
    let text = "\
Tok has n in 0 to 9

#unrestricted
Code is in 0 to 9

#unrestricted
O is .Done or .Failure(Code)

mk(n in 0 to 9) O: when n < 3 then .Done else .Failure(n)

eat(t Tok) in 0 to 9:
    t is Tok(n)
    n

start(n in 0 to 9) in 0 to 255:
    o: mk(n)
    t: Tok(n: 4)
    r: when o is
        .Done then eat(t)
        .Failure(c) and eat(t) = 9 then 3
        .Failure(c) then eat(t)
    r
";
    assert_eq!(check(text), Err(SourceCheckError::UseAfterMove));
}

#[test]
fn a_while_condition_consumes_nothing() {
    let text = "\
Tok has n in 0 to 9

eat(t Tok) in 0 to 9:
    t is Tok(n)
    n

start(n in 0 to 9) in 0 to 255:
    t: Tok(n: 4)
    i in 0 to 9: 0
    while eat(t) = i do
        i :: 1
    i
";
    assert_eq!(check(text), Err(SourceCheckError::UseAfterMove));
}

#[test]
fn a_later_comparison_of_a_while_condition_consumes_nothing() {
    let text = "\
Tok has n in 0 to 9

eat(t Tok) in 0 to 9:
    t is Tok(n)
    n

start(n in 0 to 9) in 0 to 255:
    t: Tok(n: 4)
    i in 0 to 9: 0
    while i < n and eat(t) = i do
        i :: 1
    i
";
    assert_eq!(check(text), Err(SourceCheckError::UseAfterMove));
}

#[test]
fn what_a_failed_guard_wrote_is_not_forgotten() {
    let text = "\
#unrestricted
Code is in 0 to 9

#unrestricted
O is .Done or .Failure(Code)

mk(n in 0 to 9) O: when n < 3 then .Done else .Failure(n)

zero(n in 0 to 0) in 0 to 9: n

set(c mut in 0 to 200, v in 0 to 9) in 0 to 200:
    c :: v
    0

start(n in 0 to 9) in 0 to 255:
    o: mk(n)
    k in 0 to 200: 0
    r: when o is
        .Done then 7
        .Failure(c) and set(k, 5) = 9 then 3
        .Failure(c) then zero(k)
    r
";
    assert_eq!(check(text), Err(SourceCheckError::Type));
}

#[test]
fn a_condition_that_never_holds_still_writes() {
    let text = "\
zero(n in 0 to 0) in 0 to 9: n
set(c mut in 0 to 200) in 0 to 200:
    c :: 5
    5

start(n in 0 to 9) in 0 to 255:
    c in 0 to 200: 0
    while set(c) > 100 do
        c :: 1
    zero(c)
";
    assert_eq!(check(text), Err(SourceCheckError::Type));
}

#[test]
fn a_loop_that_ends_on_one_outcome_of_a_call_may_have_run() {
    let text = "\
zero(n in 0 to 0) in 0 to 9: n
#unrestricted
F is .Yes or .No
flag(i in 0 to 9) in 0 to 1: when i < 5 then 0 else 1

start(n in 0 to 9) in 0 to 255:
    i in 0 to 9: 0
    k in 0 to 9: 0
    while flag(i) < 1 do
        i :: when i < 9 then i + 1 else 9
        k :: 7
    zero(k)
";
    assert_eq!(check(text), Err(SourceCheckError::Type));
}

#[test]
fn a_later_comparison_that_was_reached_wrote() {
    let text = "\
zero(n in 0 to 0) in 0 to 9: n
set(c mut in 0 to 200) in 0 to 200:
    c :: 5
    5

start(n in 0 to 9) in 0 to 255:
    c in 0 to 200: 0
    i in 0 to 9: 0
    while i < n and set(c) < 1 do
        i :: 9
    zero(c)
";
    assert_eq!(check(text), Err(SourceCheckError::Type));
}

#[test]
fn a_later_comparison_says_nothing_where_an_earlier_one_of_an_or_held() {
    let text = "\
high(i in 2 to 9) in 0 to 9: i

start(n in 0 to 9) in 0 to 255:
    i in 0 to 9: 0
    while i < 2 or i < n do
        i :: when high(i) < 9 then i + 1 else 9
    i
";
    assert_eq!(check(text), Err(SourceCheckError::Type));
}

#[test]
fn a_while_that_ended_does_not_keep_its_condition() {
    let text = "\
low(i in 0 to 1) in 0 to 9: i

start(n in 0 to 9) in 0 to 255:
    i in 0 to 9: 0
    while i < 2 and i < n do
        i :: i + 1
    low(i)
";
    assert_eq!(check(text), Err(SourceCheckError::Type));
}

#[test]
fn a_number_the_body_made_is_not_one_the_condition_made() {
    let text = "\
same(a in 0 to 40, b in 0 to 40 where b = a) in 0 to 40: a
add(a in 0 to 9, b in 0 to 9) in 0 to 18: a + b

start(n in 0 to 9) in 0 to 255:
    i in 0 to 9: 0
    k in 0 to 40: 0
    while i < 2 or i + n < 9 do
        k :: i + 3
        i :: when i < 9 then i + 1 else 9
    m: i + n
    same(m, k)
";
    assert_eq!(check(text), Err(SourceCheckError::Unproved));
}
