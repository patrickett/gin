//! Arrays of arrays: rows lie one after another, so a row is a place inside the array, indexed,
//! written, lent and compared where it lives.
#[path = "support/package.rs"]
mod support;
use std::path::Path;
use std::process::{Command, Output};

const TYPES: &str = "\
#unrestricted
Byte is in 0 to 255

";

fn build(directory: &Path, source: &str) -> Output {
    let package = directory.join("app");
    let start = "#entry\nstart(n in 0 to 9) in 0 to 255: run(n % 2)\n";
    support::write_program(&package, "app", &format!("{TYPES}{source}\n{start}"));
    Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "exe", "--output"])
        .arg(directory.join("program"))
        .arg(&package)
        .output()
        .unwrap()
}

/// Each program's `run(0)` and `run(1)`.
fn check(programs: &[(&str, [i32; 2])]) {
    for (source, expected) in programs {
        let directory = tempfile::tempdir().unwrap();
        let built = build(directory.path(), source);
        assert!(built.status.success(), "{source}\n{built:?}");
        let program = directory.path().join("program");
        let statuses = [0, 3].map(|n| support::status(&program, n));
        assert_eq!(statuses, expected.map(Some), "{source}");
    }
}

#[test]
fn an_index_reaches_into_a_row() {
    check(&[
        (
            r"run(n in 0 to 1) in 0 to 255:
    grid [[Byte; 2]; 2]: [[1, 2], [3, 4]]
    grid.[n].[1]
",
            [2, 4],
        ),
        (
            r"run(n in 0 to 1) in 0 to 255:
    grid [[Byte; 2]; 2]: [[1, 2], [3, 4]]
    grid.[1].[n]
",
            [3, 4],
        ),
        (
            r"get(grid ref [[Byte; 2]; 2], n in 0 to 1) Byte: grid.[n].[1]
run(n in 0 to 1) in 0 to 255:
    grid [[Byte; 2]; 2]: [[1, 2], [3, 4]]
    get(grid, n)
",
            [2, 4],
        ),
        (
            r"names [[Byte; 2]; 2] := ['hi', 'yo']
run(n in 0 to 1) in 0 to 255:
    names.[n].[1]
",
            [105, 111],
        ),
        (
            r"#unrestricted
Big is in 0 to 100000
run(n in 0 to 1) in 0 to 255:
    grid [[Big; 2]; 2]: [[1, 2], [3, 70000]]
    when grid.[1].[n] = 70000 then 5 else 6
",
            [6, 5],
        ),
        (
            r"#unrestricted
P has
    a in 0 to 255
    b in 0 to 70000
run(n in 0 to 1) in 0 to 255:
    g [[P; 2]; 2]: [[P(a: 1, b: 2), P(a: 3, b: 4)], [P(a: 5, b: 6), P(a: 7, b: 8)]]
    g.[n].[1].a
",
            [3, 7],
        ),
        (
            r"run(n in 0 to 1) in 0 to 255:
    cube [[[Byte; 2]; 3]; 2]: [[[1, 2], [3, 4], [5, 6]], [[7, 8], [9, 10], [11, 12]]]
    cube.[1].[n].[1] :: 60
    cube.[n].[1].[1]
",
            [4, 60],
        ),
        (
            r"pick(k in 1 to 64, words ref [[Byte; 2]; k]) Byte: words.[k - 1].[1]
run(n in 0 to 1) in 0 to 255: pick(['hi', 'yo', 'an'])
",
            [110, 110],
        ),
        (
            r"pick(k in 1 to 64, words ref [[Byte; 2]; k]) Byte: words.[k - 1].[1]
run(n in 0 to 1) in 0 to 255: pick([[1, 2], [3, 4]])
",
            [4, 4],
        ),
        (
            r"make(n in 0 to 1) [[Byte; 2]; 2]: [[n, 2], [3, 4]]
run(n in 0 to 1) in 0 to 255:
    g: make(n)
    g.[0].[0]
",
            [0, 1],
        ),
        (
            r"sum(m in 0 to 1) in 0 to 255:
    grid [[Byte; 2]; 2]: [[1, 2], [3, 4]]
    grid.[m].[0] :: 50
    grid.[0].[0]
k in 0 to 255 := sum(0)
run(n in 0 to 1) in 0 to 255: k
",
            [50, 50],
        ),
    ]);
}

