//! Texts and constant arrays where they are kept: lent as views of any length, compared at run
//! time, and made anew in each pass of a loop.
#[path = "support/package.rs"]
mod support;
use std::process::Command;

const TYPES: &str = "\
#unrestricted
Byte is in 0 to 255

Words has
    len in 0 to 255
    data ref [Byte; len]

last(w ref Words) Byte:
    when w.len < 1
        return 0
    w.data.[w.len - 1]

";

/// Each program's `start(n)`, as the exit status for 0, 3 and 9.
fn check(programs: &[(&str, [i32; 3])]) {
    for (source, expected) in programs {
        let directory = tempfile::tempdir().unwrap();
        let package = directory.path().join("app");
        let source = format!("{TYPES}{source}");
        support::write_program(&package, "app", &source);
        let program = directory.path().join("program");
        let built = Command::new(env!("CARGO_BIN_EXE_ginc"))
            .args(["--emit", "exe", "--output"])
            .arg(&program)
            .arg(&package)
            .output()
            .unwrap();
        assert!(built.status.success(), "{source}\n{built:?}");
        let statuses = [0, 3, 9].map(|n| support::status(&program, n));
        assert_eq!(statuses, expected.map(Some), "{source}");
    }
}

#[test]
fn a_view_holds_a_text_of_any_length() {
    check(&[
        (
            r"word(n in 0 to 9) Words:
    when n < 2
        return Words(len: 5, data: 'hello')
    when n < 5
        return Words(len: 2, data: 'hi')
    Words(len: 0, data: '')
#entry
start(n in 0 to 9) in 0 to 255:
    w: word(n)
    last(w)
",
            [111, 105, 0],
        ),
        (
            r"hi [Byte; 2] := 'hi'
hello [Byte; 5] := 'hello'
word(n in 0 to 9) Words: when n < 2 then Words(len: 5, data: hello) else Words(len: 2, data: hi)
#entry
start(n in 0 to 9) in 0 to 255:
    w: word(n)
    last(w)
",
            [111, 105, 105],
        ),
        (
            r"word(n in 0 to 9) Words: when n < 2 then Words(len: 0, data: '') else Words(len: 2, data: 'hi')
#entry
start(n in 0 to 9) in 0 to 255:
    w: word(n)
    last(w)
",
            [0, 105, 105],
        ),
        (
            r"hello [Byte; 5] := 'hello'
#entry
start(n in 0 to 9) in 0 to 255:
    m in 0 to 4: when n > 4 then 4 else n
    w: Words(len: m, data: hello.[0; m])
    last(w)
",
            [0, 108, 108],
        ),
        (
            r"#entry
start(n in 0 to 9) in 0 to 255:
    a [Byte; 2]: 'hi'
    when n = 3
        a.[1] :: 7
    w: Words(len: 2, data: a)
    last(w)
",
            [105, 7, 105],
        ),
        (
            r"word(n in 0 to 9) Words:
    when n < 2
        return Words(len: 5, data: 'hello')
    Words(len: 2, data: 'hi')
#entry
start(n in 0 to 9) in 0 to 255:
    w: word(n)
    last(w)
",
            [111, 105, 105],
        ),
        (
            r"word(n in 0 to 9, a ref [Byte; 5], b ref [Byte; 5]) Words:
    when n < 2
        return Words(len: 5, data: a.[0; 5])
    Words(len: 2, data: b.[0; 2])
#entry
start(n in 0 to 9) in 0 to 255:
    a [Byte; 5]: 'hello'
    w: word(n, a, a)
    last(w)
",
            [111, 101, 101],
        ),
        (
            r"size(m in 0 to 255, a ref [Byte; m], i in 0 to 9) Byte:
    when i >= m
        return 0
    a.[i]
#entry
start(n in 0 to 9) in 0 to 255:
    when n < 2
        return size('hello', n)
    size('0123456789', n)
",
            [104, 51, 57],
        ),
    ]);
}

