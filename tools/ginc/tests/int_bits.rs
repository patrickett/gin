//! `core.int.bits` is machine code that `core.os.macho` assembled: each function gives what Rust
//! does for the same numbers.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[path = "support/package.rs"]
mod package;

use std::process::Command;

use package::{link_libraries, manifest};

const NUMBERS: [u64; 9] = [
    0,
    1,
    2,
    0xFF,
    0x0102_0304_0506_0708,
    0x7FFF_FFFF_FFFF_FFFF,
    0x8000_0000_0000_0000,
    0xDEAD_BEEF_CAFE_F00D,
    u64::MAX,
];

/// How many of `calls`, each with the number it should give, a program finds right, built for
/// debugging and for release.
fn right(calls: &[(String, u64)]) -> i32 {
    let checks: String = calls
        .iter()
        .enumerate()
        .map(|(k, (call, expected))| {
            format!("    r{k}: {call}\n    when r{k} = {expected}\n        right :: right + 1\n")
        })
        .collect();
    let source = format!(
        "core.int.bits use leading_zeros, multiply_high, reverse_bytes
core.os.darwin use Process

#entry
start(process Process):
    right in 0 to 255: 0
{checks}    process.exit(right)
"
    );
    let directory = tempfile::tempdir().unwrap();
    link_libraries(directory.path());
    std::fs::write(directory.path().join("mod.flask"), manifest("app")).unwrap();
    std::fs::write(directory.path().join("main.gin"), &source).unwrap();
    let [debug, release] = ["debug", "release"].map(|profile| {
        let program = directory.path().join(profile);
        let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
            .args(["--profile", profile, "--emit", "exe", "--output"])
            .arg(&program)
            .arg(directory.path())
            .output()
            .unwrap();
        let messages = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{source}\n{messages}");
        Command::new(&program).status().unwrap().code().unwrap()
    });
    assert_eq!(debug, release, "{source}");
    debug
}

#[test]
fn leading_zeros_and_reversed_bytes_are_those_of_the_number() {
    let calls: Vec<_> = NUMBERS
        .iter()
        .flat_map(|n| {
            [
                (format!("leading_zeros({n})"), u64::from(n.leading_zeros())),
                (format!("reverse_bytes({n})"), n.swap_bytes()),
            ]
        })
        .collect();
    assert_eq!(right(&calls), calls.len() as i32);
}

#[test]
fn a_high_product_is_what_the_low_one_drops() {
    let calls: Vec<_> = NUMBERS
        .iter()
        .flat_map(|a| NUMBERS.map(|b| (*a, b)))
        .step_by(4)
        .map(|(a, b)| {
            let high = (u128::from(a) * u128::from(b)) >> 64;
            (format!("multiply_high({a}, {b})"), high as u64)
        })
        .collect();
    assert_eq!(right(&calls), calls.len() as i32);
}

#[test]
fn a_wrong_answer_is_counted_as_one() {
    let calls = [
        ("reverse_bytes(1)".to_owned(), 1),
        ("leading_zeros(1)".to_owned(), 63),
    ];
    assert_eq!(right(&calls), 1);
}