#[test]
fn an_element_or_a_whole_row_is_written_in_place() {
    check(&[
        (
            r"run(n in 0 to 1) in 0 to 255:
    grid [[Byte; 2]; 2]: [[1, 2], [3, 4]]
    grid.[n].[0] :: 50
    grid.[0].[0]
",
            [50, 1],
        ),
        (
            r"run(n in 0 to 1) in 0 to 255:
    grid [[Byte; 2]; 2]: [[1, 2], [3, 4]]
    grid.[0] :: [90, 91]
    grid.[0].[n]
",
            [90, 91],
        ),
        (
            r"run(n in 0 to 1) in 0 to 255:
    grid [[Byte; 2]; 2]: [[1, 2], [3, 4]]
    grid.[n] :: [90, 91]
    grid.[0].[1]
",
            [91, 2],
        ),
        (
            r"run(n in 0 to 1) in 0 to 255:
    grid [[Byte; 2]; 2]: [[1, 2], [3, 4]]
    a [Byte; 2]: [5, 6]
    a.[n] :: 70
    grid.[1] :: a
    grid.[1].[0]
",
            [70, 5],
        ),
        (
            r"run(n in 0 to 1) in 0 to 255:
    cube [[[Byte; 2]; 3]; 2]: [[[1, 2], [3, 4], [5, 6]], [[7, 8], [9, 10], [11, 12]]]
    cube.[n].[2] :: [70, 71]
    cube.[1].[2].[1]
",
            [12, 71],
        ),
        (
            r"fill(g mut [[Byte; 2]; 2], n in 0 to 1):
    g.[n].[0] :: 88
    return
run(n in 0 to 1) in 0 to 255:
    grid [[Byte; 2]; 2]: [[1, 2], [3, 4]]
    fill(grid, n)
    grid.[0].[0]
",
            [88, 1],
        ),
        (
            r"run(n in 0 to 1) in 0 to 255:
    grid [[Byte; 3]; 4]: [[0; 3]; 4]
    for i in 0 to 3 do
        for j in 0 to 2 do
            grid.[i].[j] :: i * 10 + j
    grid.[3].[n]
",
            [30, 31],
        ),
        (
            r"run(n in 0 to 1) in 0 to 255:
    grid [[Byte; 2]; 2]: [[7; 2]; 2]
    grid.[n].[1] :: 9
    grid.[0].[1]
",
            [9, 7],
        ),
        (
            r"run(n in 0 to 1) in 0 to 255:
    grid [[Byte; 2]; 2]: [[1, 2], [3, 4]]
    grid.[n].[0] :: 50
    r: grid.[0]
    when r.[0] = 50 then 1 else 2
",
            [1, 2],
        ),
    ]);
}

#[test]
fn a_row_moved_out_or_in_is_apart_from_where_it_was() {
    check(&[
        (
            r"run(n in 0 to 1) in 0 to 255:
    grid [[Byte; 2]; 2]: [[1, 2], [3, 4]]
    row: grid.[0]
    row.[n]
",
            [1, 2],
        ),
        (
            r"run(n in 0 to 1) in 0 to 255:
    grid [[Byte; 2]; 2]: [[1, 2], [3, 4]]
    row: grid.[0]
    grid.[0] :: [90, 91]
    row.[n]
",
            [1, 2],
        ),
        (
            r"run(n in 0 to 1) in 0 to 255:
    grid [[Byte; 2]; 2]: [[1, 2], [3, 4]]
    row: grid.[0]
    grid.[0] :: [90, 91]
    grid.[0].[n]
",
            [90, 91],
        ),
        (
            r"run(n in 0 to 1) in 0 to 255:
    a [Byte; 2]: [1, 2]
    a.[n] :: 40
    grid [[Byte; 2]; 2]: [a, [3, 4]]
    grid.[0].[n]
",
            [40, 40],
        ),
    ]);
}

