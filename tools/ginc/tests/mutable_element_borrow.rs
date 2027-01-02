//! A returned element borrow must retain the original array element's address.
#[path = "support/package.rs"]
mod support;
use std::process::Command;

const MAIN: &str = include_str!("mutable_element_borrow/main.gin");

#[test]
fn records_and_emits_a_returned_mutable_element_borrow() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("main.gin");
    std::fs::write(&input, MAIN).unwrap();
    for emit in ["check", "mlir"] {
        let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
            .args(["--emit", emit])
            .arg(&input)
            .output()
            .unwrap();
        assert!(output.status.success(), "{emit}: {output:?}");
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn runs(source: &str, expected: &[(usize, i32)]) {
    runs_package(source, None, expected);
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn runs_package(source: &str, library: Option<&str>, expected: &[(usize, i32)]) {
    for profile in ["debug", "release"] {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        support::write_program(root, "app", source);
        if let Some(library) = library {
            std::fs::create_dir(root.join("cells")).unwrap();
            std::fs::write(root.join("cells/cells.gin"), library).unwrap();
        }
        let program = root.join("program");
        // A second build of the same package must preserve the mutation too.
        for _ in 0..2 {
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
}

#[test]
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn a_returned_borrow_mutates_the_original_array_element() {
    runs(MAIN, &[(2, 42), (9, 49)]);
}

#[test]
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn a_returned_borrow_preserves_its_address_across_a_module_boundary() {
    let (library, main) = MAIN.split_once("set_first").unwrap();
    let main = format!("app.cells use Cell, first\n\nset_first{main}");
    runs_package(&main, Some(library), &[(2, 42), (9, 49)]);
}

#[test]
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn element_places_survive_wrappers_repeated_writes_and_mut_calls_but_a_copy_is_its_own() {
    runs(
        "\
#unrestricted
Inner has
    left in 0 to 255
    right in 0 to 255

#unrestricted
Cell has
    inner Inner
    wide in 0 to 65535

element(cells mut [Cell; 3]) mut Cell:
    cells.[1]

via(cells mut [Cell; 3]) mut Cell:
    return element(cells)

peek(cells ref [Cell; 3]) ref Cell:
    cells.[1]

bump(cell mut Cell):
    cell.inner.right :: 2
    cell.wide :: 513
    return

update(cells mut [Cell; 3], left in 0 to 255):
    cell: via(cells)
    cell.inner.left :: left
    cell.inner.right :: 1
    bump(cell)
    copy Cell: cell
    copy.inner.left :: 99
    return

same(seen in 0 to 65535, wanted in 0 to 65535) in 0 to 1:
    when seen = wanted then 1 else 0

#entry
start(n in 0 to 9) in 0 to 255:
    cells: [Cell(inner: Inner(left: n, right: 0), wide: 0); 3]
    update(cells, n + 40)
    cell Cell: peek(cells)
    before: cells.[0]
    after: cells.[2]
    same(cell.inner.left, n + 40) + same(cell.inner.right, 2) +
        same(cell.wide, 513) + same(before.inner.left, n) +
        same(before.wide, 0) + same(after.inner.right, 0) + same(after.wide, 0)
",
        &[(0, 7), (9, 7)],
    );
}

#[test]
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn a_local_mutable_element_borrow_writes_through_to_the_array() {
    runs(
        MAIN.replace("cell: first(cells)", "cell mut Cell: cells.[0]")
            .as_str(),
        &[(2, 42), (9, 49)],
    );
}

#[test]
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn an_ordinary_element_read_is_a_copy_not_a_mutable_borrow() {
    runs(
        "\
#unrestricted
Cell has value in 0 to 255

#entry
start(n in 0 to 9) in 0 to 255:
    cells: [Cell(value: n)]
    copy: cells.[0]
    copy.value :: 42
    actual: cells.[0]
    actual.value
",
        &[(0, 0), (9, 9)],
    );
}

#[test]
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn reordered_record_fields_do_not_overlap_adjacent_elements() {
    runs(
        "\
#unrestricted
Cell has
    left in 0 to 255
    wide in 0 to 65535
    right in 0 to 255

first(cells mut [Cell; 3]) mut Cell:
    cells.[0]

update(cells mut [Cell; 3]):
    cell: first(cells)
    cell.right :: 42
    return

#entry
start(n in 0 to 9) in 0 to 255:
    cells: [Cell(left: n, wide: 0, right: 0); 3]
    update(cells)
    next: cells.[1]
    next.left
",
        &[(0, 0), (9, 9)],
    );
}

#[test]
fn generic_borrowing_calls_fail_closed_until_their_address_abi_is_recorded() {
    refuses_unrecorded_borrowing_call(
        "\
#unrestricted
Cell has value in 0 to 255

peek(unused Type, cells ref [Cell; 1]) ref Cell:
    cells.[0]

read(cells ref [Cell; 1]) in 0 to 255:
    cell Cell: peek(Cell, cells)
    cell.value
",
    );
}

#[test]
fn infix_borrowing_calls_fail_closed_until_their_address_abi_is_recorded() {
    refuses_unrecorded_borrowing_call(
        "\
#unrestricted
Cell has value in 0 to 255

#unrestricted
Holder has
    cells ref [Cell; 1]
    #infix('+')
    pick(self ref, index in 0 to 0) ref Cell:
        self.cells.[index]

read(cells ref [Cell; 1]) in 0 to 255:
    holder: Holder(cells: cells)
    cell Cell: holder + 0
    cell.value
",
    );
}

fn refuses_unrecorded_borrowing_call(source: &str) {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("main.gin");
    std::fs::write(&input, source).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "mlir"])
        .arg(&input)
        .output()
        .unwrap();
    assert!(!output.status.success(), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("no executable body was recorded"),
        "{output:?}"
    );
}

const HANDED_BACK: &str = "\
Token has
    tag in 0 to 9
    n in 0 to 99
    size(self ref) in 0 to 99: self.n
    me(self ref) ref Token: self

Box has
    k in 0 to 99
    held Token
    inner(self ref) ref Token: self.held

peek(t ref Token) ref Token: t

relay(t ref Token) ref Token: peek(t)

pick(b ref Box) ref Token: b.held

choose(x ref Token, y ref Token, c in 0 to 1) ref Token: when c = 1 then x else y

via(t ref Token) in 0 to 198:
    p ref Token := peek(t)
    p.n + p.size

double(t mut Token):
    t.n :: t.n * 2 % 100

open(t Token) in 0 to 99:
    t is Token(tag, n)
    n

both(pair [Token; 2]) in 0 to 198: open(pair.[0]) + open(pair.[1])

unbox(b Box) in 0 to 99:
    b is Box(k, held)
    open(held)

";

const HANDED_BACK_MAIN: &str = "\
lent(a mut [Token; 2], g mut [[Token; 2]; 2], b ref [Box; 2], i in 0 to 1) in 0 to 250:
    p ref Token := peek(a.[i])
    x1 := p.n
    double(a.[i])
    q ref Token := relay(a.[i])
    x2 := (x1 * 3 + q.n) % 251
    double(g.[i].[1])
    r ref Token := (g.[i]).[1].me
    x3 := (x2 * 3 + r.size) % 251
    s ref Token := pick(b.[i])
    x4 := (x3 * 3 + s.n) % 251
    t ref Token := b.[1].inner
    x5 := (x4 * 3 + t.n) % 251
    u ref Token := choose(a.[0], b.[i].held, i)
    x6 := (x5 * 3 + u.n) % 251
    (x6 * 3 + via(b.[0].held)) % 251

#entry
start(n in 0 to 9) in 0 to 250:
    a: [Token(tag: 1, n: 10 + n), Token(tag: 2, n: 20 + n)]
    g: [[Token(tag: 1, n: 30 + n), Token(tag: 2, n: 40 + n)], [Token(tag: 3, n: 50 + n), Token(tag: 4, n: 60 + n)]]
    b := [Box(k: 1, held: Token(tag: 1, n: 70 + n)), Box(k: 2, held: Token(tag: 2, n: 80 + n))]
    seen := lent(a, g, b, n % 2)
    first := open(a.[0]) + open(a.[1])
    rows := g.[0].[1].n + g.[1].[1].n
    rest := both(g.[0]) + both(g.[1])
    boxes := unbox(b.[0]) + unbox(b.[1])
    (seen + first + rows + rest + boxes) % 251
";

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn handed_back(n: i32) -> i32 {
    let i = usize::try_from(n % 2).unwrap();
    let (mut a, held) = ([10 + n, 20 + n], [70 + n, 80 + n]);
    let mut g = [[30 + n, 40 + n], [50 + n, 60 + n]];
    let mut seen = a[i];
    a[i] = a[i] * 2 % 100;
    g[i][1] = g[i][1] * 2 % 100;
    let chosen = if i == 1 { a[0] } else { held[i] };
    for next in [a[i], g[i][1], held[i], held[1], chosen, held[0] * 2] {
        seen = (seen * 3 + next) % 251;
    }
    let rest: i32 = g.iter().flatten().sum();
    (seen + a[0] + a[1] + g[0][1] + g[1][1] + rest + held[0] + held[1]) % 251
}

/// `peek(t ref Token) ref Token: t` hands back the place it was lent, not a copy of what is there.
#[test]
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn a_ref_parameter_handed_back_is_the_place_it_was_lent() {
    let expected: Vec<_> = (0..4)
        .map(|n| (n, handed_back(i32::try_from(n).unwrap())))
        .collect();
    let main = HANDED_BACK_MAIN;
    runs(&format!("{HANDED_BACK}{main}"), &expected);
    let imports =
        "app.cells use Token, Box, peek, relay, pick, choose, via, double, open, both, unbox";
    runs_package(
        &format!("{imports}\n\n{main}"),
        Some(HANDED_BACK),
        &expected,
    );
}

const NO_PLACE: &str = "\
#unrestricted
Bit is in 0 to 1

#unrestricted
Count is in 0 to 99

#unrestricted
Small has
    a in 0 to 99
    b in 0 to 99

at(cells ref [Token; 2], i ref Bit) ref Token: cells.[i]

nth(cells ref [Token; 2], i Bit) ref Token: at(cells, i)

beside(t ref Token, s ref Small, k ref Count) ref Token: when s.b > k then t else peek(t)

inside(t ref Token, s ref Small) in 0 to 198:
    p ref Token := peek(t)
    p.n + s.b

seen(a ref [Token; 2], n in 0 to 9) in 0 to 250:
    s := Small(a: 1, b: n)
    p ref Token := at(a, 1)
    x1 := p.n
    q ref Token := nth(a, n % 2)
    x2 := (x1 * 3 + q.n) % 251
    r ref Token := beside(a.[0], s, 5)
    x3 := (x2 * 3 + r.n) % 251
    t ref Token := beside(a.[1], Small(a: 2, b: 7), n)
    x4 := (x3 * 3 + t.n) % 251
    (x4 * 3 + inside(a.[0], s)) % 251

#entry
start(n in 0 to 9) in 0 to 250:
    a: [Token(tag: 1, n: 10 + n), Token(tag: 2, n: 20 + n)]
    x := seen(a, n)
    (x + both(a)) % 251
";

/// A function that hands back an element is given each `ref` number and record by address, so a
/// literal, a number of another range and a record made for the call are given a place.
#[test]
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn what_has_no_place_is_lent_to_a_function_that_hands_one_back() {
    let expected: Vec<_> = (0..4)
        .map(|n| {
            let index = usize::try_from(n % 2).unwrap();
            let a = [10 + n, 20 + n];
            let seen = [a[index], a[0], a[1], a[0] + n]
                .iter()
                .fold(a[1], |seen, next| (seen * 3 + next) % 251);
            (usize::try_from(n).unwrap(), (seen + a[0] + a[1]) % 251)
        })
        .collect();
    runs(&format!("{HANDED_BACK}{NO_PLACE}"), &expected);
}

const WORKED_OUT: &str = "\
#unrestricted
Digit is in 0 to 9

read(g ref [[Token; 2]; 3], i in 0 to 9, j in 0 to 9) in 0 to 250:
    p ref Token := g.[i / 4].[(i + j) % 2]
    q ref Token := peek(g.[j & 1].[i >> 3])
    (g.[(i + j) % 3].[j % 2].n + p.n * 3 + q.size * 5) % 251

change(g mut [[Token; 2]; 3], i in 0 to 9):
    double(g.[i % 3].[i % 2])

digits(all ref [Digit; 10], i in 0 to 9) in 0 to 9:
    part ref [Digit; 3] := all.[i % 7; 9 / 3]
    part.[i % 3]

#entry
start(n in 0 to 9) in 0 to 250:
    g: [[Token(tag: 1, n: 10 + n), Token(tag: 2, n: 20 + n)], [Token(tag: 3, n: 30 + n), Token(tag: 4, n: 40 + n)], [Token(tag: 5, n: 50 + n), Token(tag: 6, n: 60 + n)]]
    change(g, n)
    seen := read(g, n, 9 - n) + read(g, 7, n)
    rest := both(g.[0]) + both(g.[1]) + both(g.[2])
    (seen + rest + digits([9, 8, 7, 6, 5, 4, 3, 2, 1, 0], n)) % 251
";

/// A row, a borrow kept in a local and a part of an array are each found where the index says.
#[test]
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn an_index_is_worked_out_wherever_it_is_written() {
    let expected = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9].map(|n: usize| {
        let mut g = [[10 + n, 20 + n], [30 + n, 40 + n], [50 + n, 60 + n]];
        g[n % 3][n % 2] = g[n % 3][n % 2] * 2 % 100;
        let read = |i: usize, j: usize| {
            (g[(i + j) % 3][j % 2] + g[i / 4][(i + j) % 2] * 3 + g[j & 1][i >> 3] * 5) % 251
        };
        let rest: usize = g.iter().flatten().sum();
        let total = read(n, 9 - n) + read(7, n) + rest + (9 - n % 7 - n % 3);
        (n, i32::try_from(total % 251).unwrap())
    });
    runs(&format!("{HANDED_BACK}{WORKED_OUT}"), &expected);
}

const METHODS: &str = "\
Counter has
    n in 0 to 99
    bump(self mut):
        self.n :: (self.n * 2 + 1) % 100
        return
    set(self mut, n in 0 to 99) in 0 to 99:
        before := self.n
        self.n :: n
        before
    me(self mut) mut Counter: self
    end(self) in 0 to 99:
        self is Counter(n)
        n

Held has pair [Counter; 2]

change(all mut [Counter; 3], i in 0 to 2, u in 0 to 9) in 0 to 99:
    all.[i].bump
    for at in 0 to u do
        all.[at % 3].bump
    when u > 4
        all.[1].bump
    all.[2].me.bump
    all.[i].set(all.[0].n)

inside(h mut Held, g mut [[Counter; 2]; 2], i in 0 to 1) in 0 to 99:
    h.pair.[i].bump
    g.[i].[1 - i].bump
    g.[1].[i].set(h.pair.[i].n)

pair(a [Counter; 2]) in 0 to 198: a.[0].end + a.[1].end

#entry
start(n in 0 to 9) in 0 to 250:
    all: [Counter(n: n), Counter(n: 10 + n), Counter(n: 20 + n)]
    before := change(all, n % 3, n)
    first := all.[0].end
    all.[0] :: Counter(n: 7)
    all.[0].bump
    ended := when n > 5 then all.[0].end + all.[1].end * 3 else all.[1].end * 5 + all.[0].end
    h: Held(pair: [Counter(n: 30 + n), Counter(n: 40 + n)])
    g: [[Counter(n: 50 + n), Counter(n: 60 + n)], [Counter(n: 70 + n), Counter(n: 80 + n)]]
    taken := inside(h, g, n % 2)
    h is Held(both)
    last := pair(both) + pair(g.[0]) * 3 + pair(g.[1]) * 7
    (before + first * 3 + ended + all.[2].end * 11 + taken * 13 + last) % 251
";

#[test]
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn a_method_changes_an_element_where_it_is_or_uses_it_up() {
    let bump = |n: &mut usize| *n = (*n * 2 + 1) % 100;
    let expected = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9].map(|n: usize| {
        let mut all = [n, 10 + n, 20 + n];
        bump(&mut all[n % 3]);
        for at in 0..=n {
            bump(&mut all[at % 3]);
        }
        if n > 4 {
            bump(&mut all[1]);
        }
        bump(&mut all[2]);
        let before = all[n % 3];
        all[n % 3] = all[0];
        let ended = 15 + all[1] * if n > 5 { 3 } else { 5 };
        let i = n % 2;
        let mut held = [30 + n, 40 + n];
        let mut g = [[50 + n, 60 + n], [70 + n, 80 + n]];
        bump(&mut held[i]);
        bump(&mut g[i][1 - i]);
        let taken = g[1][i];
        g[1][i] = held[i];
        let pair = |a: [usize; 2]| a[0] + a[1];
        let last = pair(held) + pair(g[0]) * 3 + pair(g[1]) * 7;
        let total = before + all[0] * 3 + ended + all[2] * 11 + taken * 13 + last;
        (n, i32::try_from(total % 251).unwrap())
    });
    runs(METHODS, &expected);
}

