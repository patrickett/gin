//! Arrays a function owns, lent to other functions and written through there: a `mut` array
//! parameter in a loop, the same parameter passed on, an array held in a record, and a `mut` view
//! of the front of one.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

#[path = "support/package.rs"]
mod support;
use std::process::Command;

const MAIN: &str = include_str!("array_parameters/main.gin");

const PARTS: &str = "\
#unrestricted
Byte is in 0 to 255

front(view mut [Byte; 4]):
    view.[1] :: 5
    return

peek(view ref [Byte; 4]) Byte: deref view.[1]

same(seen Byte, wanted Byte) in 0 to 1: when seen = wanted then 1 else 0

pick(table mut [Byte; 16], n in 0 to 9) in 0 to 1:
    when n = 4 then
        front(table.[2; n])
        return 1
    0

#entry
start(n in 0 to 9) in 0 to 255:
    table: [0 as Byte; 16]
    front(table.[8; 4])
    a: same(deref table.[9], 5)
    b: same(deref table.[1], 0)
    c: same(peek(table.[8; 4]), 5)
    d: pick(table, n)
    e: same(deref table.[3], 5)
    a + b + c + d + e
";

/// Builds `main` at both profiles and checks what each program exits with when its entry is
/// given each input.
fn runs(main: &str, expected: &[(usize, i32)]) {
    for profile in ["debug", "release"] {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        support::write_program(root, "app", main);
        let program = root.join("program");
        let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
            .args(["--profile", profile, "--emit", "exe", "--output"])
            .arg(&program)
            .arg(root)
            .env_remove("GIN_PROFILE_JSON")
            .env_remove("GINC_TIMINGS")
            .env_remove("GINC_FAST_LLVM")
            .output()
            .unwrap();
        assert!(output.status.success(), "{profile}: {output:?}");
        for &(input, status) in expected {
            assert_eq!(
                support::status(&program, input),
                Some(status),
                "{profile}: {input}"
            );
        }
    }
}

// One for each of the eight values read back after a write made through a borrow.
#[test]
fn arrays_lent_to_functions_are_written_where_they_live() {
    runs(MAIN, &[(0, 8), (1, 8), (9, 8)]);
}

// A part of an array goes where an array of that length is expected, and is written in place.
// The array holds bytes, so it goes out of scope with no loop to end it.
#[test]
fn a_part_of_an_array_is_lent_as_an_array_of_its_length() {
    runs(PARTS, &[(4, 5), (0, 3), (7, 3)]);
}

const DECLARED: &str = "\
#unrestricted
Byte is in 0 to 255

fill(view mut [Byte; 4], value Byte):
    for i in 0 to 3 do
        view.[i] :: value

part(table mut [Byte; 16], n in 0 to 9):
    region mut [Byte; 4]: table.[n; 4]
    fill(region, n + 7)

one(table mut [Byte; 16], n in 0 to 9):
    cell mut Byte: table.[n + 4]
    cell :: 3

same(seen Byte, wanted Byte) in 0 to 1: when seen = wanted then 1 else 0

#entry
start(n in 0 to 9) in 0 to 255:
    table: [0 as Byte; 16]
    part(table, n)
    one(table, n)
    n + same(deref table.[n], n + 7) + same(deref table.[n + 3], n + 7) +
        same(deref table.[n + 4], 3) + same(deref table.[n + 5], 0)
";

// A binding declared as a borrow of a part of an array, or of one element, is that place:
// written through, it writes the array where it lives.
#[test]
fn a_binding_declared_a_borrow_writes_the_array_where_it_lives() {
    runs(DECLARED, &[(0, 4), (5, 9), (9, 13)]);
}

const CHOSEN: &str = "\
#unrestricted
Byte is in 0 to 255

pick(table mut [Byte; 4], n in 0 to 9) mut Byte:
    when n < 5 then table.[1] else table.[2]

nearest(table mut [Byte; 4], n in 0 to 9) mut Byte:
    when n = 0 then return table.[3]
    when
        n < 3 then table.[0]
        n < 7 then pick(table, n)
        else table.[3]

write(table mut [Byte; 4], n in 0 to 9):
    cell: pick(table, n)
    cell :: 7
    other mut Byte: when n < 5 then table.[2] else table.[1]
    other :: 9
    last: nearest(table, n)
    last :: 3

same(seen Byte, wanted Byte) in 0 to 1: when seen = wanted then 1 else 0

#entry
start(n in 0 to 9) in 0 to 255:
    table: [0 as Byte; 4]
    write(table, n)
    same(deref table.[0], 3) + 2 * same(deref table.[1], 7) + 4 * same(deref table.[1], 9) +
        8 * same(deref table.[2], 7) + 16 * same(deref table.[2], 9) + 32 * same(deref table.[3], 3) +
        64 * same(deref table.[1], 3) + 128 * same(deref table.[2], 3)
";

// A borrow declared as a result or a binding, given a choice of places, lends the place chosen
// while the program runs: a write through it lands there and nowhere else.
#[test]
fn a_borrow_of_a_chosen_place_writes_the_place_chosen() {
    runs(
        CHOSEN,
        &[
            (0, 2 + 16 + 32),
            (1, 1 + 2 + 16),
            (4, 64 + 16),
            (5, 128 + 4),
            (9, 4 + 8 + 32),
        ],
    );
}

