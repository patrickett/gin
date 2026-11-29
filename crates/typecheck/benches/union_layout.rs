//! Speed of reading sums laid out by the baseline rule (an 8-byte hash tag and one payload area)
//! and by the current rule (`typecheck::sum_layout_in_file`), for each case of
//! `support/union_corpus.rs`.
//!
//! Two operations over an array of values:
//!
//! - `match`: decode each value in order as a `when` would (find the member, read its data).
//! - `count`: count the values that are the first member, as compiled `is` would: one compare
//!   against what marks that member (its tag, or the niche's range), not finding the member.
//! - `lookup`: `match`, visiting values in random order. Each read may miss the cache, so how many
//!   values fit in cache matters: this is where a smaller value should pay most.
//!
//! Every rule decodes without branching (members come in random order, and a mispredicted branch
//! would swamp what the layout changes). Measured on an Apple M1 Pro, sequential
//! scans (`match`, `count`) are bound by work per value, not memory bandwidth, even at 1 byte per
//! value; `lookup` is where size shows.
//!
//! Each at two array lengths:
//!
//! - `cached`: 4 Ki values, which fit in cache under either rule.
//! - `streamed`: 16 Mi values (16-512 MB), which do not.
//!
//! Cases whose size does not change (`u64_full`, `u64_record`, `two_u64`) are the controls: any
//! difference there is decoding (a small tag against comparing a 64-bit hash), not size. A case
//! benefits from its smaller size by as much as it beats the controls.
//!
//! The footprint of each case is printed before the measurements. Compare one rule against the
//! other in a single run, or save a run and compare a later change against it:
//!
//! ```text
//! cargo bench -p typecheck --bench union_layout -- --save-baseline before
//! # ... change the layout rule ...
//! cargo bench -p typecheck --bench union_layout -- --baseline before
//! ```
//!
//! Filter to one case with its label, e.g. `-- u8_niche`.
#[path = "support/union_corpus.rs"]
mod union_corpus;

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use std::hint::black_box;
use std::time::Duration;

const LENGTHS: [(&str, usize); 2] = [("cached", 4 << 10), ("streamed", 16 << 20)];

fn sum_layouts(c: &mut Criterion) {
    let cases = union_corpus::load();
    eprintln!(
        "\n{:<20} {:>8} {:>8} {:>12} {:>12}  rule (before -> after)",
        "case", "before B", "after B", "before 16Mi", "after 16Mi"
    );
    for case in &cases {
        let mib = |size: u64| size as f64 * 16.0;
        eprintln!(
            "{:<20} {:>8} {:>8} {:>10.1}MB {:>10.1}MB  {} -> {}",
            case.spec.label,
            case.baseline.size,
            case.current.size,
            mib(case.baseline.size),
            mib(case.current.size),
            case.baseline.describe(),
            case.current.describe(),
        );
    }
    for case in &cases {
        let mut group = c.benchmark_group(format!("union_layout/{}", case.spec.label));
        group
            .sample_size(10)
            .warm_up_time(Duration::from_millis(500))
            .measurement_time(Duration::from_secs(2));
        for (length_name, length) in LENGTHS {
            let values = case.baseline.draw(&case.current, length, 0xbe9c);
            let indices = union_corpus::shuffled(length, 0x10c4);
            group.throughput(Throughput::Elements(length as u64));
            for (rule, encoding) in [("before", &case.baseline), ("after", &case.current)] {
                let bytes = encoding.encode(&values);
                group.bench_with_input(
                    BenchmarkId::new(format!("count/{rule}"), length_name),
                    &bytes,
                    |bencher, bytes| bencher.iter(|| encoding.count_first(black_box(bytes))),
                );
                group.bench_with_input(
                    BenchmarkId::new(format!("match/{rule}"), length_name),
                    &bytes,
                    |bencher, bytes| bencher.iter(|| encoding.scan(black_box(bytes))),
                );
                group.bench_with_input(
                    BenchmarkId::new(format!("lookup/{rule}"), length_name),
                    &bytes,
                    |bencher, bytes| {
                        bencher.iter(|| encoding.lookup(black_box(bytes), black_box(&indices)))
                    },
                );
            }
        }
        group.finish();
    }
}

criterion_group!(benches, sum_layouts);
criterion_main!(benches);