#[test]
fn a_constant_array_is_read_from_where_it_is_kept() {
    check(&[
        (
            r"hi [Byte; 2] := 'hi'
get() ref [Byte; 2]: hi
lit() ref [Byte; 2]: 'yo'
#entry
start(n in 0 to 9) in 0 to 255:
    a ref [Byte; 2] := get()
    b ref [Byte; 2] := lit()
    when n < 2 then a.[1] else b.[1]
",
            [105, 111, 111],
        ),
        (
            r"#unrestricted
Wide is in 0 to 70000
table [Wide; 4] := [70000, 5, 260, 1]
#entry
start(n in 0 to 9) in 0 to 255:
    m in 0 to 3: when n > 3 then 3 else n
    got: table.[m]
    when got > 255 then 9 else got
",
            [9, 1, 1],
        ),
        (
            r"hello [Byte; 5] := 'hello'
#entry
start(n in 0 to 9) in 0 to 255:
    seen in 0 to 255: 0
    for k in 0 to n do
        i in 0 to 4: when k > 4 then 4 else k
        seen :: hello.[i]
    seen
",
            [104, 108, 111],
        ),
        (
            r"#unrestricted
Wide is in 0 to 70000
at(a ref [Wide; 2], i in 0 to 1) Wide: a.[i]
#entry
start(n in 0 to 9) in 0 to 255:
    got: at('hi', when n < 2 then 0 else 1)
    when got > 255 then 9 else got
",
            [104, 105, 105],
        ),
        (
            r"pick(n in 0 to 9, i in 0 to 1) Byte:
    when n < 2
        a [Byte; 2]: [1, 2]
        return a.[i]
    b [Byte; 2]: [3, 4]
    b.[i]
#entry
start(n in 0 to 9) in 0 to 255: pick(n, when n = 3 then 0 else 1)
",
            [2, 3, 4],
        ),
        (
            r"#unrestricted
Pair has
    a in 0 to 9
    b in 0 to 70000
pairs [Pair; 2] := [Pair(a: 1, b: 69999), Pair(a: 2, b: 7)]
#entry
start(n in 0 to 9) in 0 to 255:
    p: pairs.[when n < 2 then 0 else 1]
    when p.b = 69999 then p.a else 7
",
            [1, 7, 7],
        ),
    ]);
}

#[test]
fn texts_are_compared_at_run_time() {
    check(&[
        (
            r"width(n in 0 to 255, name ref [Byte; n]) Byte:
    when name is
        'wide' then 64
        'narrow' then 32
        'wido' then 1
        else 16
#entry
start(n in 0 to 9) in 0 to 255:
    when n < 2
        return width('wide')
    when n < 5
        return width('narrow')
    width('wid')
",
            [64, 32, 16],
        ),
        (
            r"word(n in 0 to 9) Words:
    when n < 2
        return Words(len: 5, data: 'hello')
    when n < 5
        return Words(len: 2, data: 'hi')
    Words(len: 0, data: '')
#entry
start(n in 0 to 9) in 0 to 255:
    w: word(n)
    when w.data is
        'hello' then 10
        'hi' then 20
        '' then 30
        else 40
",
            [10, 20, 30],
        ),
        (
            r"same(n in 0 to 255, a ref [Byte; n], m in 0 to 255, b ref [Byte; m]) in 1 to 2: when a = b then 1 else 2
#entry
start(n in 0 to 9) in 0 to 255:
    x [Byte; 3]: [97, 98, 99]
    x.[2] :: n + 90
    same(x, 'abc') * 20 + same(x, 'ab') * 4 + same('ab', 'ab')
",
            [49, 49, 29],
        ),
        (
            r"#entry
start(n in 0 to 9) in 0 to 255:
    x [Byte; 3]: 'ab]'
    x.[2] :: n + 90
    when x = 'ab]'
        return 5
    when not x = 'abc' then 6 else 7
",
            [6, 5, 7],
        ),
        (
            r"#unrestricted
Wide is in 0 to 70000
#entry
start(n in 0 to 9) in 0 to 255:
    x [Wide; 2]: [104, 0]
    x.[1] :: n + 102
    when x = 'hi' then 5 else 6
",
            [6, 5, 6],
        ),
        (
            r"#entry
start(n in 0 to 9) in 0 to 255:
    x [Byte; 1]: [n]
    y [Byte; 1]: [3]
    when x = y then 1 else 2
",
            [2, 1, 2],
        ),
        (
            r"#entry
start(n in 0 to 9) in 0 to 255:
    y [Byte; 3]: 'abc'
    y.[0] :: 120
    when y is
        'abc' then 1
        'xbc' then 2
        else 3
",
            [2, 2, 2],
        ),
    ]);
}

