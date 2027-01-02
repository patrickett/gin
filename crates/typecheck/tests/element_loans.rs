//! An element written as a `ref` argument is lent where it lives: the array still owes it.
//! So is one written as a `mut` argument, and what the call leaves there is in the array after.
use typecheck::{Limits, SourceCheckError, check_file};

const TOKEN: &str = "Token has\n    n in 0 to 9\n    end(self):\n        self is Token(n)\n        return\n\nmake() Token: Token(n: 1)\n\nfinish(token Token):\n    token.end\n    return\n\nend_both(pair [Token; 2]):\n    finish(pair.[0])\n    finish(pair.[1])\n    return\n\nlook(t ref Token) in 0 to 9: t.n\n\nboth(a ref Token, b ref Token) in 0 to 18: a.n + b.n\n\nweigh(t ref Token, extra in 0 to 9) in 0 to 18: t.n + extra\n\nuse_up(t Token) in 0 to 9:\n    t is Token(n)\n    n\n\nuse_both(pair [Token; 2]) in 0 to 9:\n    end_both(pair)\n    1\n\npeek(t ref Token) ref Token: t\n\nbump(t mut Token) in 0 to 9:\n    t.n :: 5\n    1\n\nrenew(t mut Token) in 0 to 9:\n    finish(t)\n    t :: make()\n    2\n\nadd(t mut Token, by in 0 to 9):\n    t.n :: by\n\nswap(a mut Token, b mut Token):\n    held := a\n    a :: b\n    b :: held\n\nclear(pair mut [Token; 2]) in 0 to 9:\n    3\n\ngeneric(item Type, t ref item, extra in 0 to 9) in 0 to 9: extra\n\n";

fn check(function: &str) -> Result<(), SourceCheckError> {
    let text = format!("{TOKEN}{function}");
    let file = parser::parse_strict(&text).unwrap_or_else(|error| panic!("{error:?}\n{text}"));
    check_file(&file, Limits::default()).map(|_| ())
}

fn accepted(functions: &[&str]) {
    for function in functions {
        assert_eq!(check(function), Ok(()), "{function}");
    }
}

fn refused(functions: &[&str], error: SourceCheckError) {
    for function in functions {
        assert_eq!(check(function), Err(error), "{function}");
    }
}

#[test]
fn an_element_of_a_borrowed_array_is_lent() {
    accepted(&[
        "g(pair ref [Token; 2]) in 0 to 18:\n    look(pair.[0]) + look(pair.[1])\n",
        "g(pair mut [Token; 2]) in 0 to 18:\n    look(pair.[0]) + look(pair.[0])\n",
        "g(pair ref [Token; 2], i in 0 to 1) in 0 to 9:\n    look(pair.[i])\n",
        "g(pair ref [Token; 2], i in 0 to 1) in 0 to 18:\n    both(pair.[i], pair.[0])\n",
        "g(pair [Token; 2]) [Token; 2]:\n    h ref [Token; 2] := pair\n    s := look(h.[1])\n    pair\n",
        "Holder has\n    pair [Token; 2]\n\ng(h ref Holder, i in 0 to 1) in 0 to 18:\n    look(h.pair.[0]) + look(h.pair.[i])\n",
        "g(count in 1 to 9, all ref [Token; count]) in 0 to 9:\n    look(all.[0])\n",
        "g(item Type, all ref [item; 2]) in 0 to 9:\n    generic(all.[0], 3)\n",
    ]);
}

#[test]
fn an_owned_array_still_holds_what_it_lent() {
    accepted(&[
        "g(pair [Token; 2]) in 0 to 9:\n    seen := look(pair.[0])\n    end_both(pair)\n    seen\n",
        "g(pair [Token; 2], i in 0 to 1) in 0 to 9:\n    seen := look(pair.[i])\n    end_both(pair)\n    seen\n",
        "g(pair [Token; 2]) in 0 to 18:\n    seen := both(pair.[0], pair.[0])\n    end_both(pair)\n    seen\n",
        "g(pair [Token; 2]) in 0 to 9:\n    finish(pair.[0])\n    seen := look(pair.[1])\n    finish(pair.[1])\n    seen\n",
        "g(pair [Token; 2]) in 0 to 18:\n    seen := weigh(pair.[0], use_up(pair.[1]))\n    finish(pair.[0])\n    seen\n",
    ]);
    refused(
        &[
            "g(pair [Token; 2]) in 0 to 9:\n    look(pair.[0])\n",
            "g(pair [Token; 2]) in 0 to 9:\n    seen := look(pair.[0])\n    finish(pair.[1])\n    seen\n",
        ],
        SourceCheckError::Unconsumed,
    );
}

