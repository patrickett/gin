//! `[a, b, c]`: an array of written elements, each computed where it is written, held in memory
//! and read back by index.
#[path = "support/package.rs"]
mod support;
use std::path::PathBuf;
use std::process::Command;

/// The program built from `source`, in the directory that holds it.
fn build(source: &str) -> (tempfile::TempDir, PathBuf) {
    let directory = tempfile::tempdir().unwrap();
    let package = directory.path().join("app");
    support::write_program(&package, "app", source);
    let program = directory.path().join("program");
    let built = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "exe", "--output"])
        .arg(&program)
        .arg(&package)
        .output()
        .unwrap();
    assert!(built.status.success(), "{source}\n{built:?}");
    (directory, program)
}

const BYTES: &str = "\
#unrestricted
Byte is in 0 to 255

low(word in 0 to 0xFFFFFFFF) Byte: word % 256

bytes(word in 0 to 0xFFFFFFFF) [Byte; 4]:
    [low(word), low(word / 256), low(word / 65536), low(word / 16777216)]
";

#[test]
fn each_element_is_stored_in_order() {
    let source = format!(
        "{BYTES}\n#entry\nstart(n in 0 to 9) in 0 to 255:\n    four := bytes(0xD4001001 + n * 256)\n    at := n % 4\n    four.[at]\n"
    );
    let (_directory, program) = build(&source);
    for n in 0..8 {
        let word = 0xD4001001 + n * 256;
        let expected = (word >> (8 * (n % 4))) & 0xFF;
        assert_eq!(
            support::status(&program, n),
            Some(expected as i32),
            "element {n}"
        );
    }
}

/// An index is any number, worked out where it is written: arithmetic, or a call.
#[test]
fn an_index_is_worked_out_where_it_is_written() {
    let source = "\
wrapped(n in 0 to 9) in 0 to 3: n % 4

#entry
start(n in 0 to 9) in 0 to 255:
    four := [10, 20, 30, 40]
    four.[n % 4] + four.[3 - wrapped(n)] * 2
";
    let (_directory, program) = build(source);
    for n in [0, 1, 5, 7] {
        let four = [10, 20, 30, 40];
        assert_eq!(
            support::status(&program, n),
            Some(four[n % 4] + four[3 - n % 4] * 2),
            "{n}"
        );
    }
}

#[test]
fn elements_of_a_record_type_keep_their_fields() {
    let source = "\
#unrestricted
Pair has
    low in 0 to 9
    high in 0 to 9

pairs(n in 0 to 9) [Pair; 2]: [Pair(low: n, high: 2), Pair(low: 3, high: 9 - n)]

#entry
start(n in 0 to 9) in 0 to 255:
    both := pairs(n)
    both.[1].high * 10 + both.[0].low
";
    let (_directory, program) = build(source);
    for n in [0, 1, 4, 9] {
        assert_eq!(
            support::status(&program, n),
            Some(((9 - n) * 10 + n) as i32),
            "{n}"
        );
    }
}

/// A slot moved out and filled again holds what it was given, on every pass and after a swap.
#[test]
fn a_moved_out_slot_holds_what_it_is_filled_with() {
    let source = "\
Token has
    n in 0 to 99

open(token Token) in 0 to 99:
    token is Token(n)
    n

next(token Token, by in 0 to 9) Token:
    n := open(token)
    Token(n: (n * 2 + by) % 100)

#entry
start(n in 0 to 9) in 0 to 255:
    pair: [Token(n: n), Token(n: 40)]
    for i in 1 to 3 do
        pair.[0] :: next(pair.[0], i)
    first := pair.[0]
    pair.[0] :: pair.[1]
    pair.[1] :: first
    low := open(pair.[0])
    high := open(pair.[1])
    low + high * 2
";
    let (_directory, program) = build(source);
    for n in 0..10 {
        let last = (1..=3).fold(n, |held, by| (held * 2 + by) % 100);
        let expected = i32::try_from(40 + last * 2).unwrap();
        assert_eq!(support::status(&program, n), Some(expected), "{n}");
    }
}

/// An element lent to a `ref` parameter is the one written, and is still in the array after.
#[test]
fn an_element_lent_to_a_call_is_read_where_it_is() {
    let source = "\
Token has
    tag in 0 to 9
    n in 0 to 99

open(token Token) in 0 to 99:
    token is Token(tag, n)
    n

look(token ref Token) in 0 to 99: token.n

first(all ref [Token; 3]) in 0 to 99: look(all.[0])

pick(all ref [Token; 3], i in 0 to 2) in 0 to 99: look(all.[i])

#entry
start(n in 0 to 9) in 0 to 255:
    all: [Token(tag: 1, n: 10 + n), Token(tag: 2, n: 20 + n), Token(tag: 3, n: 30 + n)]
    lent := first(all) + pick(all, n % 3) + look(all.[2]) + look(all.[n % 3])
    kept := open(all.[0]) + open(all.[1]) + open(all.[2])
    (lent + kept) % 256
";
    let (_directory, program) = build(source);
    for n in 0..10 {
        let at = |index: i32| 10 * (index + 1) + n;
        let lent = at(0) + at(n % 3) + at(2) + at(n % 3);
        let expected = (lent + at(0) + at(1) + at(2)) % 256;
        let input = usize::try_from(n).unwrap();
        assert_eq!(support::status(&program, input), Some(expected), "{n}");
    }
}

/// What a call leaves in an element lent `mut` is what the array holds after, whether the value
/// was changed there or ended and replaced.
#[test]
fn an_element_lent_mut_is_changed_where_it_is() {
    let source = "\
Token has
    tag in 0 to 9
    n in 0 to 99

open(token Token) in 0 to 99:
    token is Token(tag, n)
    n

look(token ref Token) in 0 to 99: token.n

double(token mut Token):
    token.n :: token.n * 2 % 100

replace(token mut Token, n in 0 to 99):
    old := open(token)
    token :: Token(tag: 4, n: (old + n) % 100)

swap(a mut Token, b mut Token):
    held := a
    a :: b
    b :: held

change(all mut [Token; 3], i in 0 to 2):
    double(all.[i])
    replace(all.[1], look(all.[i]))
    swap(all.[0], all.[2])

#entry
start(n in 0 to 9) in 0 to 255:
    all: [Token(tag: 1, n: 10 + n), Token(tag: 2, n: 20 + n), Token(tag: 3, n: 30 + n)]
    change(all, n % 3)
    double(all.[n % 3])
    a := open(all.[0])
    b := open(all.[1])
    c := open(all.[2])
    (a + b * 3 + c * 7) % 251
";
    let (_directory, program) = build(source);
    for n in 0..10 {
        let i = usize::try_from(n % 3).unwrap();
        let mut all = [10 + n, 20 + n, 30 + n];
        all[i] = all[i] * 2 % 100;
        all[1] = (all[1] + all[i]) % 100;
        all.swap(0, 2);
        all[i] = all[i] * 2 % 100;
        let expected = (all[0] + all[1] * 3 + all[2] * 7) % 251;
        let input = usize::try_from(n).unwrap();
        assert_eq!(support::status(&program, input), Some(expected), "{n}");
    }
}