/// Worked out while compiling (`top`) and at run time alike.
#[test]
fn a_comparison_sees_what_the_array_held_then() {
    let compared = |first: &str| {
        format!(
            "    x [Byte; 2]: {first}\n    same in 0 to 9: when x = 'cb' then 1 else 2\n    x.[0] :: 99\n    again in 0 to 9: when x = 'cb' then 1 else 2\n    same * 3 + again\n"
        )
    };
    let known = format!(
        "seen() in 0 to 99:\n{}top := seen()\n\n#entry\nstart(n in 0 to 9) in 0 to 255: top + n\n",
        compared("'ab'")
    );
    let given = format!(
        "#entry\nstart(n in 0 to 9) in 0 to 255:\n{}",
        compared("[96 + n, 98]")
    );
    check(&[(&known, [7, 10, 16]), (&given, [7, 4, 7])]);
}

/// A constant is worked out in the order it is written, in a branch and through a view alike.
#[test]
fn a_read_comes_before_the_write_after_it() {
    check(&[
        (
            r"seen(k in 0 to 9) in 0 to 255:
    x [Byte; 2]: 'ab'
    got: when k > 3 then x.[0] else x.[1]
    x.[0] :: 3
    got
top := seen(5)
#entry
start(n in 0 to 9) in 0 to 255: top
",
            [97, 97, 97],
        ),
        (
            r"first(w ref Words) Byte: when w.len > 0 then w.data.[0] else 0
seen() in 0 to 255:
    x [Byte; 2]: 'ab'
    got: first(Words(len: 2, data: x))
    x.[0] :: 3
    got
top := seen()
#entry
start(n in 0 to 9) in 0 to 255: top
",
            [97, 97, 97],
        ),
        (
            r"is_ab(w ref Words) in 0 to 9: when w.data = 'ab' then 1 else 2
seen() in 0 to 99:
    x [Byte; 2]: 'ab'
    same: is_ab(Words(len: 2, data: x))
    x.[0] :: 3
    again: is_ab(Words(len: 2, data: x))
    same * 3 + again
top := seen()
#entry
start(n in 0 to 9) in 0 to 255: top + n
",
            [5, 8, 14],
        ),
        (
            r"seen() in 0 to 99:
    x [Byte; 2]: 'ab'
    same in 0 to 9: when x is
        'zz' then 3
        'ab' then 1
        else 2
    x.[0] :: 3
    again in 0 to 9: when x is
        'zz' then 3
        'ab' then 1
        else 2
    same * 3 + again
top := seen()
#entry
start(n in 0 to 9) in 0 to 255: top + n
",
            [5, 8, 14],
        ),
        (
            r"seen() in 0 to 99:
    x [Byte; 2]: 'ab'
    hits in 0 to 9: 0
    for at in 97 to 99 do
        x.[0] :: at
        when x = 'bb'
            hits :: at - 95
    hits
top := seen()
#entry
start(n in 0 to 9) in 0 to 255: top + n
",
            [3, 6, 12],
        ),
        (
            r"#unrestricted
Kind is .A or .B or .C
pick(k Kind, x ref [Byte; 2]) in 0 to 9: when k is
    .A then when x = 'ab' then 1 else 2
    .B then when x = 'cd' then 3 else 4
    .C then 5
#entry
start(n in 0 to 9) in 0 to 255: pick(when n < 2 then Kind.A else when n < 5 then Kind.B else Kind.C, 'cd')
",
            [2, 3, 5],
        ),
    ]);
}