const CALLED: &str = "\
#unrestricted
Cell has n in 0 to 99

step(c mut Cell) in 0 to 1:
    before := c.n % 2
    c.n :: (c.n + 1) % 100
    before

flip(i in 0 to 1) in 0 to 1: 1 - i

reads(g ref [[Token; 2]; 2], i in 0 to 1, c mut Cell) in 0 to 250:
    a := g.[step(c)].[0].n
    b := peek(g.[step(c)].[flip(i)]).n
    p ref Token := g.[step(c)].[step(c)]
    q ref Token := peek(g.[flip(i)].[step(c)])
    row := both_of(g.[step(c)])
    (a + b * 3 + p.n * 5 + q.size * 7 + row * 11) % 251

both_of(row ref [Token; 2]) in 0 to 198: row.[0].n + row.[1].n

changes(g mut [[Token; 2]; 2], c mut Cell):
    double(g.[step(c)].[0])
    for at in 0 to 2 do
        double(g.[step(c)].[at % 2])
    p mut Token: g.[step(c)].[1]
    double(p)

kept(n in 0 to 9) in 0 to 250:
    a: [Token(tag: 1, n: 10 + n), Token(tag: 2, n: 20 + n), Token(tag: 3, n: 30 + n)]
    p ref Token := peek(a.[1])
    q ref Token := a.[n % 3]
    seen := p.n + q.n * 3
    r mut Token: a.[2]
    double(r)
    t mut Token: a.[n % 3]
    double(t)
    (seen + open(a.[0]) + open(a.[1]) * 5 + open(a.[2]) * 7) % 251

