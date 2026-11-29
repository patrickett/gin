//! A place held exclusively may be emptied for a moment: its value is moved out and a new one
//! is owed before the function leaves or uses the place again.
use typecheck::{Limits, SourceCheckError, check_file};

const PRELUDE: &str = "\
Token has
    n in 0 to 9
    end(self):
        Token(n) := self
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

#[test]
fn a_place_filled_on_one_path_only_is_refused() {
    assert!(
        check(
            "half(slot mut Token, go in 0 to 1) Token:\n    old: slot\n    when go is 1 then\n        slot :: make()\n    old\n"
        )
        .is_err()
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
    let helper = "Pair has\n    a Token\n    b Token\nsplit(slot mut Token, pair Pair) Token:\n    Pair(a, b) := pair\n    old: slot\n    slot :: a\n    old.end\n    b\n";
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