#[test]
fn an_element_that_is_gone_is_not_lent() {
    refused(
        &[
            "g(pair [Token; 2]) in 0 to 9:\n    finish(pair.[0])\n    seen := look(pair.[0])\n    finish(pair.[1])\n    seen\n",
            "g(pair [Token; 2], i in 0 to 1) in 0 to 9:\n    finish(pair.[0])\n    seen := look(pair.[i])\n    finish(pair.[1])\n    seen\n",
            "g(pair [Token; 2]) in 0 to 9:\n    end_both(pair)\n    look(pair.[0])\n",
        ],
        SourceCheckError::UseAfterMove,
    );
}

/// The call reads what it was lent after every argument is worked out.
#[test]
fn a_later_argument_may_not_use_up_what_was_lent() {
    refused(
        &[
            "g(t Token) in 0 to 18:\n    weigh(t, use_up(t))\n",
            "g(pair [Token; 2]) in 0 to 18:\n    seen := weigh(pair.[0], use_up(pair.[0]))\n    finish(pair.[1])\n    seen\n",
            "g(pair [Token; 2]) in 0 to 18:\n    weigh(pair.[0], use_both(pair))\n",
            "g(pair [Token; 2], i in 0 to 1) in 0 to 18:\n    seen := weigh(pair.[i], use_up(pair.[0]))\n    finish(pair.[1])\n    seen\n",
            "g(t Token) in 0 to 9:\n    generic(t, use_up(t))\n",
        ],
        SourceCheckError::UseAfterMove,
    );
}

#[test]
fn an_index_is_proved_and_the_parameter_type_still_decides() {
    assert!(check("g(pair ref [Token; 2], i in 0 to 2) in 0 to 9:\n    look(pair.[i])\n").is_err());
    assert!(check("g(pair ref [Token; 2]) in 0 to 9:\n    look(pair.[2])\n").is_err());
    refused(
        &[
            "g(pair ref [Token; 2]) in 0 to 9:\n    use_up(pair.[0])\n",
            "g(pair ref [Token; 2], i in 0 to 1) in 0 to 9:\n    use_up(pair.[i])\n",
        ],
        SourceCheckError::MoveOutOfBorrow,
    );
}

#[test]
fn a_borrow_handed_back_is_of_the_array() {
    accepted(&[
        "g(pair ref [Token; 2]) in 0 to 9:\n    p ref Token := peek(pair.[0])\n    look(p)\n",
        "g(pair ref [Token; 2], i in 0 to 1) in 0 to 9:\n    p ref Token := peek(pair.[i])\n    look(p)\n",
        "g(pair ref [Token; 2]) in 0 to 9:\n    look(peek(pair.[0]))\n",
        "g(pair ref [Token; 2]) ref Token:\n    peek(pair.[0])\n",
    ]);
    // An array held here stays whole while an element of it is borrowed.
    refused(
        &[
            "g(pair [Token; 2]) in 0 to 9:\n    p ref Token := peek(pair.[0])\n    end_both(pair)\n    look(p)\n",
            "g(pair [Token; 2], i in 0 to 1) in 0 to 9:\n    p ref Token := peek(pair.[i])\n    end_both(pair)\n    look(p)\n",
        ],
        SourceCheckError::BorrowConflict,
    );
}

