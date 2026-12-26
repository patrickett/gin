//! Values an expression has made but not yet named hold their loans: two of them may not be lent
//! overlapping places, and a place they borrow is neither moved nor ended before they are used.
use typecheck::{Limits, SourceCheckError, check_file};

const BASE: &str = "\
#unrestricted
Byte is in 0 to 255

Token has
    n in 0 to 9
    end(self) in 0 to 9:
        self is Token(n)
        n

Duo has
    x Token
    y Token
    end(self) in 0 to 9:
        self is Duo(x, y)
        a: x.end
        y.end

Two has
    a mut [Byte; 4]
    b mut [Byte; 4]

One has
    a mut Token

Look has
    a ref Token

Pair has
    a mut Token
    b mut Token

Mixed has
    a mut Token
    b ref Token

Looks has
    a ref Token
    b ref Token

Ones has
    a One
    b One

Cut has
    n in 0 to 1000
    front mut [Byte; n]
    m in 0 to 1000
    back mut [Byte; m]

Choice is .Both(Pair) or .None

keep(a One, b One) in 0 to 1: 0
with(a One, b mut Token) in 0 to 1: 0
seen(a One, b ref Token) in 0 to 1: 0
wrap(t mut Token) One: One(a: t)

";

fn check(tail: &str) -> Result<(), SourceCheckError> {
    let file = parser::parse_strict(&format!("{BASE}{tail}")).expect("strict loan fixture");
    check_file(&file, Limits::default()).map(|_| ())
}

