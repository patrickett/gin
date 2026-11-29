//! Speed of reading records with fields in declared order (`before`) and as the checker places
//! them (`after`), for each case of `support/record_corpus.rs`.
//!
//! Three operations over an array of records:
//!
//! - `one_field`: sum one field of every record, in order.
//! - `all_fields`: sum every field of every record, in order.
//! - `lookup`: `all_fields`, visiting records in random order.
//!
//! Each at two array lengths: `cached` (4 Ki records, in cache under either rule) and `streamed`
//! (16 Mi records, which are not). A field is read at a constant offset under either rule, so
//! only the bytes saved can make a difference; `sorted` and `same_width` are the controls.
//!
//! ```text
//! cargo bench -p typecheck --bench record_layout -- --save-baseline pre-reorder
//! # ... change the placement rule ...
//! cargo bench -p typecheck --bench record_layout -- --baseline pre-reorder
//! ```
#[path = "support/record_corpus.rs"]
mod record_corpus;

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use std::hint::black_box;
use std::time::Duration;

const LENGTHS: [(&str, usize); 2] = [("cached", 4 << 10), ("streamed", 16 << 20)];

fn record_layouts(c: &mut Criterion) {
    let cases = record_corpus::load();
    eprintln!("\n{:<20} {:>10} {:>9}", "case", "declared B", "current B");
    for case in &cases {
        eprintln!(
            "{:<20} {:>10} {:>9}",
            case.spec.label, case.declared.size, case.current.size
        );
    }
    for case in &cases {
        let mut group = c.benchmark_group(format!("record_layout/{}", case.spec.label));
        group
            .sample_size(10)
            .warm_up_time(Duration::from_millis(500))
            .measurement_time(Duration::from_secs(2));
        for (length_name, length) in LENGTHS {
            let values = record_corpus::draw(&case.current, length, 0xbe9c);
            let indices = record_corpus::shuffled(length, 0x10c4);
            group.throughput(Throughput::Elements(length as u64));
            for (rule, placement) in [("before", &case.declared), ("after", &case.current)] {
                let bytes = placement.encode(&values);
                group.bench_with_input(
                    BenchmarkId::new(format!("one_field/{rule}"), length_name),
                    &bytes,
                    |bencher, bytes| bencher.iter(|| placement.sum_last(black_box(bytes))),
                );
                group.bench_with_input(
                    BenchmarkId::new(format!("all_fields/{rule}"), length_name),
                    &bytes,
                    |bencher, bytes| bencher.iter(|| placement.sum_all(black_box(bytes))),
                );
                group.bench_with_input(
                    BenchmarkId::new(format!("lookup/{rule}"), length_name),
                    &bytes,
                    |bencher, bytes| {
                        bencher.iter(|| placement.lookup(black_box(bytes), black_box(&indices)))
                    },
                );
            }
        }
        group.finish();
    }
}

criterion_group!(benches, record_layouts);
criterion_main!(benches);