#entry
start(n in 0 to 9) in 0 to 250:
    g: [[Token(tag: 1, n: 10 + n), Token(tag: 2, n: 20 + n)], [Token(tag: 3, n: 30 + n), Token(tag: 4, n: 40 + n)]]
    c: Cell(n: n)
    changes(g, c)
    seen := reads(g, n % 2, c)
    rest := both(g.[0]) + both(g.[1]) * 3
    (seen + rest + c.n * 13 + kept(n)) % 251
";

/// A call in an index runs once, and an element of an array held here is borrowed where it lives.
#[test]
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn an_index_that_calls_runs_once_and_an_element_held_here_is_borrowed_in_place() {
    let double = |n: &mut usize| *n = *n * 2 % 100;
    let expected = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9].map(|n: usize| {
        let mut g = [[10 + n, 20 + n], [30 + n, 40 + n]];
        let mut c = n;
        let mut step = || {
            c += 1;
            (c - 1) % 2
        };
        double(&mut g[step()][0]);
        for at in 0..=2 {
            double(&mut g[step()][at % 2]);
        }
        double(&mut g[step()][1]);
        let flip = 1 - n % 2;
        let a = g[step()][0];
        let b = g[step()][flip];
        let p = g[step()][step()];
        let q = g[flip][step()];
        let row = g[step()];
        let seen = (a + b * 3 + p * 5 + q * 7 + (row[0] + row[1]) * 11) % 251;
        let rest = g[0][0] + g[0][1] + (g[1][0] + g[1][1]) * 3;
        let mut held = [10 + n, 20 + n, 30 + n];
        let kept = held[1] + held[n % 3] * 3;
        double(&mut held[2]);
        double(&mut held[n % 3]);
        let kept = (kept + held[0] + held[1] * 5 + held[2] * 7) % 251;
        let total = seen + rest + c * 13 + kept;
        (n, i32::try_from(total % 251).unwrap())
    });
    runs(&format!("{HANDED_BACK}{CALLED}"), &expected);
}