#[test]
fn overlapping_loans_within_one_expression_are_refused() {
    for (name, tail) in [
        ("record param", "f(x mut Token) Pair: Pair(a: x, b: x)\n"),
        (
            "record local",
            "f() in 0 to 9:\n    x: Token(n: 1)\n    p: Pair(a: x, b: x)\n    p is Pair(a, b)\n    x.end\n",
        ),
        ("mut and ref", "f(x mut Token) Mixed: Mixed(a: x, b: x)\n"),
        (
            "slice same",
            "f(x mut [Byte; 9]) Two: Two(a: x.[0; 4], b: x.[0; 4])\n",
        ),
        (
            "slice overlap",
            "f(x mut [Byte; 9]) Two: Two(a: x.[0; 4], b: x.[3; 4])\n",
        ),
        (
            "nested",
            "f(x mut Token) Ones: Ones(a: One(a: x), b: One(a: x))\n",
        ),
        (
            "nested local",
            "f() in 0 to 9:\n    x: Token(n: 1)\n    p: Ones(a: One(a: x), b: One(a: x))\n    p is Ones(a, b)\n    x.end\n",
        ),
        (
            "tuple",
            "f() in 0 to 9:\n    x: Token(n: 1)\n    p: (One(a: x), One(a: x))\n    q: p.0\n    x.end\n",
        ),
        (
            "call two made",
            "f(x mut Token) in 0 to 1: keep(One(a: x), One(a: x))\n",
        ),
        (
            "call made and place",
            "f(x mut Token) in 0 to 1: with(One(a: x), x)\n",
        ),
        (
            "call made and ref",
            "f(x mut Token) in 0 to 1: seen(One(a: x), x)\n",
        ),
        (
            "call results",
            "f(x mut Token) in 0 to 1: keep(wrap(x), wrap(x))\n",
        ),
        (
            "whole and field",
            "f(d mut Duo) in 0 to 1: 0\nPart has\n    a mut Duo\n    b mut Token\nh(d mut Duo) Part: Part(a: d, b: d.x)\n",
        ),
        (
            "variant",
            "f(x mut Token) Choice: Choice.Both(Pair(a: x, b: x))\n",
        ),
        (
            "cut overlap",
            "f(n in 10 to 1000, x mut [Byte; n]) Cut: Cut(n: 4, front: x.[0; 4], m: n - 3, back: x.[3; n - 3])\n",
        ),
        (
            "cut unknown",
            "f(n in 10 to 1000, i in 0 to 9, x mut [Byte; n]) Cut: Cut(n: 4, front: x.[0; 4], m: 1, back: x.[i; 1])\n",
        ),
        (
            "move and lend",
            "f() in 0 to 9:\n    x: Token(n: 1)\n    keep(One(a: x), One(a: x))\n    x.end\n",
        ),
        (
            "lent then made",
            "g(a mut Token, b One) in 0 to 1: 0\nf(x mut Token) in 0 to 1: g(x, One(a: x))\n",
        ),
        (
            "ref then made",
            "g(a ref Token, b One) in 0 to 1: 0\nf(x mut Token) in 0 to 1: g(x, One(a: x))\n",
        ),
        (
            "generic call",
            "g(t Type, a mut t, b One) in 0 to 1: 0\nf(x mut Token) in 0 to 1: g(Token, x, One(a: x))\n",
        ),
        (
            "ended while held",
            "Held has\n    v One\n    n in 0 to 9\nf() in 0 to 9:\n    x: Token(n: 1)\n    h: Held(v: One(a: x), n: x.end)\n    h.n\n",
        ),
        (
            "handle parts",
            "f(x mut [Byte; 9]) in 0 to 1:\n    h mut [Byte; 9]: x\n    p: Two(a: h.[0; 4], b: h.[3; 4])\n    0\n",
        ),
        (
            "handle part whole",
            "W has\n    a mut [Byte; 4]\n    b mut [Byte; 9]\nf(x mut [Byte; 9]) in 0 to 1:\n    h mut [Byte; 9]: x\n    p: W(a: h.[0; 4], b: h)\n    0\n",
        ),
        (
            "view field twice",
            "f(t mut Two) Two: Two(a: t.a, b: t.a)\n",
        ),
        (
            "local parts",
            "f() in 0 to 255:\n    x [Byte; 9]: [1, 2, 3, 4, 5, 6, 7, 8, 9]\n    t: Two(a: x.[0; 4], b: x.[3; 4])\n    t is Two(a, b)\n    a.[0] :: 1\n    a.[0]\n",
        ),
        (
            "part of part",
            "f(x mut [Byte; 9]) Two: Two(a: x.[0; 8].[0; 4], b: x.[2; 7].[0; 4])\n",
        ),
        (
            "third overlaps",
            "Tri has\n    a mut [Byte; 2]\n    b mut [Byte; 2]\n    c mut [Byte; 2]\nf() in 0 to 255:\n    x [Byte; 9]: [1, 2, 3, 4, 5, 6, 7, 8, 9]\n    t: Tri(a: x.[0; 2], b: x.[2; 2], c: x.[1; 2])\n    0\n",
        ),
        (
            "inferred call",
            "g(t Type, a mut t, b One) in 0 to 1: 0\nf(x mut Token) in 0 to 1: g(x, One(a: x))\n",
        ),
    ] {
        assert_eq!(check(tail), Err(SourceCheckError::BorrowConflict), "{name}");
    }
}

#[test]
fn a_handle_given_to_one_field_is_gone_for_the_next() {
    let tail = "f(x mut Token) in 0 to 1:\n    h mut Token: x\n    p: Pair(a: h, b: h)\n    0\n";
    assert_eq!(check(tail), Err(SourceCheckError::UseAfterMove));
}

