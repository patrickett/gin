//! An operation written as plain Gin arithmetic becomes the one machine instruction that does it,
//! with no machine code written and nothing the compiler knows about the target: Gin lowers the
//! arithmetic and LLVM's instruction selection recognises it. Each test compiles one function
//! with optimizations and reads its machine code back.
#![cfg(target_arch = "aarch64")]

use std::path::Path;
use std::process::Command;

const WORD: &str = "#unrestricted\n#wrap\nWord is in 0 to 18446744073709551615\n";

/// The instructions of `app.<function>` built from `source` for release, without its `ret`.
fn instructions(source: &str, function: &str) -> Vec<String> {
    built(source, function)
}

fn built(source: &str, function: &str) -> Vec<String> {
    let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
    std::fs::create_dir_all(&target).unwrap();
    let directory = tempfile::Builder::new()
        .prefix("machine-idioms-")
        .tempdir_in(target)
        .unwrap();
    let root = directory.path();
    let write = |path: &str, text: &str| {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write(
        "app/mod.flask",
        "#settings\nmodule: \"app\"\nversion: 0.1.0\n",
    );
    write("app/main.gin", source);
    let out = root.join("out");
    let built = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "obj", "--profile", "release", "-o"])
        .arg(&out)
        .arg(root.join("app"))
        .output()
        .unwrap();
    assert!(built.status.success(), "{built:?}");
    disassembled(&out, &format!("app.{function}"))
}

fn disassembled(out: &Path, symbol: &str) -> Vec<String> {
    let objects: Vec<_> = std::fs::read_dir(out)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == "o"))
        .collect();
    let dump = Command::new("objdump")
        .args(["-d", "--no-show-raw-insn", "--no-leading-addr"])
        .arg(format!("--disassemble-symbols=_{symbol}"))
        .args(&objects)
        .output()
        .unwrap();
    let text = String::from_utf8(dump.stdout).unwrap();
    let start = text
        .lines()
        .position(|line| line.trim_end() == format!("<_{symbol}>:"))
        .unwrap_or_else(|| panic!("no {symbol} in\n{text}"));
    text.lines()
        .skip(start + 1)
        .take_while(|line| !line.trim().is_empty())
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|line| line != "ret")
        .collect()
}

#[test]
fn a_rotate_written_as_two_shifts_is_one_rotate_instruction() {
    let source = format!("{WORD}\nrotate(x Word) Word: (x << 8) | (x >> 56)\n");
    let found = instructions(&source, "rotate");
    assert_eq!(found, ["ror x0, x0, #0x38"], "{found:?}");
}

#[test]
fn a_byte_swap_written_as_masks_and_shifts_is_one_reverse_instruction() {
    let source = format!(
        "{WORD}\nswap(x Word) Word:\n    ((x & 255) << 56) | (((x >> 8) & 255) << 48) | (((x >> 16) & 255) << 40)\n        | (((x >> 24) & 255) << 32) | (((x >> 32) & 255) << 24) | (((x >> 40) & 255) << 16)\n        | (((x >> 48) & 255) << 8) | (x >> 56)\n"
    );
    let found = instructions(&source, "swap");
    assert_eq!(found, ["rev x0, x0"], "{found:?}");
}

/// arm64 counts bits with its vector `cnt`; the formula's shifts, masks and multiply are gone.
/// Gin arithmetic is exact, so the product is wrapped into a `Word` before its top byte is read,
/// as the formula means.
#[test]
fn bits_counted_with_the_parallel_formula_use_the_count_instruction() {
    let source = format!(
        "{WORD}\nones(x Word) Word:\n    a Word: x - ((x >> 1) & 6148914691236517205)\n    b Word: (a & 3689348814741910323) + ((a >> 2) & 3689348814741910323)\n    c Word: (b + (b >> 4)) & 1085102592571150095\n    d Word: c * 72340172838076673\n    d >> 56\n"
    );
    let found = instructions(&source, "ones");
    assert!(found.iter().any(|i| i.starts_with("cnt")), "{found:?}");
    assert!(!found.iter().any(|i| i.starts_with("mul")), "{found:?}");
}

/// A choice between two values with no work in either arm is a compare and a conditional select,
/// with no branch.
#[test]
fn the_smaller_and_larger_of_two_values_are_a_compare_and_a_select() {
    let source = format!(
        "{WORD}\nsmaller(a Word, b Word) Word: when a < b then a else b\n\nlarger(a Word, b Word) Word: when a < b then b else a\n"
    );
    assert_eq!(
        instructions(&source, "smaller"),
        ["cmp x0, x1", "csel x0, x0, x1, lo"]
    );
    assert_eq!(
        instructions(&source, "larger"),
        ["cmp x0, x1", "csel x0, x0, x1, hi"]
    );
}

/// Trailing zeros counted by shifting left until nothing is left, the counter a wrapping `Word`
/// so it needs no bound of its own, is a bit reverse and a count of leading zeros.
#[test]
fn trailing_zeros_counted_in_a_loop_are_a_reverse_and_a_leading_zero_count() {
    let source = format!(
        "{WORD}\nzeros(x Word) Word:\n    v Word: x\n    i Word: 64\n    while v > 0 do\n        v :: v << 1\n        i :: i - 1\n    i\n"
    );
    assert_eq!(
        instructions(&source, "zeros"),
        ["rbit x8, x0", "clz x0, x8"]
    );
}

/// Choosing by masking both numbers, rather than by a `when`, compiles to no jump: both inputs
/// are read whichever is chosen.
#[test]
fn a_select_by_masking_has_no_jump() {
    let source = "pick(flag in 0 to 1, chosen in 0 to 18446744073709551615, other in 0 to 18446744073709551615) in 0 to 18446744073709551615:\n    mask in 0 to 18446744073709551615: flag * 18446744073709551615\n    (chosen & mask) | (other & (mask ^ 18446744073709551615))\n";
    let found = instructions(source, "pick");
    let jumps = |opcode: &str| {
        ["b", "br", "cbz", "cbnz", "tbz", "tbnz"].contains(&opcode) || opcode.starts_with("b.")
    };
    assert!(
        !found.iter().any(|i| jumps(i.split(' ').next().unwrap())),
        "{found:?}"
    );
    assert!(found.iter().any(|i| i.contains("x1")), "{found:?}");
    assert!(found.iter().any(|i| i.contains("x2")), "{found:?}");
}

const WIDE: &str =
    "#unrestricted\n#wrap\nWide is in 0 to 340282366920938463463374607431768211455\n";

/// A 128-bit number lives in two registers, and adding two is an add that sets the carry and an
/// add that takes it.
#[test]
fn adding_two_128_bit_numbers_is_an_add_and_an_add_with_carry() {
    let source = format!("{WIDE}\nsum(a Wide, b Wide) Wide: a + b\n");
    assert_eq!(
        instructions(&source, "sum"),
        ["adds x0, x0, x2", "adc x1, x3, x1"]
    );
}