#[test]
fn a_mut_borrow_of_an_element_held_here_changes_it_in_place() {
    for index in ["0", "i"] {
        let g = |then: &str| {
            let head = "g(given [Token; 2], i in 0 to 1) in 0 to 9:\n    pair: given\n";
            format!("{head}    p mut Token: pair.[{index}]\n    add(p, 3)\n{then}")
        };
        accepted(&[&g("    end_both(pair)\n    1\n")]);
        refused(&[&g("    1\n")], SourceCheckError::Unconsumed);
        refused(
            &[
                &g("    seen := look(pair.[1])\n    add(p, 3)\n    end_both(pair)\n    seen\n"),
                &g("    end_both(pair)\n    look(p)\n"),
            ],
            SourceCheckError::BorrowConflict,
        );
    }
}

#[test]
fn an_element_is_changed_where_it_is() {
    accepted(&[
        "g(pair mut [Token; 2]):\n    add(pair.[0], 3)\n    add(pair.[1], 4)\n",
        "g(pair mut [Token; 2], i in 0 to 1):\n    add(pair.[i], 3)\n",
        "g(pair mut [Token; 2]) in 0 to 9:\n    renew(pair.[0])\n",
        "g(given [Token; 2]) in 0 to 9:\n    pair: given\n    seen := renew(pair.[1])\n    end_both(pair)\n    seen\n",
        "g(given [Token; 2], i in 0 to 1) in 0 to 9:\n    pair: given\n    seen := renew(pair.[i])\n    end_both(pair)\n    seen\n",
        "g(given [Token; 2]) in 0 to 9:\n    pair: given\n    finish(pair.[0])\n    seen := renew(pair.[1])\n    finish(pair.[1])\n    seen\n",
        "g(given [Token; 2]):\n    pair: given\n    swap(pair.[0], pair.[1])\n    end_both(pair)\n",
        "g(pair mut [Token; 2]) in 0 to 9:\n    seen := look(pair.[0])\n    add(pair.[0], seen)\n    look(pair.[0])\n",
        "g(pair mut [Token; 2]) in 0 to 18:\n    weigh(pair.[0], bump(pair.[1]))\n",
        "g(pair mut [Token; 2]):\n    add(pair.[0], look(pair.[0]))\n",
        "Holder has\n    pair [Token; 2]\n\ng(h mut Holder, i in 0 to 1):\n    add(h.pair.[0], 3)\n    add(h.pair.[i], 3)\n",
        "g(given [Token; 2]):\n    pair: given\n    for i in 0 to 1 do\n        add(pair.[i], i)\n        add(pair.[0], i)\n    end_both(pair)\n",
    ]);
}

#[test]
fn a_changed_element_is_still_owed() {
    refused(
        &[
            "g(given [Token; 2]) in 0 to 9:\n    pair: given\n    renew(pair.[0])\n",
            "g(given [Token; 2]) in 0 to 9:\n    pair: given\n    seen := renew(pair.[0])\n    finish(pair.[1])\n    seen\n",
            "g(given [Token; 2], i in 0 to 1) in 0 to 9:\n    pair: given\n    seen := renew(pair.[i])\n    finish(pair.[1])\n    seen\n",
        ],
        SourceCheckError::Unconsumed,
    );
    refused(
        &[
            "g(given [Token; 2]) in 0 to 9:\n    pair: given\n    finish(pair.[0])\n    seen := renew(pair.[0])\n    finish(pair.[1])\n    seen\n",
            "g(given [Token; 2], i in 0 to 1) in 0 to 9:\n    pair: given\n    finish(pair.[0])\n    seen := renew(pair.[i])\n    finish(pair.[1])\n    seen\n",
        ],
        SourceCheckError::UseAfterMove,
    );
}

/// What was known of an element a call may have changed is not known after it.
#[test]
fn a_changed_element_is_forgotten() {
    let after = |call: &str, element: &str| {
        format!(
            "g(i in 0 to 1) in 0 to 2:\n    pair: [Token(n: 1), Token(n: 2)]\n    done := {call}\n    pair.[{element}] is Token(n)\n    pair.[{}] is Token(other)\n    n\n",
            if element == "0" { "1" } else { "0" }
        )
    };
    assert_eq!(check(&after("1", "0")), Ok(()));
    assert_eq!(check(&after("bump(pair.[1])", "0")), Ok(()));
    assert!(check(&after("bump(pair.[0])", "0")).is_err());
    assert!(check(&after("bump(pair.[i])", "0")).is_err());
    assert!(check(&after("bump(pair.[i])", "1")).is_err());
}