#[test]
fn loans_proved_apart_or_only_read_are_accepted() {
    for (name, tail) in [
        (
            "handle parts",
            "f(x mut [Byte; 9]) in 0 to 1:\n    h mut [Byte; 9]: x\n    p: Two(a: h.[0; 4], b: h.[4; 4])\n    0\n",
        ),
        ("view fields", "f(t mut Two) Two: Two(a: t.a, b: t.b)\n"),
        (
            "local parts",
            "f() in 0 to 255:\n    x [Byte; 9]: [1, 2, 3, 4, 5, 6, 7, 8, 9]\n    t: Two(a: x.[0; 4], b: x.[4; 4])\n    t is Two(a, b)\n    a.[0] :: 1\n    a.[0]\n",
        ),
        (
            "two refs parts",
            "R has\n    a ref [Byte; 4]\n    b ref [Byte; 4]\nf(x ref [Byte; 9]) R: R(a: x.[0; 4], b: x.[2; 4])\n",
        ),
        (
            "count then lend",
            "g(a mut Token, n in 0 to 1) in 0 to 1: n\nn(o One) in 0 to 1: 0\nf(x mut Token) in 0 to 1: g(x, n(One(a: x)))\n",
        ),
        (
            "split result",
            "split(x mut [Byte; 9]) Two: Two(a: x.[0; 4], b: x.[4; 4])\nf(x mut [Byte; 9]) Two:\n    t: split(x)\n    t is Two(a, b)\n    Two(a: b, b: a)\n",
        ),
        ("two refs", "f(x ref Token) Looks: Looks(a: x, b: x)\n"),
        (
            "two refs local",
            "f() in 0 to 9:\n    x: Token(n: 1)\n    p: Looks(a: x, b: x)\n    p is Looks(a, b)\n    x.end\n",
        ),
        ("two fields", "f(d mut Duo) Pair: Pair(a: d.x, b: d.y)\n"),
        (
            "two places",
            "f(x mut Token, y mut Token) Pair: Pair(a: x, b: y)\n",
        ),
        (
            "slices apart",
            "f(x mut [Byte; 9]) Two: Two(a: x.[0; 4], b: x.[4; 4])\n",
        ),
        (
            "slices apart swapped",
            "f(x mut [Byte; 9]) Two: Two(a: x.[5; 4], b: x.[1; 4])\n",
        ),
        (
            "cut",
            "f(n in 10 to 1000, x mut [Byte; n]) Cut: Cut(n: 4, front: x.[0; 4], m: n - 4, back: x.[4; n - 4])\n",
        ),
        (
            "cut at i",
            "f(n in 10 to 1000, i in 0 to 9, x mut [Byte; n]) Cut: Cut(n: i, front: x.[0; i], m: n - i, back: x.[i; n - i])\n",
        ),
        (
            "one at a time",
            "f() in 0 to 9:\n    x: Token(n: 1)\n    y: Token(n: 2)\n    a: keep(One(a: x), One(a: y))\n    b: y.end\n    x.end\n",
        ),
        (
            "made then used",
            "f() in 0 to 9:\n    x: Token(n: 1)\n    p: One(a: x)\n    y: Token(n: 2)\n    q: with(p, y)\n    b: y.end\n    x.end\n",
        ),
    ] {
        assert_eq!(check(tail), Ok(()), "{name}");
    }
}

#[test]
fn a_call_writes_through_the_arguments_it_was_given() {
    let rows = "set(row mut [Byte; 2]):\n    row.[1] :: 77\n    return\n\
        f(n in 0 to 1) in 0 to 255:\n    grid [[Byte; 2]; 2]: [[1, 2], [3, 4]]\n    set(grid.[n])\n    grid.[0].[1]\n";
    assert_eq!(check(rows), Ok(()));
    let counted = "set(row mut [Byte; 2], v in 0 to 9):\n    row.[1] :: v\n    return\n\
        f(n in 0 to 1) in 0 to 255:\n    grid [[Byte; 2]; 9]: [[0; 2]; 9]\n    for i in 0 to 8 do\n        set(grid.[i], i)\n    grid.[n].[1]\n";
    assert_eq!(check(counted), Ok(()));
    let held = "Kept has\n    a mut [Byte; 4]\n    n in 0 to 1\n\
        set(x mut [Byte; 9]) in 0 to 1:\n    x.[1] :: 77\n    0\n\
        f(x mut [Byte; 9]) Kept: Kept(a: x.[0; 4], n: set(x))\n";
    assert_eq!(check(held), Err(SourceCheckError::BorrowConflict));
}
