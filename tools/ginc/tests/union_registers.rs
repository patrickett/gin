//! How many registers each union travels in, and that every case still computes what its
//! source says. Speed is measured by `cargo bench -p ginc --bench union_registers`.
#[path = "../benches/support/union_register_corpus.rs"]
mod union_register_corpus;

use union_register_corpus::{CASES, build, expected_scattered, expected_total, run};

#[test]
fn each_union_travels_in_its_stated_registers_and_computes_the_same() {
    println!("\n{:<14} {:>9}  why", "case", "registers");
    let mut failures = Vec::new();
    for case in CASES {
        let built = build(case, "debug");
        println!("{:<14} {:>9}  {}", case.label, built.returned, case.why);
        if built.returned != case.registers || built.taken != case.registers {
            failures.push(format!(
                "{}: expected {} registers, `make` returns {} and `score` takes {}",
                case.label, case.registers, built.returned, built.taken
            ));
        }
        let scattered = run(&built.scattered, 1);
        if scattered != expected_scattered(1) {
            failures.push(format!(
                "{}: scattered computed {scattered}, expected {}",
                case.label,
                expected_scattered(1)
            ));
        }
        let total = run(&built.program, 1000);
        if total != expected_total(1000) {
            failures.push(format!(
                "{}: computed {total}, expected {}",
                case.label,
                expected_total(1000)
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
