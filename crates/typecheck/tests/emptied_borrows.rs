//! A place held exclusively may be emptied for a moment: its value is moved out and a new one
//! is owed before the function leaves or uses the place again.
use typecheck::{Limits, SourceCheckError, check_file, check_file_diagnostic};

const PRELUDE: &str = "\
Token has
    n in 0 to 9
    end(self):
        self is Token(n)
        return
make() Token: Token(n: 1)
peek(token ref Token) in 0 to 9: token.n
touch(token mut Token):
    return
";

fn check(body: &str) -> Result<(), SourceCheckError> {
    let text = format!("{PRELUDE}{body}");
    let file = parser::parse_strict(&text).expect("strict fixture");
    check_file(&file, Limits::default()).map(|_| ())
}

#[test]
fn a_value_moved_out_of_an_exclusive_borrow_is_replaced() {
    assert_eq!(
        check("swap(slot mut Token) Token:\n    old: slot\n    slot :: make()\n    old\n"),
        Ok(())
    );
    assert_eq!(
        check("same(slot mut Token):\n    old: slot\n    slot :: old\n"),
        Ok(())
    );
    assert_eq!(
        check("renew(slot mut Token):\n    slot.end\n    slot :: make()\n"),
        Ok(())
    );
}

#[test]
fn the_place_is_usable_again_once_it_is_filled() {
    assert_eq!(
        check(
            "f(slot mut Token) in 0 to 9:\n    old: slot\n    old.end\n    slot :: make()\n    peek(slot)\n"
        ),
        Ok(())
    );
}

#[test]
fn leaving_the_place_empty_is_refused_at_every_exit() {
    for body in [
        "steal(slot mut Token) Token:\n    old: slot\n    old\n",
        "finish(slot mut Token):\n    slot.end\n",
        "early(slot mut Token, go in 0 to 1) Token:\n    old: slot\n    when go is 1 then\n        return old\n    slot :: make()\n    old\n",
    ] {
        assert_eq!(
            check(body),
            Err(SourceCheckError::MoveOutOfBorrow),
            "{body}"
        );
    }
    assert_eq!(
        check(
            "both(slot mut Token, go in 0 to 1) Token:\n    old: slot\n    when go is 1 then\n        slot :: make()\n        return old\n    slot :: make()\n    old\n"
        ),
        Ok(())
    );
}

#[test]
fn an_empty_place_cannot_be_read_lent_or_moved_again() {
    for body in [
        "read(slot mut Token) Token:\n    old: slot\n    n: peek(slot)\n    slot :: make()\n    old\n",
        "lend(slot mut Token):\n    old: slot\n    touch(slot)\n    slot :: old\n",
        "twice(slot mut Token) Token:\n    a: slot\n    b: slot\n    slot :: make()\n    a.end\n    b\n",
    ] {
        assert_eq!(check(body), Err(SourceCheckError::UseAfterMove), "{body}");
    }
}

#[test]
fn what_was_moved_out_is_owed_an_ending_like_any_owned_value() {
    assert_eq!(
        check("drop(slot mut Token):\n    old: slot\n    slot :: make()\n"),
        Err(SourceCheckError::Unconsumed)
    );
}

#[test]
fn a_full_place_is_still_never_overwritten() {
    for body in [
        "over(slot mut Token):\n    slot :: make()\n",
        "twice(slot mut Token) Token:\n    old: slot\n    slot :: make()\n    slot :: make()\n    old\n",
    ] {
        assert_eq!(
            check(body),
            Err(SourceCheckError::OverwriteLinear),
            "{body}"
        );
    }
}

#[test]
fn a_shared_borrow_is_never_emptied() {
    assert_eq!(
        check("take(slot ref Token) Token:\n    old: slot\n    old\n"),
        Err(SourceCheckError::MoveOutOfBorrow)
    );
}

