//! A slot of an owned array that was moved out may be filled again. The array then owes that
//! value as it did the first one, and nothing it still holds is written over.
use typecheck::{Limits, SourceCheckError, check_file};

const TOKEN: &str = "Token has\n    n in 0 to 9\n    end(self):\n        self is Token(n)\n        return\n\nfinish(token Token):\n    token.end\n    return\n\nmake() Token: Token(n: 1)\n\nrenew(old Token) Token:\n    old.end\n    make()\n\nend_both(pair [Token; 2]):\n    finish(pair.[0])\n    finish(pair.[1])\n    return\n\nmerge(pair [Token; 2]) Token:\n    end_both(pair)\n    make()\n\n";

fn body(lines: &str) -> Result<(), SourceCheckError> {
    let body: String = lines.lines().map(|line| format!("    {line}\n")).collect();
    let text =
        format!("{TOKEN}f(n in 0 to 9, given [Token; 2]):\n    pair: given\n{body}    return\n");
    let file = parser::parse_strict(&text).unwrap_or_else(|error| panic!("{error:?}\n{text}"));
    check_file(&file, Limits::default()).map(|_| ())
}

#[test]
fn a_moved_out_slot_is_filled_again() {
    for lines in [
        "finish(pair.[0])\npair.[0] :: make()\nend_both(pair)",
        "finish(pair.[1])\npair.[1] :: make()\nend_both(pair)",
        "finish(pair.[0])\nfinish(pair.[1])\npair.[0] :: make()\npair.[1] :: make()\nend_both(pair)",
        "finish(pair.[0])\nfinish(pair.[1])\npair.[0] :: make()\nfinish(pair.[0])",
        "first: pair.[0]\npair.[0] :: pair.[1]\npair.[1] :: first\nend_both(pair)",
        "pair.[0] :: renew(pair.[0])\nend_both(pair)",
        "finish(pair.[0])\nspare: make()\npair.[0] :: spare\nend_both(pair)",
        "finish(pair.[0])\npair.[0] :: pair.[1]\nfinish(pair.[0])",
        "for i in 0 to 3 do\n    finish(pair.[0])\n    pair.[0] :: make()\nend_both(pair)",
        "when n = 1\n    finish(pair.[0])\n    pair.[0] :: make()\nend_both(pair)",
    ] {
        assert_eq!(body(lines), Ok(()), "{lines}");
    }
}

#[test]
fn a_refilled_slot_is_owed_again() {
    for lines in [
        "finish(pair.[0])\npair.[0] :: make()",
        "finish(pair.[0])\npair.[0] :: make()\nfinish(pair.[1])",
        "finish(pair.[0])\nfinish(pair.[1])\npair.[0] :: make()",
        "finish(pair.[0])\nfinish(pair.[1])\npair.[1] :: make()",
        "finish(pair.[0])\nfinish(pair.[1])\npair.[0] :: make()\npair.[1] :: make()\nfinish(pair.[1])",
        "finish(pair.[0])\npair.[0] :: make()\ntaken: pair.[0]\nfinish(pair.[1])",
        "end_both(pair)\nother: [make(), make()]\nfinish(other.[0])\nfinish(other.[1])\nother.[0] :: make()",
    ] {
        assert_eq!(body(lines), Err(SourceCheckError::Unconsumed), "{lines}");
    }
}

#[test]
fn a_held_value_is_never_written_over() {
    for lines in [
        "pair.[0] :: make()\nend_both(pair)",
        "finish(pair.[1])\npair.[0] :: make()\nfinish(pair.[0])",
        "finish(pair.[0])\npair.[0] :: make()\npair.[0] :: make()\nend_both(pair)",
    ] {
        assert_eq!(
            body(lines),
            Err(SourceCheckError::OverwriteLinear),
            "{lines}"
        );
    }
}

#[test]
fn an_array_with_a_hole_or_already_given_away_is_not_used() {
    for lines in [
        "finish(pair.[0])\nend_both(pair)",
        "end_both(pair)\npair.[0] :: make()",
        "finish(pair.[0])\nfinish(pair.[1])\npair.[0] :: make()\nend_both(pair)",
        "pair.[0] :: merge(pair)",
        "finish(pair.[0])\nspare: make()\npair.[0] :: spare\nfinish(spare)\nend_both(pair)",
        "finish(pair.[0])\npair.[0] :: pair.[1]\nend_both(pair)",
    ] {
        assert_eq!(body(lines), Err(SourceCheckError::UseAfterMove), "{lines}");
    }
}

#[test]
fn a_refill_on_some_paths_only_is_refused() {
    for lines in [
        "finish(pair.[0])\nwhen n = 1\n    pair.[0] :: make()\nend_both(pair)",
        "finish(pair.[0])\nfor i in 0 to 3 do\n    pair.[0] :: make()\nend_both(pair)",
        "for i in 0 to 3 do\n    finish(pair.[0])\nend_both(pair)",
    ] {
        assert!(body(lines).is_err(), "{lines}");
    }
}

/// Whoever lent the array still ends every value in it, so one taken out of it would be ended
/// twice.
#[test]
fn a_borrowed_array_keeps_its_elements() {
    for function in [
        "g(pair ref [Token; 2]):\n    finish(pair.[0])\n    return\n",
        "g(pair mut [Token; 2]):\n    finish(pair.[0])\n    return\n",
        "g(pair ref (Token, Token)):\n    finish(pair.0)\n    return\n",
        "g(pair ref [Token; 2]) Token:\n    pair.[0]\n",
        "g(pair [Token; 2]) [Token; 2]:\n    p: pair\n    h mut [Token; 2]: p\n    finish(h.[0])\n    p\n",
    ] {
        let file = parser::parse_strict(&format!("{TOKEN}{function}")).unwrap();
        assert_eq!(
            check_file(&file, Limits::default()).map(|_| ()),
            Err(SourceCheckError::MoveOutOfBorrow),
            "{function}"
        );
    }
    let lent = "look(t ref Token) in 0 to 9: t.n\n\ng(pair ref [Token; 2]) in 0 to 9:\n    first ref Token := pair.[0]\n    look(first)\n";
    let file = parser::parse_strict(&format!("{TOKEN}{lent}")).unwrap();
    assert!(check_file(&file, Limits::default()).is_ok());
}
