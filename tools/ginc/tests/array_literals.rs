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

/// `all.[i].n` and `all.[i].size` read the element written, from an array lent, changed or
/// owned, and leave it there.
#[test]
fn a_field_or_method_of_an_element_is_read_where_it_is() {
    let source = "\
Token has
    tag in 0 to 9
    n in 0 to 99
    size(self ref) in 0 to 99: self.n
    plus(self ref, by in 0 to 99) in 0 to 198: self.n + by

Box has
    k in 0 to 9
    inner Token

Shelf has
    tag in 0 to 9
    all [Token; 3]

open(token Token) in 0 to 99:
    token is Token(tag, n)
    n

unbox(box Box) in 0 to 99:
    box is Box(k, inner)
    open(inner)

look(token ref Token) in 0 to 99: token.n

lent(all ref [Token; 3], i in 0 to 2) in 0 to 594:
    all.[0].n + all.[1].size + all.[i].n + all.[i].size + all.[2].plus(all.[i].n)

shelved(shelf ref Shelf, i in 0 to 2) in 0 to 297:
    shelf.all.[1].n + shelf.all.[i].n + shelf.all.[i].size

boxed(all ref [Box; 2], i in 0 to 1) in 0 to 306:
    all.[i].k + all.[0].inner.n + all.[i].inner.size + look(all.[i].inner)

#entry
start(n in 0 to 9) in 0 to 255:
    all: [Token(tag: 1, n: 10 + n), Token(tag: 2, n: 20 + n), Token(tag: 3, n: 30 + n)]
    owned := all.[0].n + all.[n % 3].size + all.[2].size
    a := lent(all, n % 3)
    kept := open(all.[0]) + open(all.[1]) + open(all.[2])
    shelf := Shelf(tag: 1, all: [Token(tag: 1, n: 40 + n), Token(tag: 2, n: 50 + n), Token(tag: 3, n: 60 + n)])
    c := shelved(shelf, n % 3)
    shelf is Shelf(tag, rest: all)
    d := open(rest.[0]) + open(rest.[1]) + open(rest.[2])
    boxes := [Box(k: 4, inner: Token(tag: 1, n: 70 + n)), Box(k: 6, inner: Token(tag: 2, n: 80 + n))]
    e := boxed(boxes, n % 2)
    f := unbox(boxes.[0]) + unbox(boxes.[1])
    (owned + a * 3 + kept + c * 5 + d + e * 7 + f) % 251
";
    let (_directory, program) = build(source);
    for n in 0..10 {
        let at = |index: i32| 10 * (index + 1) + n;
        let i = n % 3;
        let owned = at(0) + at(i) + at(2);
        let a = at(0) + at(1) + at(i) * 3 + at(2);
        let kept = at(0) + at(1) + at(2);
        let shelf = |index: i32| 40 + 10 * index + n;
        let c = shelf(1) + shelf(i) * 2;
        let d = shelf(0) + shelf(1) + shelf(2);
        let boxed = |index: i32| 70 + 10 * index + n;
        let e = [4, 6][(n % 2) as usize] + boxed(0) + boxed(n % 2) * 2;
        let f = boxed(0) + boxed(1);
        let expected = (owned + a * 3 + kept + c * 5 + d + e * 7 + f) % 251;
        let input = usize::try_from(n).unwrap();
        assert_eq!(support::status(&program, input), Some(expected), "{n}");
    }
}

/// A read sees what a call before it left in the element, and not what one after it does.
#[test]
fn an_element_read_between_changes_is_the_one_there_then() {
    let source = "\
Token has
    tag in 0 to 9
    n in 0 to 99
    size(self ref) in 0 to 99: self.n
    plus(self ref, by in 0 to 99) in 0 to 198: self.n + by

open(token Token) in 0 to 99:
    token is Token(tag, n)
    n

double(token mut Token) in 0 to 99:
    token.n :: token.n * 2 % 100
    1

change(all mut [Token; 3], i in 0 to 2) in 0 to 594:
    before := all.[i].n
    first := double(all.[i])
    middle := all.[i].size
    second := double(all.[i])
    before + middle * 2 + all.[i].n + all.[1].plus(double(all.[2]))

#entry
start(n in 0 to 9) in 0 to 255:
    all: [Token(tag: 1, n: 10 + n), Token(tag: 2, n: 20 + n), Token(tag: 3, n: 30 + n)]
    seen := change(all, n % 3)
    rest := all.[0].n + all.[1].n * 3 + all.[2].size * 7
    kept := open(all.[0]) + open(all.[1]) + open(all.[2])
    (seen + rest + kept) % 251
";
    let (_directory, program) = build(source);
    for n in 0..10 {
        let i = usize::try_from(n % 3).unwrap();
        let mut all = [10 + n, 20 + n, 30 + n];
        let before = all[i];
        all[i] = all[i] * 2 % 100;
        let middle = all[i];
        all[i] = all[i] * 2 % 100;
        let seen = before + middle * 2 + all[i] + all[1] + 1;
        all[2] = all[2] * 2 % 100;
        let rest = all[0] + all[1] * 3 + all[2] * 7;
        let expected = (seen + rest + all.iter().sum::<i32>()) % 251;
        let input = usize::try_from(n).unwrap();
        assert_eq!(support::status(&program, input), Some(expected), "{n}");
    }
}