#[test]
fn a_loop_fills_the_place_it_empties_within_each_pass() {
    assert_eq!(
        check(
            "cycle(slot mut Token):\n    for i in 0 to 3 do\n        old: slot\n        old.end\n        slot :: make()\n"
        ),
        Ok(())
    );
    assert!(
        check(
            "open(slot mut Token):\n    for i in 0 to 3 do\n        old: slot\n        old.end\n    slot :: make()\n"
        )
        .is_err()
    );
}

/// The loops a pass runs in, each as the parameter that bounds it and the lines that open it: a
/// known count, a count below a small bound, a count with no bound small enough to run pass by
/// pass, and `while`. A pass's lines are indented twice.
const LOOPS: [(&str, &str); 4] = [
    ("k in 0 to 3", "    for i in 0 to 3 do\n"),
    ("k in 0 to 3", "    for i in 1 to k do\n"),
    ("k in 0 to 99", "    for i in 1 to k do\n"),
    (
        "k in 0 to 99",
        "    i in 0 to 99: 0\n    while i < k do\n        i :: i + 1\n",
    ),
];

/// `go` with the parameters `given` and `k`, running `before`, then a loop of each kind whose
/// pass is `pass`, then `after`.
fn looped(given: &str, before: &str, pass: &str, after: &str) -> Vec<String> {
    LOOPS
        .iter()
        .map(|(bound, head)| format!("go({given}{bound}):\n{before}{head}{pass}{after}"))
        .collect()
}

/// A pass that empties a place and fills it again leaves it as it found it, whatever the loop: a
/// `:` local, one emptied through a `mut` binding made before the loop or in the pass, a `mut`
/// parameter, two locals that exchange values, and a local given a value the pass made.
#[test]
fn a_pass_that_empties_a_place_and_fills_it_again_leaves_it_full() {
    let cases = [
        (
            "",
            "    t: make()\n",
            "        t.end\n        t :: make()\n",
            "    t.end\n",
        ),
        (
            "slot mut Token, ",
            "    h mut Token: slot\n",
            "        h.end\n        h :: make()\n",
            "",
        ),
        (
            "",
            "    t: make()\n",
            "        h mut Token: t\n        h.end\n        h :: make()\n",
            "    t.end\n",
        ),
        (
            "slot mut Token, ",
            "",
            "        slot.end\n        slot :: make()\n",
            "",
        ),
        (
            "",
            "    s: make()\n    t: make()\n",
            "        t.end\n        t :: s\n        s :: make()\n",
            "    s.end\n    t.end\n",
        ),
        (
            "",
            "    t: make()\n",
            "        u := make()\n        t.end\n        t :: u\n",
            "    t.end\n",
        ),
    ];
    for (given, before, pass, after) in cases {
        for body in looped(given, before, pass, after) {
            assert_eq!(check(&body), Ok(()), "{body}");
        }
    }
}

/// A pass must still leave each place as it found it: not empty, not overwritten while full,
/// not holding a value the place did not hold at the head of the pass, and must end every value
/// it made or moved out.
#[test]
fn a_pass_that_leaves_a_place_otherwise_is_refused() {
    use SourceCheckError::{OverwriteLinear, Unconsumed, UseAfterMove};
    let cases = [
        (
            "    t: make()\n",
            "        t.end\n",
            "    t.end\n",
            [UseAfterMove; 4],
        ),
        (
            "    t: make()\n",
            "        t :: make()\n",
            "    t.end\n",
            [OverwriteLinear; 4],
        ),
        (
            "    t: make()\n",
            "        u := make()\n",
            "    t.end\n",
            [Unconsumed; 4],
        ),
        (
            "    t: make()\n",
            "        u := t\n        t :: make()\n",
            "    t.end\n",
            [Unconsumed; 4],
        ),
        (
            "    t: make()\n    t.end\n",
            "        t :: make()\n",
            "    t.end\n",
            [OverwriteLinear, OverwriteLinear, Unconsumed, Unconsumed],
        ),
        (
            "    s: make()\n    t: make()\n",
            "        t.end\n        t :: s\n",
            "    t.end\n",
            [UseAfterMove; 4],
        ),
    ];
    for (before, pass, after, errors) in cases {
        for (body, error) in looped("", before, pass, after).into_iter().zip(errors) {
            assert_eq!(check(&body), Err(error), "{body}");
        }
    }
}

