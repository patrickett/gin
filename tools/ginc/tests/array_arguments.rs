//! Arrays given to functions: the length a call works out from a slice or a list of numbers, and
//! `mut` parameters handed back by a body that is one value.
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
fn a_slice_says_how_long_it_is() {
    check(&[
        (
            r"end(k in 1 to 9, row ref [Byte; k]) Byte: row.[k - 1]
run(n in 0 to 1) in 0 to 255:
    a [Byte; 4]: [1, 2, 3, 4]
    end(a.[1; 2])
",
            [3, 3],
        ),
        (
            r"end(k in 1 to 9, row ref [Byte; k]) Byte: row.[k - 1]
run(n in 0 to 1) in 0 to 255:
    a [Byte; 4]: [1, 2, 3, 4]
    end(a.[n; 2])
",
            [2, 3],
        ),
        (
            r"a [Byte; 4] := [1, 2, 3, 4]
end(k in 1 to 9, row ref [Byte; k]) Byte: row.[k - 1]
run(n in 0 to 1) in 0 to 255:
    end(a.[n; 2])
",
            [2, 3],
        ),
        (
            r"fill(k in 1 to 9, row mut [Byte; k]):
    row.[k - 1] :: 9
    return
run(n in 0 to 1) in 0 to 255:
    a [Byte; 4]: [1, 2, 3, 4]
    fill(a.[n; 2])
    a.[1]
",
            [9, 2],
        ),
        (
            r"end(k in 1 to 9, rows ref [[Byte; 2]; k]) Byte: rows.[k - 1].[1]
run(n in 0 to 1) in 0 to 255:
    a [[Byte; 2]; 3]: [[1, 2], [3, 4], [5, 6]]
    end(a.[n; 2])
",
            [4, 5],
        ),
        (
            r"size(k in 0 to 9, row ref [Byte; k]) in 0 to 9: k
run(n in 0 to 1) in 0 to 255:
    a [Byte; 4]: [1, 2, 3, 4]
    size(a.[0; 0])
",
            [0, 0],
        ),
        (
            r"same(k in 1 to 9, a ref [Byte; k], b ref [Byte; k]) in 0 to 1: when a.[k - 1] = b.[k - 1] then 1 else 0
run(n in 0 to 1) in 0 to 255:
    a [Byte; 4]: [1, 2, 1, 2]
    same(a.[0; 2], a.[n + 1; 2])
",
            [0, 1],
        ),
        (
            r"end(k in 1 to 9, row ref [Byte; k]) Byte: row.[k - 1]
run(n in 0 to 1) in 0 to 255:
    a [Byte; 4]: [1, 2, 3, 4]
    part ref [Byte; 2] := a.[n; 2]
    end(part)
",
            [2, 3],
        ),
        (
            r"end(k in 1 to 9, row ref [Byte; k]) Byte: row.[k - 1]
run(n in 0 to 1) in 0 to 255:
    a [Byte; 4]: [1, 2, 3, 4]
    when n = 0
        return end(a.[0; n + 1])
    end(a.[0; n + 2])
",
            [1, 3],
        ),
        (
            r"end(k in 1 to 9, row ref [Byte; k]) Byte: row.[k - 1]
word [Byte; 5] := 'hello'
run(n in 0 to 1) in 0 to 255: end(word.[n; 3])
",
            [108, 108],
        ),
    ]);
}