const READ_ONCE: &str = "\
Named has
    name(self ref) in 0 to 99

#unrestricted
Cell has n in 0 to 99

#unrestricted
Size is in 0 to 99
Size has Named
    name(self ref) in 0 to 99: self

count(c mut Cell) Cell:
    c.n :: (c.n + 1) % 100
    Cell(n: c.n * 3 % 100)

at(c mut Cell) in 0 to 1:
    c.n :: (c.n + 1) % 100
    c.n % 2

bounded(t has Named, v ref t, c mut Cell) in 0 to 250:
    (count(c).n + v.name) % 251

#entry
start(n in 0 to 9) in 0 to 250:
    c: Cell(n: n)
    all := [Cell(n: 10), Cell(n: 20)]
    a := count(c).n
    b := (count(c)).n
    d := all.[at(c)].n
    size Size := 10
    e := bounded(size, c)
    (a + b * 3 + d * 5 + e * 7 + c.n * 11) % 251
";

/// A field of what a call gives, or of an element found by one, is read with the call run once.
#[test]
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn a_field_of_what_a_call_gives_runs_the_call_once() {
    let expected = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9].map(|n: usize| {
        let a = (n + 1) * 3 % 100;
        let b = (n + 2) * 3 % 100;
        let d = [10, 20][(n + 3) % 2];
        let e = (n + 4) * 3 % 100 + 10;
        let total = a + b * 3 + d * 5 + e * 7 + (n + 4) * 11;
        (n, i32::try_from(total % 251).unwrap())
    });
    runs(READ_ONCE, &expected);
}