#[test]
fn an_owned_local_is_filled_again_after_it_is_moved() {
    assert_eq!(
        check("go():\n    t: make()\n    t.end\n    t :: make()\n    t.end\n"),
        Ok(())
    );
    assert_eq!(
        check("go():\n    t: make()\n    t.end\n    t :: make()\n"),
        Err(SourceCheckError::Unconsumed)
    );
}

/// A value moved from one local into another is owed its ending by the local that holds it, as a
/// value made for it is; one moved in through a `mut` binding, by the place the binding borrows.
#[test]
fn a_value_moved_into_a_local_is_owed_an_ending_by_it() {
    assert_eq!(
        check("go():\n    s: make()\n    t: make()\n    t.end\n    t :: s\n    t.end\n"),
        Ok(())
    );
    for body in [
        "go():\n    s: make()\n    t: make()\n    t.end\n    t :: s\n",
        "go():\n    y: make()\n    z: make()\n    h mut Token: y\n    h.end\n    h :: z\n",
    ] {
        assert_eq!(check(body), Err(SourceCheckError::Unconsumed), "{body}");
    }
}

/// The refusal and what it says.
fn refusal(body: &str) -> (SourceCheckError, String) {
    let text = format!("{PRELUDE}{body}");
    let file = parser::parse_strict(&text).expect("strict fixture");
    let failure = check_file_diagnostic(&file, Limits::default()).expect_err(body);
    (failure.error, failure.detail.unwrap_or_default())
}

#[test]
fn a_place_filled_on_one_path_only_is_refused() {
    for body in [
        "half(slot mut Token, go in 0 to 1) Token:\n    old: slot\n    when go is 1 then\n        slot :: make()\n    old\n",
        "half(slot mut Token, go in 0 to 1) Token:\n    old: slot\n    when go = 1 then\n        slot :: make()\n    old\n",
        "half(slot mut Token, go in 0 to 1):\n    when go = 1 then\n        slot.end\n    touch(slot)\n",
    ] {
        let (error, detail) = refusal(body);
        assert_eq!(error, SourceCheckError::MoveOutOfBorrow, "{body}");
        assert_eq!(
            detail,
            "`slot` was moved out of and is still empty here: put a value back with `slot :: ...` before leaving",
            "{body}"
        );
    }
}

/// Emptied and filled again inside one branch, or emptied before a `when` and filled in each of
/// its branches, a place holds a value after the `when`: a `mut` parameter, and a `:` local as
/// well, which then still owes its value an ending.
#[test]
fn a_place_emptied_and_filled_in_branches_is_full_after_them() {
    for body in [
        "renew(slot mut Token, go in 0 to 1):\n    when go = 1 then\n        slot.end\n        slot :: make()\n    touch(slot)\n",
        "both(slot mut Token, go in 0 to 1):\n    slot.end\n    when go = 1 then\n        slot :: make()\n    else\n        slot :: make()\n    touch(slot)\n",
        "renew(go in 0 to 1):\n    t: make()\n    when go = 1 then\n        t.end\n        t :: make()\n    t.end\n",
        "both(go in 0 to 1):\n    t: make()\n    t.end\n    when go = 1 then\n        t :: make()\n    else\n        t :: make()\n    t.end\n",
        "ends(go in 0 to 1):\n    t: make()\n    when go = 1 then\n        t.end\n    else\n        t.end\n",
    ] {
        assert_eq!(check(body), Ok(()), "{body}");
    }
    for (body, error) in [
        (
            "renew(go in 0 to 1):\n    t: make()\n    when go = 1 then\n        t.end\n        t :: make()\n",
            SourceCheckError::Unconsumed,
        ),
        (
            "both(go in 0 to 1):\n    t: make()\n    t.end\n    when go = 1 then\n        t :: make()\n    else\n        t :: make()\n",
            SourceCheckError::Unconsumed,
        ),
        (
            "ends(go in 0 to 1):\n    t: make()\n    when go = 1 then\n        t.end\n    else\n        t.end\n    t.end\n",
            SourceCheckError::UseAfterMove,
        ),
    ] {
        assert_eq!(check(body), Err(error), "{body}");
    }
}

