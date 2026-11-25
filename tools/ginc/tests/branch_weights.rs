//! How likely a comparison is to hold, from the checker's ranges, is passed to LLVM with
//! `llvm.intr.expect.with.probability`: the share of the values a number may hold for which it
//! holds, each value taken as equally likely. LLVM lays out the likely path first by it.
use std::process::Command;

fn mlir(source: &str) -> String {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("input.gin");
    std::fs::write(&path, source).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "mlir"])
        .arg(&path)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn probabilities(text: &str) -> Vec<&str> {
    text.match_indices("prob = ")
        .map(|(at, _)| &text[at + 7..at + 15])
        .collect()
}

#[test]
fn a_comparison_is_weighed_by_the_share_of_values_that_pass_it() {
    let text = mlir("rare(n in 0 to 99) in 0 to 100:\n    when n < 3 then return 0\n    n + 1\n");
    assert_eq!(probabilities(&text), ["0.030000"], "{text}");
}

/// `n is in 1 to 3` is a flag built from two comparisons; the choice on it is weighed by how
/// often the flag is 1, through the arithmetic it is made from (`r` is `n % 4` of a large `n`,
/// so `r` itself stands in, each of its four values equally likely).
#[test]
fn a_membership_is_weighed_through_the_flag_it_is_chosen_on() {
    let text = mlir(
        "pick(n in 0 to 1000000000) in 0 to 3:\n    r in 0 to 3: n % 4\n    when r is in 1 to 3 then return r\n    0\n",
    );
    let found = probabilities(&text);
    assert!(!found.is_empty(), "{text}");
    assert!(found.iter().all(|found| *found == "0.750000"), "{text}");
}

/// A number with too many values to try is not weighed: nothing is assumed of it.
#[test]
fn a_number_with_too_many_values_is_not_weighed() {
    let text =
        mlir("rare(n in 0 to 1000000) in 0 to 1000001:\n    when n < 3 then return 0\n    n + 1\n");
    assert!(!text.contains("expect"), "{text}");
}
