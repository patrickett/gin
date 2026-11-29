//! Speed of passing and matching unions in registers, for each case of
//! `support/union_register_corpus.rs`, two ways, across objects, in one process run each:
//!
//! - `<case>`: a driver calls `make` then `score` 20 million times. `make` tests the member just
//!   before `score` does, so `score`'s branches are predicted well: this favours branches.
//! - `<case>/scattered`: a million values made first, then scored 20 times over in scrambled
//!   order, so nothing predicts which member comes next: this favours branch-free selects.
//!
//! The cases whose register form does not change (`no_data`, `byte_result`) are the controls.
//!
//! ```text
//! cargo bench -p ginc --bench union_registers -- --save-baseline pre-registers
//! # ... change the register form ...
//! cargo bench -p ginc --bench union_registers -- --baseline pre-registers
//! ```
#[path = "support/union_register_corpus.rs"]
mod union_register_corpus;

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use std::time::Duration;

const CALLS: u64 = 20_000_000;
/// Rounds of the scattered program: each scores `SCATTERED_VALUES` (about a million) values.
const ROUNDS: u64 = 20;

fn union_registers(c: &mut Criterion) {
    let mut group = c.benchmark_group("union_registers");
    group
        .sample_size(10)
        .warm_up_time(Duration::from_millis(500))
        .measurement_time(Duration::from_secs(3))
        .throughput(Throughput::Elements(CALLS));
    for case in union_register_corpus::CASES {
        let built = union_register_corpus::build(case, "release");
        eprintln!("{:<14} {} registers", case.label, built.returned);
        assert_eq!(
            union_register_corpus::run(&built.program, CALLS),
            union_register_corpus::expected_total(CALLS)
        );
        group.bench_function(case.label, |bencher| {
            bencher.iter(|| union_register_corpus::run(&built.program, CALLS))
        });
        assert_eq!(
            union_register_corpus::run(&built.scattered, ROUNDS),
            union_register_corpus::expected_scattered(ROUNDS)
        );
        group.bench_function(format!("{}/scattered", case.label), |bencher| {
            bencher.iter(|| union_register_corpus::run(&built.scattered, ROUNDS))
        });
    }
    group.finish();
}

criterion_group!(benches, union_registers);
criterion_main!(benches);