/// A `:` local full after one branch and empty after the other can be neither used nor left.
#[test]
fn a_local_full_after_one_branch_only_is_refused() {
    for body in [
        "half(go in 0 to 1):\n    t: make()\n    t.end\n    when go = 1 then\n        t :: make()\n",
        "once(go in 0 to 1):\n    t: make()\n    when go = 1 then\n        t.end\n",
    ] {
        let (error, detail) = refusal(body);
        assert_eq!(error, SourceCheckError::Unconsumed, "{body}");
        assert_eq!(
            detail,
            "`t` holds a value at the end of one branch of this `when` and is empty at the end of the other: both must leave it the same way",
            "{body}"
        );
    }
}

/// Locals that exchange values inside a branch are both full after the `when`, each holding one
/// of the values its two ends hold, and each owes that value one ending.
#[test]
fn locals_that_exchange_values_in_a_branch_are_full_after_it() {
    let swap = "    s: Token(n: 2)\n    t: Token(n: 3)\n    when go = 1 then\n        t.end\n        t :: s\n        s :: Token(n: 4)\n";
    for body in [
        format!("swap(go in 0 to 1):\n{swap}    s.end\n    t.end\n"),
        format!("again(go in 0 to 2):\n{swap}    when go = 2 then\n        s.end\n        s :: t\n        t :: make()\n    s.end\n    t.end\n"),
        "both(go in 0 to 1):\n    s: make()\n    t: make()\n    when go = 1 then\n        t.end\n        t :: s\n    else\n        t.end\n        t :: s\n    t.end\n".to_owned(),
        format!("spans(go in 0 to 1) in 4 to 7:\n{swap}    k := s.n + t.n\n    s.end\n    t.end\n    k\n"),
    ] {
        assert_eq!(check(&body), Ok(()), "{body}");
    }
    for (body, error) in [
        (
            format!("narrow(go in 0 to 1) in 4 to 6:\n{swap}    k := s.n + t.n\n    s.end\n    t.end\n    k\n"),
            SourceCheckError::Type,
        ),
        (
            format!("narrow(go in 0 to 1) in 5 to 7:\n{swap}    k := s.n + t.n\n    s.end\n    t.end\n    k\n"),
            SourceCheckError::Type,
        ),
        (
            format!("leave(go in 0 to 1):\n{swap}    s.end\n"),
            SourceCheckError::Unconsumed,
        ),
        (
            format!("twice(go in 0 to 1):\n{swap}    s.end\n    t.end\n    t.end\n"),
            SourceCheckError::UseAfterMove,
        ),
        (
            "both(go in 0 to 1):\n    s: make()\n    t: make()\n    when go = 1 then\n        t.end\n        t :: s\n    else\n        t.end\n        t :: s\n    t.end\n    s.end\n".to_owned(),
            SourceCheckError::UseAfterMove,
        ),
        (
            "lost(go in 0 to 1):\n    s: make()\n    when go = 1 then\n        k: make()\n    s.end\n".to_owned(),
            SourceCheckError::Unconsumed,
        ),
    ] {
        assert_eq!(check(&body), Err(error), "{body}");
    }
    let (error, detail) = refusal(
        "half(go in 0 to 1):\n    s: make()\n    t: make()\n    when go = 1 then\n        t.end\n        t :: s\n    t.end\n",
    );
    assert_eq!(error, SourceCheckError::Unconsumed);
    assert_eq!(
        detail,
        "`s` holds a value at the end of one branch of this `when` and is empty at the end of the other: both must leave it the same way"
    );
}

