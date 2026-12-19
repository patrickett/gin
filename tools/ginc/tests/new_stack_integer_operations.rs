//! Division, remainder, bit operations and shifts lower to real artifacts and compute what the
//! source says for every input, under `lli`; and the ones the machine could not run safely are
//! refused rather than lowered.
#[path = "support/call_main.rs"]
mod call_main;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

fn fixture(text: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("input.gin");
    std::fs::write(&path, text).unwrap();
    (directory, path)
}

fn emit(path: &Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_ginc"))
        .arg("--emit")
        .arg("mlir")
        .arg(path)
        .output()
        .unwrap()
}

fn mlir(text: &str) -> String {
    let (_directory, path) = fixture(text);
    let output = emit(&path);
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn pipe(program: &str, arguments: &[&str], input: &str) -> String {
    let mut child = Command::new(program)
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{program}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// Run the lowered `function` for each `n` in `0..=9` under `lli`, the input being the number of
/// arguments so nothing is known at compile time, and compare with `expected`.
fn run_every_input(source: &str, function: &str, expected: impl Fn(i64) -> i64) {
    let text = mlir(source);
    let start = text.find("module {").unwrap();
    let end = text.rfind("\n}").unwrap() + 2;
    let wrapper = call_main::with_main(&text[start..end], function);
    let lowered = pipe(
        "mlir-opt",
        &[
            "--convert-scf-to-cf",
            "--convert-arith-to-llvm",
            "--convert-cf-to-llvm",
            "--convert-func-to-llvm",
            "--reconcile-unrealized-casts",
        ],
        &wrapper,
    );
    let llvm = pipe("mlir-translate", &["--mlir-to-llvmir"], &lowered);
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("lowered.ll");
    std::fs::write(&file, llvm).unwrap();
    for n in 0..=9i64 {
        let status = Command::new("lli")
            .arg(&file)
            .args(vec!["x"; n as usize])
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(expected(n) as i32), "{function}({n})");
    }
}

#[test]
fn division_and_remainder_emit_signed_operations_and_compute_every_input() {
    let source = "d(n in 0 to 9) in 0 to 9: return n / 2\nr(n in 0 to 9) in 0 to 4: return n % 5\nneg(n in 0 to 9) in 0 to 20:\n    k in 0 to 9: n\n    return 10 + (k - 5) / 2\n";
    let text = mlir(source);
    assert!(
        text.contains("arith.divsi") && text.contains("arith.remsi"),
        "{text}"
    );
    run_every_input(source, "d", |n| n / 2);
    run_every_input(source, "r", |n| n % 5);
    // Truncation toward zero for a negative dividend: (n - 5) / 2 in Rust is the same.
    run_every_input(source, "neg", |n| 10 + (n - 5) / 2);
}

#[test]
fn the_bit_operations_and_shifts_compute_every_input() {
    let source = "b(n in 0 to 9) in 0 to 15: return (n & 5) | (n ^ 3)\nl(n in 0 to 9) in 0 to 72: return n << 3\nr(n in 0 to 9) in 0 to 9: return n >> 1\n";
    let text = mlir(source);
    for op in [
        "arith.andi",
        "arith.ori",
        "arith.xori",
        "arith.shli",
        "arith.shrsi",
    ] {
        assert!(text.contains(op), "{op}: {text}");
    }
    run_every_input(source, "b", |n| (n & 5) | (n ^ 3));
    run_every_input(source, "l", |n| n << 3);
    run_every_input(source, "r", |n| n >> 1);
}

/// Shifts and bit operations whose operands are wider than a register are computed exactly in
/// 128 bits, as addition and multiplication are.
#[test]
fn the_bit_operations_and_shifts_of_wide_numbers_compute_every_input() {
    let source = "h(n in 0 to 9) in 0 to 15: return (n * 18446744073709551615) >> 64\nw(n in 0 to 9) in 0 to 15: return ((n << 64) | n) >> 64\n";
    run_every_input(source, "h", |n| {
        ((i128::from(n) * i128::from(u64::MAX)) >> 64) as i64
    });
    run_every_input(source, "w", |n| n);
}

/// A 128-bit number is passed to a function and back in two registers, and a sum past 2^128
/// wraps into it: `2^128 - 1 - n + 3` is `2 - n`, below zero for `n > 2` and so near 2^128.
#[test]
fn a_128_bit_number_passes_through_a_call_and_wraps() {
    let source = "\
#unrestricted
#wrap
Wide is in 0 to 340282366920938463463374607431768211455

sum(a Wide, b Wide) Wide: a + b

shifted(n in 0 to 9) Wide: sum(340282366920938463463374607431768211455 - n, 3)

top(n in 0 to 9) in 0 to 255: shifted(n) >> 120

bottom(n in 0 to 9) in 0 to 255: shifted(n) & 255
";
    let wrapped = |n: i64| u128::MAX.wrapping_sub(n as u128).wrapping_add(3);
    run_every_input(source, "top", |n| (wrapped(n) >> 120) as i64);
    run_every_input(source, "bottom", |n| (wrapped(n) & 255) as i64);
}

/// A loop carries a 128-bit number in two registers: doubling `2^127 + n` wraps past 2^128 on
/// the first pass, and each pass after doubles what is left.
#[test]
fn a_loop_carries_a_128_bit_number() {
    let source = "\
#unrestricted
#wrap
Wide is in 0 to 340282366920938463463374607431768211455

doubled(n in 0 to 9) in 0 to 255:
    v Wide: 170141183460469231731687303715884105728 + n
    i in 0 to 9: 0
    while i < 3 do
        v :: v + v
        i :: i + 1
    low in domain of Wide: v
    low & 255
";
    run_every_input(source, "doubled", |n| {
        let mut v = (1u128 << 127) + n as u128;
        for _ in 0..3 {
            v = v.wrapping_add(v);
        }
        (v & 255) as i64
    });
    let counted = source.replace(
        "    i in 0 to 9: 0\n    while i < 3 do\n        v :: v + v\n        i :: i + 1\n",
        "    for i in 0 to n do\n        v :: v + v\n",
    );
    assert!(counted.contains("for i in 0 to n"));
    assert!(mlir(&counted).contains("scf.for"));
    run_every_input(&counted, "doubled", |n| {
        let mut v = (1u128 << 127) + n as u128;
        for _ in 0..=n {
            v = v.wrapping_add(v);
        }
        (v & 255) as i64
    });
}

/// A record with a 128-bit field is passed and returned in its registers, the field taking two.
#[test]
fn a_record_holds_a_128_bit_field() {
    let source = "\
#unrestricted
#wrap
Wide is in 0 to 340282366920938463463374607431768211455

#unrestricted
Pair has
    big Wide
    small in 0 to 9

make(n in 0 to 9) Pair: Pair(big: 340282366920938463463374607431768211455 - n, small: n)

top(n in 0 to 9) in 0 to 136:
    p: make(n)
    big in domain of Wide: p.big
    (big >> 121) + p.small

bottom(n in 0 to 9) in 0 to 255:
    p: make(n)
    big in domain of Wide: p.big
    big & 255
";
    run_every_input(source, "top", |n| {
        ((u128::MAX - n as u128) >> 121) as i64 + n
    });
    run_every_input(source, "bottom", |n| ((u128::MAX - n as u128) & 255) as i64);
}

/// A union whose payload is a 128-bit number travels as its tag and the payload's two registers.
#[test]
fn a_union_holds_a_128_bit_payload() {
    let source = "\
#unrestricted
#wrap
Wide is in 0 to 340282366920938463463374607431768211455

#unrestricted
Found is .Value(Wide) or .Missing

find(n in 0 to 9) Found:
    when n = 0 then return .Missing
    .Value(340282366920938463463374607431768211455 - n)

top(n in 0 to 9) in 0 to 255: when find(n) is
    .Value(big) then (big >> 120)
    .Missing then 7
";
    run_every_input(source, "top", |n| {
        if n == 0 {
            7
        } else {
            ((u128::MAX - n as u128) >> 120) as i64
        }
    });
    // A payload whose range leaves values free: one of them can stand for `.Missing`.
    let narrower = source
        .replace("Found is .Value(Wide)", "Found is .Value(Big)")
        .replace(
            "340282366920938463463374607431768211455 - n",
            "1267650600228229401496703205376 - n",
        )
        .replace("(big >> 120)", "(big >> 93)")
        .replace(
            "#unrestricted\nFound",
            "#unrestricted\nBig is in 0 to 1267650600228229401496703205376\n\n#unrestricted\nFound",
        );
    assert!(narrower.contains(".Value(Big)") && narrower.contains("Big is in"));
    run_every_input(&narrower, "top", |n| {
        if n == 0 {
            7
        } else {
            (((1u128 << 100) - n as u128) >> 93) as i64
        }
    });
    // The number itself a member of the union, with no case around it.
    let bare = source
        .replace("Found is .Value(Wide)", "Found is Wide")
        .replace(
            "    .Value(340282366920938463463374607431768211455 - n)",
            "    w Wide: 340282366920938463463374607431768211455 - n\n    w",
        )
        .replace(
            ".Value(big) then (big >> 120)",
            "big in domain of Wide then big >> 120",
        );
    assert!(bare.contains("Found is Wide or") && bare.contains("big in domain of Wide then"));
    run_every_input(&bare, "top", |n| {
        if n == 0 {
            7
        } else {
            ((u128::MAX - n as u128) >> 120) as i64
        }
    });
}

/// The point of treating a division as something that must not be speculated: a guard that
/// excludes a zero divisor must stop the division from running, so the lowering puts it in a
/// branch. If it were computed beside the select (as a pure arm is), `lli` would trap on n = 0.
#[test]
fn a_guarded_division_never_runs_with_a_zero_divisor() {
    let source = "g(n in 0 to 9) in 0 to 9:\n    when n = 0 then return 7\n    return 9 / n\n";
    let text = mlir(source);
    assert!(
        text.contains("scf.if"),
        "the division is in a branch: {text}"
    );
    run_every_input(source, "g", |n| if n == 0 { 7 } else { 9 / n });
    let value = "v(n in 0 to 9) in 0 to 9: return when n = 0 then 7 else 9 / n\n";
    assert!(mlir(value).contains("scf.if"));
    run_every_input(value, "v", |n| if n == 0 { 7 } else { 9 / n });
}

#[test]
fn a_function_that_divides_is_not_speculated_either() {
    let source = "inv(n in 1 to 9) in 0 to 9: return 9 / n\nh(n in 0 to 9) in 0 to 9:\n    when n = 0 then return 7\n    return inv(n)\n";
    let text = mlir(source);
    assert!(text.contains("scf.if"), "the call is in a branch: {text}");
    run_every_input(source, "h", |n| if n == 0 { 7 } else { 9 / n });
}

// ---- negative controls: refused, not lowered ------------------------------------------------

fn refused(source: &str) {
    let (_directory, path) = fixture(source);
    let output = emit(&path);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(
        !String::from_utf8_lossy(&output.stdout).contains("func.func"),
        "{output:?}"
    );
}

#[test]
fn a_shift_whose_result_does_not_fit_128_bits_is_refused() {
    // Exact at the checker's width, but in no two registers: the lowering fails closed.
    refused(
        "big(n in 0 to 9) in 0 to 100000000000000000000000000000000000000000: return n << 130\n",
    );
}

#[test]
fn a_shift_amount_the_machine_could_not_take_is_refused() {
    // The checker accepts amounts to 254; a shift by 64 or more bits is undefined in the machine.
    refused("z(m in 0 to 100) in 0 to 0: return 0 << m\n");
}

/// A chain of `and` tests used to share its arms, so an arm that divides was refused. The tests
/// are now one count (each is 1 or 0), so the arm is in a branch of its own and runs only when the
/// whole chain holds; every input agrees with the checker, including the ones the chain excludes.
#[test]
fn a_division_in_an_arm_a_chain_guards_runs_only_when_the_chain_holds() {
    let source =
        "c(n in 0 to 9) in 0 to 9:\n    when n > 0 and n < 8 then return 9 / n\n    return 1\n";
    let text = mlir(source);
    assert!(
        text.contains("scf.if"),
        "the division is in a branch: {text}"
    );
    run_every_input(source, "c", |n| if n > 0 && n < 8 { 9 / n } else { 1 });
    // An `or` chain, and a membership test, the same.
    let either =
        "e(n in 0 to 9) in 0 to 9:\n    when n = 0 or n > 7 then return 1\n    return 9 / n\n";
    run_every_input(either, "e", |n| if n == 0 || n > 7 { 1 } else { 9 / n });
    let within =
        "w(n in 0 to 9) in 0 to 9:\n    when n is in 1 to 7 then return 9 / n\n    return 2\n";
    run_every_input(
        within,
        "w",
        |n| if (1..=7).contains(&n) { 9 / n } else { 2 },
    );
}

// ---- unsigned 64-bit operands past `i64::MAX` ----------------------------------------------

/// Numbers above `i64::MAX` are held in a register as their unsigned bits; a signed division,
/// remainder or right shift would read them as negative.
#[test]
fn unsigned_words_divide_and_shift_as_unsigned() {
    let source = "\
d(n in 0 to 9) in 0 to 10:
    big in 0 to 18446744073709551615: 18446744073709551615 - n
    return big / 1844674407370955161
r(n in 0 to 9) in 0 to 9:
    big in 0 to 18446744073709551615: 18446744073709551615 - n
    return big % 10
s(n in 0 to 9) in 0 to 15:
    big in 0 to 18446744073709551615: 18446744073709551615 - n * 1152921504606846976
    return big >> 60
";
    let text = mlir(source);
    for op in ["arith.divui", "arith.remui", "arith.shrui"] {
        assert!(text.contains(op), "{op}: {text}");
    }
    run_every_input(source, "d", |n| {
        ((u64::MAX - n as u64) / 1844674407370955161) as i64
    });
    run_every_input(source, "r", |n| ((u64::MAX - n as u64) % 10) as i64);
    run_every_input(source, "s", |n| {
        ((u64::MAX - n as u64 * (1 << 60)) >> 60) as i64
    });
}

/// The product of two `U64`s reaches past `i128::MAX`: it is held in 128 bits and compared
/// unsigned, or a product above 2^127 would read as negative and pass for a small one.
#[test]
fn a_product_of_unsigned_words_is_compared_unsigned_in_128_bits() {
    let source = "\
spread(n in 0 to 9) in 0 to 18446744073709551615: return when n = 0 then 4294967295 else 18446744073709551615 - n
m(n in 0 to 9) in 0 to 1:
    x in 0 to 18446744073709551615: spread(n)
    product: x * x
    return when product is in 0 to 18446744073709551615 then 1 else 0
";
    run_every_input(source, "m", |n| i64::from(n == 0));
}

/// The product of two `U64`s reaches past `i128::MAX`, so dividing it must divide unsigned: a
/// signed division reads a product above 2^127 as negative.
#[test]
fn a_product_of_unsigned_words_divides_unsigned_in_128_bits() {
    let source = "\
quotient(n in 0 to 9) in 0 to 255:
    a in 0 to 18446744073709551615: 18446744073709551615 - n
    c in 1 to 10: n + 1
    q: (a * a) / c
    q >> 120
";
    run_every_input(source, "quotient", |n| {
        let a = u128::from(u64::MAX - n as u64);
        ((a * a / (n as u128 + 1)) >> 120) as i64
    });
}

/// A remainder of a number past a register is worked in 128 bits as a division is: signed when
/// both fit `i128`, unsigned when the product of two `U64`s reaches past it.
#[test]
fn a_remainder_of_a_wide_number_is_worked_in_128_bits() {
    let source = "\
past(n in 0 to 9) in 0 to 9:
    a in 0 to 18446744073709551615: 18446744073709551615 - n
    (a + 9) % 10
product(n in 0 to 9) in 0 to 9:
    a in 0 to 18446744073709551615: 18446744073709551615 - n
    (a * a) % 10
";
    run_every_input(source, "past", |n| {
        ((u128::from(u64::MAX - n as u64) + 9) % 10) as i64
    });
    run_every_input(source, "product", |n| {
        let a = u128::from(u64::MAX - n as u64);
        (a * a % 10) as i64
    });
}

/// A choice between two values of a domain over more than 64 bits yields the one `i128` each
/// value is held in, whether it is written `when … then … else` or `when … is`.
#[test]
fn a_choice_between_128_bit_domain_values_yields_one_value() {
    let source = "\
#unrestricted
Big is in 0 to 1267650600228229401496703205376

#unrestricted
Small is in 0 to 9

#unrestricted
Slot is .Vacant or .Full(Small)

pick(n in 0 to 9, a Big, b Big) Big: when n > 4 then a else b

slot(n in 0 to 9) Slot: when n > 4 then .Full(n) else .Vacant

matched(s Slot, a Big, b Big) Big: when s is
    .Vacant then b
    .Full(k) then a

high(c Big) in 0 to 255:
    m in domain of Big: c
    m >> 93

picked(n in 0 to 9) in 0 to 255:
    a Big: 1267650600228229401496703205376 - n
    b Big: n
    high(pick(n, a, b))

chosen(n in 0 to 9) in 0 to 255:
    a Big: 1267650600228229401496703205376 - n
    b Big: n
    high(matched(slot(n), a, b))
";
    let expected = |n: i64| {
        if n > 4 {
            (((1u128 << 100) - n as u128) >> 93) as i64
        } else {
            0
        }
    };
    run_every_input(source, "picked", expected);
    run_every_input(source, "chosen", expected);
}

/// A value bound once and read twice inside a wrapping operand is computed once: reading it
/// twice must not define its 128-bit form twice.
#[test]
fn a_wrap_reads_a_bound_value_twice() {
    let source = "\
#unrestricted
#wrap
Word is in 0 to 18446744073709551615

twice(n in 0 to 9) in 0 to 255:
    x in 0 to 18446744073709551615: 18446744073709551615 - n
    t: x * x * x
    v Word: t + t
    low in domain of Word: v
    low & 255
";
    run_every_input(source, "twice", |n| {
        let x = u64::MAX - n as u64;
        let t = x.wrapping_mul(x).wrapping_mul(x);
        (t.wrapping_add(t) & 255) as i64
    });
}