#[test]
fn a_row_is_lent_where_it_lives() {
    check(&[
        (
            r"last2(row ref [Byte; 2]) Byte: row.[1]
run(n in 0 to 1) in 0 to 255:
    grid [[Byte; 2]; 2]: [[1, 2], [3, 4]]
    last2(grid.[n])
",
            [2, 4],
        ),
        (
            r"names [[Byte; 2]; 2] := ['hi', 'yo']
last2(row ref [Byte; 2]) Byte: row.[1]
run(n in 0 to 1) in 0 to 255: last2(names.[n])
",
            [105, 111],
        ),
        (
            r"names [[Byte; 2]; 2] := ['hi', 'yo']
end(k in 1 to 9, row ref [Byte; k]) Byte: row.[k - 1]
run(n in 0 to 1) in 0 to 255: end(names.[n])
",
            [105, 111],
        ),
        (
            r"set(row mut [Byte; 2]):
    row.[1] :: 77
    return
run(n in 0 to 1) in 0 to 255:
    grid [[Byte; 2]; 2]: [[1, 2], [3, 4]]
    set(grid.[n])
    grid.[0].[1]
",
            [77, 2],
        ),
        (
            r"put(b mut Byte):
    b :: 99
    return
run(n in 0 to 1) in 0 to 255:
    grid [[Byte; 2]; 2]: [[1, 2], [3, 4]]
    put(grid.[n].[1])
    grid.[0].[1]
",
            [99, 2],
        ),
        (
            r"run(n in 0 to 1) in 0 to 255:
    grid [[Byte; 2]; 2]: [[1, 2], [3, 4]]
    row ref [Byte; 2] := grid.[n]
    row.[1]
",
            [2, 4],
        ),
        (
            r"run(n in 0 to 1) in 0 to 255:
    grid [[Byte; 2]; 2]: [[1, 2], [3, 4]]
    row mut [Byte; 2] : grid.[n]
    row.[1] :: 9
    grid.[0].[1]
",
            [9, 2],
        ),
        (
            r"pick(g ref [[Byte; 2]; 2], n in 0 to 1) ref [Byte; 2]: g.[n]
run(n in 0 to 1) in 0 to 255:
    grid [[Byte; 2]; 2]: [[1, 2], [3, 4]]
    r ref [Byte; 2] := pick(grid, n)
    r.[1]
",
            [2, 4],
        ),
        (
            r"end(row ref [[Byte; 2]; 3]) Byte: row.[2].[1]
run(n in 0 to 1) in 0 to 255:
    cube [[[Byte; 2]; 3]; 2]: [[[1, 2], [3, 4], [5, 6]], [[7, 8], [9, 10], [11, 12]]]
    end(cube.[n])
",
            [6, 12],
        ),
        (
            r"set(row mut [Byte; 2], v in 0 to 9):
    row.[1] :: v
    return
run(n in 0 to 1) in 0 to 255:
    grid [[Byte; 2]; 9]: [[0; 2]; 9]
    for i in 0 to 8 do
        set(grid.[i], i)
    grid.[n + 7].[1]
",
            [7, 8],
        ),
    ]);
}

#[test]
fn a_row_is_compared_as_any_array() {
    check(&[
        (
            r"run(n in 0 to 1) in 0 to 255:
    names [[Byte; 2]; 2]: ['hi', 'yo']
    when names.[n] = 'yo' then 5 else 6
",
            [6, 5],
        ),
        (
            r"names [[Byte; 2]; 2] := ['hi', 'yo']
run(n in 0 to 1) in 0 to 255:
    when names.[n] = 'yo' then 5 else 6
",
            [6, 5],
        ),
        (
            r"names [[Byte; 2]; 2] := ['hi', 'yo']
run(n in 0 to 1) in 0 to 255:
    when names.[n] is
        'yo' then 5
        else 6
",
            [6, 5],
        ),
    ]);
}