#[test]
fn a_comparison_of_texts_stands_in_any_condition() {
    check(&[
        (
            r"#entry
start(n in 0 to 9) in 0 to 255:
    x [Byte; 1]: [n]
    count Byte: 0
    when x = '\t'
        count :: 1
    count
",
            [0, 0, 1],
        ),
        (
            r"#entry
start(n in 0 to 9) in 0 to 255:
    x [Byte; 1]: [n]
    count Byte: 0
    out Byte: when x is
        '\t' then 5
        else 6
    out
",
            [6, 6, 5],
        ),
        (
            r"#entry
start(n in 0 to 9) in 0 to 255:
    x: 'abc'
    y [Byte; 3]: 'abc'
    out Byte: 1
    when n > 2 and x = 'abc'
        y.[0] :: 50
    when y = 'abc' or n = 9
        out :: 2
    out
",
            [2, 1, 2],
        ),
        (
            r"#unrestricted
Level is .Debug = 'debug' or .Warn = 'warn' or .Info = 'info'
pick(n in 0 to 9) Level: when n < 2 then Level.Debug else when n < 5 then Level.Warn else Level.Info
#entry
start(n in 0 to 9) in 0 to 255:
    l: pick(n)
    when l is
        .Debug then 1
        .Warn then 2
        .Info then 3
",
            [1, 2, 3],
        ),
        (
            r"#unrestricted
Level is .Debug = 'debug' or .Warn = 'warn' or .Info = 'info'
pick(n in 0 to 9) Level: when n < 2 then Level.Debug else when n < 5 then Level.Warn else Level.Info
#entry
start(n in 0 to 9) in 0 to 255:
    l: pick(n)
    when l.value = 'warn' then 1 else 2
",
            [2, 1, 2],
        ),
        (
            r"#entry
start(n in 0 to 9) in 0 to 255:
    x: 'hey'
    i in 0 to 2: when n > 2 then 2 else n
    x.[i]
",
            [104, 121, 121],
        ),
    ]);
}

#[test]
fn each_pass_of_a_loop_makes_its_own_array() {
    check(&[
        (
            r"#entry
start(n in 0 to 9) in 0 to 255:
    total in 0 to 255: 0
    for at in 0 to 2 do
        x: [n, 2, 3]
        x.[0] :: at
        have: x.[0]
        when total < 100 and have < 100
            total :: total + have + 1
    total
",
            [6, 6, 6],
        ),
        (
            r"#entry
start(n in 0 to 9) in 0 to 255:
    total in 0 to 255: 0
    for at in 0 to 2 do
        x: [at, 1]
        for j in 0 to 1 do
            y: [x.[j], 5]
            have: y.[0]
            when total < 100 and have < 100
                total :: total + have
    total
",
            [6, 6, 6],
        ),
        (
            r"first(w ref [Byte; 2]) Byte: w.[0]
#entry
start(n in 0 to 9) in 0 to 255:
    count in 0 to 9: 0
    for at in 0 to 5 do
        when first([at, 1]) = n
            count :: at
    count
",
            [0, 3, 0],
        ),
        (
            r"#entry
start(n in 0 to 9) in 0 to 255:
    total in 0 to 255: 0
    for at in 0 to 2 do
        x [Byte; 3]: [7; 3]
        when x = [7, 7, 7]
            total :: when total < 100 then total + 1 else total
        x.[1] :: at
    total
",
            [3, 3, 3],
        ),
        (
            r"#entry
start(n in 0 to 9) in 0 to 255:
    x [Byte; 3]: [n; 3]
    x.[1] :: 9
    x.[2]
",
            [0, 3, 9],
        ),
        (
            r"find(m in 0 to 9) in 0 to 255:
    t: 'abc'
    for k in 0 to m do
        when t.[0] = 97
            return 5
    9
#entry
start(n in 0 to 9) in 0 to 255: find(n)
",
            [5, 5, 5],
        ),
        (
            r"find(m in 0 to 9) in 0 to 255:
    t: 'abc'
    for k in 1 to m do
        when t.[0] = 97
            return 5
    9
#entry
start(n in 0 to 9) in 0 to 255: find(n)
",
            [9, 5, 5],
        ),
        (
            r"f(n in 0 to 9) in 0 to 9: n
#entry
start(n in 0 to 9) in 0 to 255:
    _ := f(n)
    _ := f(n)
    1
",
            [1, 1, 1],
        ),
    ]);
}