const SWAPPED: &str = "\
#unrestricted
Byte is in 0 to 255

spread(target mut [Byte; 8], source ref [Byte; 8], at in 0 to 7):
    for i in 0 to 7 do
        target.[i] :: deref source.[at]
    return

same(seen Byte, wanted Byte) in 0 to 1: when seen = wanted then 1 else 0

#entry
start(n in 0 to 9) in 0 to 255:
    a: [1 as Byte; 8]
    b: [2 as Byte; 8]
    at := n % 8
    spread(a, b, at)
    b.[at] :: 9
    spread(b, a, at)
    same(deref a.[5], 2) + same(deref b.[at], 2) + same(deref b.[0], 2)
";

// Each array parameter is a scope of its own for LLVM: `target` is written, `source` only read,
// and LLVM may keep `source.[at]` in a register across the writes. The same function called
// with its arrays the other way round, both copies inlined into one body, still reads what each
// call wrote.
#[test]
fn array_parameters_are_apart_for_llvm_and_a_call_with_them_swapped_still_sees_its_writes() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    std::fs::write(root.join("main.gin"), SWAPPED).unwrap();
    std::fs::write(
        root.join("mod.flask"),
        "#settings\nmodule: \"app\"\nversion: 0.1.0\ntarget: \"aarch64-apple-darwin\"\n",
    )
    .unwrap();
    let mlir = root.join("out.mlir");
    let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "mlir", "--output"])
        .arg(&mlir)
        .arg(root)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let text = std::fs::read_to_string(&mlir).unwrap();
    assert_eq!(text.matches("noalias.scope.decl").count(), 2, "{text}");
    assert!(text.contains("alias_scopes = [#llvm.alias_scope<id = distinct["));
    assert!(text.contains("description = \"spread.0\">], noalias_scopes"));
    assert!(text.contains("description = \"spread.1\">]}"));
    runs(SWAPPED, &[(0, 3), (3, 3), (9, 3)]);
}

const LISTED: &str = "\
#unrestricted
Byte is in 0 to 255

bump(values mut [Byte; 3], at in 0 to 2):
    values.[at] :: 7
    return

same(seen Byte, wanted Byte) in 0 to 1: when seen = wanted then 1 else 0

#entry
start(n in 0 to 9) in 0 to 255:
    values: [n as Byte, 4 as Byte, 250 as Byte]
    bump(values, n % 3)
    first in domain of Byte: deref values.[0]
    second in domain of Byte: deref values.[1]
    third in domain of Byte: deref values.[2]
    (first + second + third) % 256
";

// An array written out element by element is built where the program runs, and can be written.
#[test]
fn an_array_listed_element_by_element_is_built_at_run_time() {
    let cases: Vec<(usize, i32)> = (0..10)
        .map(|n| {
            let mut values = [n as i32, 4, 250];
            values[n % 3] = 7;
            (n, values.iter().sum::<i32>() & 0xFF)
        })
        .collect();
    runs(LISTED, &cases);
}

const ELEMENTS: &str = "\
#unrestricted
Count is in 0 to 64

#unrestricted
Pair has
    left Count
    right Count

Window has
    data [Count; 4]
    poke(self mut, at in 0 to 3):
        set(self.data.[at])
        return
    end(self):
        self is Window(_)
        return

set(cell mut Count):
    cell :: 31
    return

bump(cell mut Count, by in 0 to 9):
    cell :: (deref cell + by) % 64
    return

look(cell ref Count) Count: deref cell

swap(a mut Count, b mut Count):
    held := deref a
    a :: deref b
    b :: held
    return

widen(pair mut Pair):
    pair.right :: 9
    return

through(values mut [Count; 4], n in 0 to 9):
    bump(values.[n % 4], n)
    return

same(seen Count, wanted Count) in 0 to 1: when seen = wanted then 1 else 0

#entry
start(n in 0 to 9) in 0 to 64:
    values: [2 as Count, 30 as Count, 5 as Count, 7 as Count]
    set(values.[1])
    a := same(deref values.[1], 31)
    bump(values.[n % 2], n)
    b := same(deref values.[0], (2 + n * (1 - n % 2)) as Count)
    swap(values.[2], values.[3])
    c := same(deref values.[2], 7) + same(deref values.[3], 5)
    d := same(look(values.[3]), 5)
    table: [0 as Count; 4]
    through(table, n)
    e := same(deref table.[n % 4], n as Count)
    pairs: [Pair(left: 1, right: 2), Pair(left: 3, right: 4)]
    widen(pairs.[n % 2])
    f := same(deref pairs.[n % 2].right, 9)
    window: Window(data: [0 as Count; 4])
    window.poke(n % 4)
    g := same(deref window.data.[n % 4], 31)
    window.end()
    a + b + c + d + e + f + g
";

// An element lent to a `mut` parameter is written where it lives, whether the array is a
// local, a parameter or a field, and whatever the index; one lent `ref` is read there.
#[test]
fn an_element_lent_to_a_parameter_is_written_and_read_where_it_lives() {
    runs(ELEMENTS, &[(0, 8), (1, 8), (6, 8), (9, 8)]);
}