const EXCHANGE: &str =
    "exchange(slot mut Token, new Token) Token:\n    old: slot\n    slot :: new\n    old\n";

#[test]
fn a_helper_that_stores_its_argument_into_a_lent_place_is_called() {
    for body in [
        "swap_in(slot mut Token, new Token):\n    old: exchange(slot, new)\n    old.end\n    return\n",
        "pass(slot mut Token, new Token) Token: exchange(slot, new)\n",
        "local(new Token) Token:\n    held: make()\n    old: exchange(held, new)\n    old.end\n    held\n",
        "outer(slot mut Token, new Token) Token: inner(slot, new)\ninner(slot mut Token, new Token) Token: exchange(slot, new)\n",
    ] {
        assert_eq!(check(&format!("{EXCHANGE}{body}")), Ok(()), "{body}");
    }
}

#[test]
fn what_such_a_helper_stores_and_returns_is_accounted_for_by_its_caller() {
    for (body, error) in [
        (
            "drop(slot mut Token, new Token):\n    exchange(slot, new)\n    return\n",
            SourceCheckError::Unconsumed,
        ),
        (
            "reuse(slot mut Token, new Token):\n    old: exchange(slot, new)\n    old.end\n    new.end\n    return\n",
            SourceCheckError::UseAfterMove,
        ),
        (
            "twice(slot mut Token, other mut Token, new Token):\n    a: exchange(slot, new)\n    b: exchange(other, new)\n    a.end\n    b.end\n    return\n",
            SourceCheckError::UseAfterMove,
        ),
        (
            "leak(new Token):\n    held: make()\n    old: exchange(held, new)\n    old.end\n    return\n",
            SourceCheckError::Unconsumed,
        ),
    ] {
        assert_eq!(check(&format!("{EXCHANGE}{body}")), Err(error), "{body}");
    }
}

#[test]
fn a_field_taken_apart_and_stored_is_not_left_with_the_caller() {
    let helper = "Pair has\n    a Token\n    b Token\nsplit(slot mut Token, pair Pair) Token:\n    pair is Pair(a, b)\n    old: slot\n    slot :: a\n    old.end\n    b\n";
    assert_eq!(check(helper), Ok(()));
    assert_eq!(
        check(&format!(
            "{helper}use_it(slot mut Token, pair Pair):\n    b: split(slot, pair)\n    b.end\n    return\n"
        )),
        Ok(())
    );
}

#[test]
fn a_helper_exchanges_a_value_of_any_type() {
    let helper = "swap(element Type, slot mut element, new element) element:\n    old: slot\n    slot :: new\n    old\n";
    assert_eq!(check(helper), Ok(()));
    assert_eq!(
        check(&format!(
            "{helper}go(slot mut Token, new Token):\n    old: swap(Token, slot, new)\n    old.end\n    return\n"
        )),
        Ok(())
    );
}

#[test]
fn a_value_of_any_type_taken_from_a_lent_place_is_still_owed_an_ending() {
    assert_eq!(
        check(
            "lose(element Type, slot mut element, new element):\n    old: slot\n    slot :: new\n    return\n"
        ),
        Err(SourceCheckError::Unconsumed)
    );
    let helper = "swap(element Type, slot mut element, new element) element:\n    old: slot\n    slot :: new\n    old\n";
    assert_eq!(
        check(&format!(
            "{helper}go(slot mut Token, new Token):\n    swap(Token, slot, new)\n    return\n"
        )),
        Err(SourceCheckError::Unconsumed)
    );
}
