//! Arithmetic between a number of a whole unsigned register and one that may be negative: no one
//! reading of 64 bits holds both, and the result is still exact.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

#[path = "support/package.rs"]
mod support;
use std::process::Command;

/// Builds a program whose `f`, of two numbers up to the top of a `Word`, is `function`, in each profile, and checks its
/// result, by its remainder by 251, for each input 0 to 9: `x` and `w` are `n` and `9 - n` times
/// numbers that take 9 of them to the top of a `Word`.
fn runs(function: &str, expected: impl Fn(i128, i128) -> i128) {
    for profile in ["debug", "release"] {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let source = format!(
            "\
core.os.arm64 use Word

{function}
#entry
start(n in 0 to 9) in 0 to 250:
    f(n * 2049638230412172401, (9 - n) * 2049638230412172399 + 3) % 251
"
        );
        support::write_program(root, "app", &source);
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
        assert!(output.status.success(), "{profile}: {source}: {output:?}");
        for n in 0..10i128 {
            let x = n * 2_049_638_230_412_172_401;
            let w = (9 - n) * 2_049_638_230_412_172_399 + 3;
            assert_eq!(
                support::status(&program, n as usize).map(i128::from),
                Some(expected(x, w) % 251),
                "{profile}: {n}: {function}"
            );
        }
    }
}

#[test]
fn and_of_a_word_and_a_shifted_number_that_may_be_negative() {
    runs(
        "\
f(x Word, w Word) Word:
    m: x ^ (x - 1)
    w & (m >> 8)
",
        |x, w| w & ((x ^ (x - 1)) >> 8),
    );
    runs(
        "\
f(x in 0 to 18446744073709551615, w in 0 to 18446744073709551615) in 0 to 18446744073709551615:
    m: x - 1
    (m >> 8) & w
",
        |x, w| ((x - 1) >> 8) & w,
    );
}

#[test]
fn and_of_a_word_and_a_shifted_number_a_guard_keeps_from_zero() {
    runs(
        "\
f(x Word, w Word) Word:
    when
        x > 0
            m: x - 1
            w & (m >> 8)
        else 0
",
        |x, w| if x > 0 { w & ((x - 1) >> 8) } else { 0 },
    );
}

#[test]
fn quotient_and_remainder_of_a_number_that_may_be_negative_by_a_word() {
    runs(
        "\
f(x in 0 to 18446744073709551615, w in 1 to 18446744073709551615) in 0 to 18446744073709551615:
    m: (x >> 2) - 5
    m / w + m % w + 100
",
        |x, w| {
            let m = (x >> 2) - 5;
            m / w + m % w + 100
        },
    );
}