#[test]
fn only_an_array_that_may_change_lends_a_mut_element() {
    refused(
        &["g(pair ref [Token; 2]) in 0 to 9:\n    bump(pair.[0])\n"],
        SourceCheckError::BorrowConflict,
    );
    refused(
        &[
            "g(pair [Token; 2]) in 0 to 9:\n    seen := bump(pair.[0])\n    end_both(pair)\n    seen\n",
        ],
        SourceCheckError::Immutable,
    );
}

/// The call reads what it was lent, and writes it back, after every argument is worked out: a
/// change made between would be lost, and a value put there with it.
#[test]
fn a_later_argument_may_not_change_what_was_lent() {
    refused(
        &[
            "g(t mut Token):\n    add(t, renew(t))\n",
            "g(t mut Token) in 0 to 18:\n    weigh(t, renew(t))\n",
            "g(pair mut [Token; 2]):\n    add(pair.[0], renew(pair.[0]))\n",
            "g(pair mut [Token; 2], i in 0 to 1):\n    add(pair.[0], renew(pair.[i]))\n",
            "g(pair mut [Token; 2], i in 0 to 1):\n    add(pair.[i], renew(pair.[1]))\n",
            "g(pair mut [Token; 2]):\n    add(pair.[0], clear(pair))\n",
            "g(pair mut [Token; 2]) in 0 to 18:\n    weigh(pair.[0], renew(pair.[0]))\n",
            "g(pair mut [Token; 2], i in 0 to 1):\n    swap(pair.[0], pair.[i])\n",
            "g(pair mut [Token; 2]):\n    swap(pair.[0], pair.[0])\n",
        ],
        SourceCheckError::BorrowConflict,
    );
    accepted(&[
        "Two has\n    a Token\n    b Token\n\ng(two mut Two):\n    add(two.a, renew(two.b))\n",
        "g(pair mut [Token; 2]):\n    add(pair.[0], renew(pair.[1]))\n",
        "g(t mut Token):\n    first := renew(t)\n    add(t, first)\n",
    ]);
}

/// A function whose body is checked while an argument is worked out writes its own places.
#[test]
fn a_callee_that_writes_a_place_of_the_same_name_changes_nothing_here() {
    accepted(&[
        "g(t mut Token, u mut Token, v ref Token):\n    add(t, inner(u, v))\n\ninner(item Type, t mut Token, extra ref item) in 0 to 9:\n    renew(t)\n",
        "inner(item Type, t mut Token, extra ref item) in 0 to 9:\n    renew(t)\n\ng(t mut Token, u mut Token, v ref Token) in 0 to 18:\n    weigh(t, inner(u, v))\n",
        "g(t mut Token, u mut Token):\n    add(t, later(u))\n\nlater(t mut Token) in 0 to 9:\n    renew(t)\n",
        "g(t mut Token, u mut Token):\n    add(t, 3)\n    add(u, renew(t))\n    add(t, renew(u))\n",
    ]);
}

/// A row of an array of arrays is lent as a place too, and a call may not change it early.
#[test]
fn a_row_lent_to_a_call_is_not_changed_by_a_later_argument() {
    let rows = |body: &str| {
        format!(
            "fill(row mut [0 to 9; 2]) in 0 to 9:\n    row.[0] :: 5\n    1\n\nput(row mut [0 to 9; 2], n in 0 to 9):\n    row.[1] :: n\n\ng(grid mut [[0 to 9; 2]; 2], i in 0 to 1):\n    {body}\n"
        )
    };
    accepted(&[&rows("put(grid.[0], 3)")]);
    refused(
        &[
            &rows("put(grid.[0], fill(grid.[0]))"),
            &rows("put(grid.[0], fill(grid.[i]))"),
        ],
        SourceCheckError::BorrowConflict,
    );
}