#[test]
fn a_row_follows_the_rules_of_the_array_it_is_in() {
    for (source, reason) in [
        (
            r"two(a mut [Byte; 2], b ref [Byte; 2]) Byte: b.[0]
run(n in 0 to 1) in 0 to 255:
    grid [[Byte; 2]; 2]: [[1, 2], [3, 4]]
    two(grid.[n], grid.[0])
",
            "conflicts within one call",
        ),
        (
            r"two(a mut [Byte; 2], b ref [[Byte; 2]; 2]) Byte: b.[0].[0]
run(n in 0 to 1) in 0 to 255:
    grid [[Byte; 2]; 2]: [[1, 2], [3, 4]]
    two(grid.[n], grid)
",
            "conflicts within one call",
        ),
        (
            r"run(n in 0 to 2) in 0 to 255:
    grid [[Byte; 2]; 2]: [[1, 2], [3, 4]]
    grid.[0].[n]
",
            "cannot prove the index is within the array",
        ),
        (
            r"run(n in 0 to 1) in 0 to 255:
    grid [[Byte; 2]; 2]: [[1, 2], [3, 4]]
    row ref [Byte; 2] := grid.[n]
    grid.[0].[1] :: 9
    row.[1]
",
            "while a borrow of it is still held",
        ),
        (
            r"run(n in 0 to 1) in 0 to 255:
    grid [[Byte; 2]; 2]: [[1, 2], [3, 4]]
    row mut [Byte; 2] : grid.[n]
    x: grid.[0].[1]
    row.[1] :: 9
    x
",
            "while a `mut` borrow of it is still held",
        ),
        (
            r"names [[Byte; 2]; 2] := ['hi', 'yo']
run(n in 0 to 1) in 0 to 255:
    names.[n].[1] :: 9
    5
",
            "known while compiling and never changes",
        ),
        (
            r"set(row mut [Byte; 2]):
    row.[1] :: 77
    return
f(g ref [[Byte; 2]; 2]):
    set(g.[0])
    return
run(n in 0 to 1) in 0 to 255:
    grid [[Byte; 2]; 2]: [[1, 2], [3, 4]]
    f(grid)
    1
",
            "lent `ref`",
        ),
        (
            r"set(row mut [Byte; 2]):
    row.[1] :: 77
    return
run(n in 0 to 1) in 0 to 255:
    grid [[Byte; 2]; 2] := [[1, 2], [3, 4]]
    set(grid.[0])
    1
",
            "bound with `:=`",
        ),
        (
            r"run(n in 0 to 1) in 0 to 255:
    grid [[Byte; 2]; 2]: [[1, 2], [3, 4]]
    a [Byte; 2]: [5, 6]
    grid.[n] :: a
    a.[0]
",
            "use after move",
        ),
        (
            r"Box has
    v in 0 to 255
run(n in 0 to 1) in 0 to 255:
    g [[Box; 1]; 2]: [[Box(v: 1)], [Box(v: 2)]]
    1
",
            "unconsumed value",
        ),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let built = build(directory.path(), source);
        let said = format!(
            "{}{}",
            String::from_utf8_lossy(&built.stdout),
            String::from_utf8_lossy(&built.stderr)
        );
        assert!(!built.status.success(), "{source}");
        assert!(said.contains(reason), "{source}\n{said}");
    }
}

#[test]
fn a_record_s_bytes_are_cut_in_two_and_both_written() {
    check(&[(
        r"Bytes has
    n in 8 to 100
    data mut [Byte; n]
Two has
    a mut [Byte; 4]
    b mut [Byte; 4]
cut(whole Bytes) Two:
    whole is Bytes(n, data)
    Two(a: data.[0; 4], b: data.[4; 4])
set(d mut [Byte; 4], v Byte):
    d.[1] :: v
    return
run(n in 0 to 1) in 0 to 255:
    x [Byte; 8]: [0; 8]
    halves: cut(Bytes(n: 8, data: x.[0; 8]))
    halves is Two(a, b)
    set(a, 5)
    set(b, 9)
    x.[n * 4 + 1]
",
        [5, 9],
    )]);
}

#[test]
fn a_length_as_wide_as_an_address_is_worked_with() {
    check(&[(
        r"Bytes has
    length in 0 to 18446744073709551615
    bytes mut [Byte; length]
sixth(b Bytes) in 0 to 255:
    b is Bytes(length, bytes)
    when length = 7 then bytes.[5] else 1
last(b mut Bytes) in 0 to 255:
    when b.length < 8 return 0
    n: b.length
    b.bytes.[n - 2] :: 6
    b.bytes.[n - 1] :: 7
    part: sixth(Bytes(length: n - 1, bytes: b.bytes.[1; n - 1]))
    when part = 6 then b.bytes.[n - 1] else 1
run(n in 0 to 1) in 0 to 255:
    x [Byte; 8]: [0; 8]
    b: Bytes(length: 8, bytes: x.[0; 8])
    seen: last(b)
    when seen <= 200 then seen + n else 201
",
        [7, 8],
    )]);
}

#[test]
fn a_borrow_in_a_union_case_is_read_and_written_through() {
    check(&[(
        r"Lent is .Pair(a mut [Byte; 4], b ref [Byte; 4]) or .One(mut [Byte; 4]) or .None
pick(x mut [Byte; 4], y ref [Byte; 4], n in 0 to 3) Lent:
    when n = 0 return Lent.One(x)
    Lent.Pair(a: x, b: y)
set(m Lent):
    when m is .Pair(a, b)
        a.[1] :: b.[2]
        return
    when m is .One(v)
        v.[1] :: 9
    return
run(n in 0 to 3) in 0 to 255:
    x [Byte; 4]: [1; 4]
    y [Byte; 4]: [5; 4]
    set(pick(x, y, n))
    x.[1]
",
        [9, 5],
    )]);
}