#[test]
fn a_slice_is_as_long_as_a_sum_of_number_parameters() {
    check(&[
        (
            r"end(k in 1 to 9, row ref [Byte; k]) Byte: row.[k - 1]
mid(m in 2 to 9, all ref [Byte; m]) Byte: end(all.[0; m])
run(n in 0 to 1) in 0 to 255: mid([1, 2, 3])
",
            [3, 3],
        ),
        (
            r"end(k in 1 to 9, row ref [Byte; k]) Byte: row.[k - 1]
mid(m in 2 to 9, all ref [Byte; m]) Byte: end(all.[1; m - 1])
run(n in 0 to 1) in 0 to 255:
    mid([1, 2, 3])
",
            [3, 3],
        ),
        (
            r"end(k in 1 to 9, row ref [Byte; k]) Byte: row.[k - 1]
mid(m in 2 to 9, all ref [Byte; m]) Byte: end(all.[1; m - 1])
run(n in 0 to 1) in 0 to 255: when n = 0 then mid([1, 2, 3]) else mid([1, 2, 3, 4, 5])
",
            [3, 5],
        ),
        (
            r"end(k in 1 to 20, row ref [Byte; k]) Byte: row.[k - 1]
mid(m in 1 to 5, p in 1 to 5, a ref [Byte; m], b ref [Byte; p], all ref [Byte; 10]) Byte: end(all.[0; m + p])
run(n in 0 to 1) in 0 to 255: mid('ab', 'cde', [1, 2, 3, 4, 5, 6, 7, 8, 9, 10])
",
            [5, 5],
        ),
        (
            r"put(k in 1 to 20, row mut [Byte; k]):
    row.[k - 1] :: 70
    return
mid(m in 2 to 9, all mut [Byte; m]):
    put(all.[1; m - 1])
    return
run(n in 0 to 1) in 0 to 255:
    a [Byte; 4]: [1, 2, 3, 4]
    mid(a)
    a.[n + 2]
",
            [3, 70],
        ),
        (
            r"end(k in 1 to 9, row ref [Byte; k]) Byte: row.[k - 1]
mid(m in 2 to 9, all ref [Byte; m]) Byte:
    c in 2 to 9 := m
    end(all.[0; c])
run(n in 0 to 1) in 0 to 255: mid([1, 2, 3])
",
            [3, 3],
        ),
        (
            r"end(k in 1 to 9, row ref [Byte; k]) Byte: row.[k - 1]
mid(m in 2 to 9, all ref [Byte; m]) Byte:
    when m = 2
        return end(all.[0; m])
    0
run(n in 0 to 1) in 0 to 255: mid([1, 2])
",
            [2, 2],
        ),
    ]);
}

#[test]
fn a_list_of_numbers_says_how_long_it_is() {
    check(&[
        (
            r"end(k in 1 to 9, row ref [Byte; k]) Byte: row.[k - 1]
run(n in 0 to 1) in 0 to 255: end([1, 2, 3 + n])
",
            [3, 4],
        ),
        (
            r"first(item Type, k in 1 to 9, row ref [item; k], n in 0 to 1) in 0 to 255: k + n
run(n in 0 to 1) in 0 to 255: first([1, 2], n)
",
            [2, 3],
        ),
    ]);
}

#[test]
fn a_body_of_one_value_hands_back_its_mut_parameters() {
    check(&[
        (
            r"peek(row mut [Byte; 2]) Byte: row.[1]
run(n in 0 to 1) in 0 to 255:
    a [Byte; 2]: [1, 2]
    peek(a)
",
            [2, 2],
        ),
        (
            r"peek(x mut Byte) Byte: x
run(n in 0 to 1) in 0 to 255:
    a Byte: 4
    peek(a)
",
            [4, 4],
        ),
        (
            r"peek(k in 1 to 9, row mut [Byte; k]) Byte: row.[k - 1]
run(n in 0 to 1) in 0 to 255:
    a [Byte; 2]: [1, 2]
    peek(a)
",
            [2, 2],
        ),
        (
            r"peek(g mut [[Byte; 2]; 2]) Byte: g.[1].[1]
run(n in 0 to 1) in 0 to 255:
    a [[Byte; 2]; 2]: [[1, 2], [3, 4]]
    peek(a)
",
            [4, 4],
        ),
        (
            r"#unrestricted
Big is in 0 to 100000
peek(row mut [Big; 2]) in 0 to 255: when row.[1] = 70000 then 1 else 2
run(n in 0 to 1) in 0 to 255:
    a [Big; 2]: [1, 70000]
    peek(a)
",
            [1, 1],
        ),
        (
            r"one(row mut [Byte; 2]) Byte: 1
run(n in 0 to 1) in 0 to 255:
    a [Byte; 2]: [1, 2]
    one(a)
",
            [1, 1],
        ),
        (
            r"put(row mut [Byte; 2]) Byte:
    row.[0] :: 9
    row.[1]
outer(row mut [Byte; 2]) Byte: put(row)
run(n in 0 to 1) in 0 to 255:
    a [Byte; 2]: [1, 2]
    b: outer(a)
    when n = 0 then a.[0] else b
",
            [9, 2],
        ),
        (
            r"put(row mut [Byte; 2]):
    row.[0] :: 9
    return
outer(row mut [Byte; 2]): put(row)
run(n in 0 to 1) in 0 to 255:
    a [Byte; 2]: [1, 2]
    outer(a)
    a.[n]
",
            [9, 2],
        ),
        (
            r"put(row mut [Byte; 2], v Byte) Byte:
    row.[0] :: v
    v
outer(n in 0 to 1, row mut [Byte; 2]) Byte: when n = 0 then put(row, 7) else row.[1]
run(n in 0 to 1) in 0 to 255:
    a [Byte; 2]: [1, 2]
    b: outer(n, a)
    when n = 0 then a.[0] else b
",
            [7, 2],
        ),
        (
            r"put(x mut Byte, v Byte) Byte:
    x :: v
    v
outer(n in 0 to 1, x mut Byte) Byte: when n = 0 then put(x, 7) else x
run(n in 0 to 1) in 0 to 255:
    a Byte: 4
    b: outer(n, a)
    when n = 0 then a else b
",
            [7, 4],
        ),
        (
            r"at(row mut [Byte; 2], n in 0 to 1) mut Byte:
    row.[n]
run(n in 0 to 1) in 0 to 255:
    a [Byte; 2]: [1, 2]
    cell mut Byte: at(a, n)
    cell :: 40
    a.[0]
",
            [40, 1],
        ),
    ]);
}

#[test]
fn a_length_that_is_not_one_number_is_refused() {
    for (source, reason) in [
        (
            r"end(k in 1 to 9, row ref [Byte; k]) Byte: row.[k - 1]
run(n in 0 to 1) in 0 to 255:
    a [Byte; 4]: [1, 2, 3, 4]
    end(a.[0; n + 1])
",
            "only known to be in 1 to 2",
        ),
        (
            r"end(k in 1 to 9, row ref [Byte; k]) Byte: row.[k - 1]
mid(m in 1 to 4, all ref [Byte; 4]) Byte: end(all.[0; m])
run(n in 0 to 1) in 0 to 255: mid(n + 1, [1, 2, 3, 4])
",
            "only known to be in 1 to 4",
        ),
        (
            r"end(k in 1 to 9, row ref [Byte; k]) Byte: row.[k - 1]
run(n in 0 to 1) in 0 to 255:
    a [Byte; 4]: [1, 2, 3, 4]
    end(a.[0; n])
",
            "only known to be in 0 to 1",
        ),
        (
            r"end(k in 1 to 9, row ref [Byte; k]) Byte: row.[k - 1]
run(n in 0 to 1) in 0 to 255:
    a [Byte; 4]: [1, 2, 3, 4]
    m in 1 to 2 := when n = 0 then 1 else 2
    end(a.[0; m])
",
            "differs from path to path",
        ),
        (
            r"same(k in 1 to 9, a ref [Byte; k], b ref [Byte; k]) in 0 to 1: when a.[k - 1] = b.[k - 1] then 1 else 0
run(n in 0 to 1) in 0 to 255:
    a [Byte; 4]: [1, 2, 1, 2]
    same(a.[0; 2], a.[0; 3])
",
            "does not agree",
        ),
        (
            r"same(k in 1 to 9, a ref [Byte; k], b ref [Byte; k]) in 0 to 1: when a.[k - 1] = b.[k - 1] then 1 else 0
run(n in 0 to 1) in 0 to 255: same([1, 2], [1, 2, 3])
",
            "does not agree",
        ),
        (
            r"end(k in 1 to 2, row ref [Byte; k]) Byte: row.[k - 1]
run(n in 0 to 1) in 0 to 255:
    a [Byte; 4]: [1, 2, 3, 4]
    end(a.[0; 3])
",
            "this parameter takes a number in 1 to 2",
        ),
        (
            r"end(k in 1 to 2, row ref [Byte; k]) Byte: row.[k - 1]
mid(m in 2 to 9, all ref [Byte; m]) Byte: end(all.[0; m])
run(n in 0 to 1) in 0 to 255: mid([1, 2, 3])
",
            "within the parameter's range",
        ),
        (
            r"end(k in 1 to 9, row ref [Byte; k]) Byte: row.[k - 1]
mid(m in 2 to 9, all ref [Byte; m]) Byte: end(m, all.[0; m - 1])
run(n in 0 to 1) in 0 to 255: mid('abc')
",
            "only known to be in 1 to 8",
        ),
        (
            r"end(k in 1 to 9, row ref [Byte; k]) Byte: row.[k - 1]
run(n in 0 to 1) in 0 to 255:
    a [Byte; 4]: [1, 2, 3, 4]
    end(a.[n; 4])
",
            "cannot prove the slice length",
        ),
        (
            r"both(k in 1 to 9, a mut [Byte; k], b mut [Byte; k]):
    a.[0] :: b.[0]
    return
run(n in 0 to 1) in 0 to 255:
    a [Byte; 4]: [1, 2, 1, 2]
    both(a.[0; 2], a.[1; 2])
    a.[0]
",
            "can be the same place as",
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
