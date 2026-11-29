//! Memory footprint of records, with fields in declared order and as the checker places them
//! (`typecheck::record_layout_in_file`). Every case states its size, so a case that stops
//! benefiting, or one that starts costing more, fails here.
//!
//! See the table with `cargo test -p typecheck --test record_layout_footprint -- --nocapture`.
//! Speed is measured by `cargo bench -p typecheck --bench record_layout`.
#[path = "../benches/support/record_corpus.rs"]
mod record_corpus;

use record_corpus::{draw, load, shuffled};

#[test]
fn each_case_takes_exactly_its_stated_size() {
    let cases = load();
    println!(
        "\n{:<20} {:>10} {:>9} {:>7}  why",
        "case", "declared B", "current B", "ratio"
    );
    let mut failures = Vec::new();
    for case in &cases {
        let (before, after) = (case.declared.size, case.current.size);
        println!(
            "{:<20} {:>10} {:>9} {:>6.2}x  {}",
            case.spec.label,
            before,
            after,
            before as f64 / after.max(1) as f64,
            case.spec.why,
        );
        if after > before || case.current.alignment != case.declared.alignment {
            failures.push(format!(
                "{}: grew from {before} to {after}",
                case.spec.label
            ));
        }
        if after != case.spec.size {
            failures.push(format!(
                "{}: expected {} bytes, got {after}",
                case.spec.label, case.spec.size
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn fields_never_overlap_and_stay_on_their_alignment() {
    for case in load() {
        let mut spans: Vec<(u64, u64)> = case
            .current
            .fields
            .iter()
            .map(|place| {
                assert_eq!(place.offset % place.alignment, 0, "{}", case.spec.label);
                (place.offset, place.offset + place.size)
            })
            .collect();
        spans.sort();
        for pair in spans.windows(2) {
            assert!(pair[0].1 <= pair[1].0, "{}: {spans:?}", case.spec.label);
        }
        assert!(
            spans.last().unwrap().1 <= case.current.size,
            "{}",
            case.spec.label
        );
    }
}

#[test]
fn both_rules_read_the_same_values() {
    for case in load() {
        let values = draw(&case.current, 4096, 7);
        let (before, after) = (case.declared.encode(&values), case.current.encode(&values));
        let label = case.spec.label;
        assert_eq!(
            case.declared.sum_last(&before),
            case.current.sum_last(&after),
            "{label}"
        );
        assert_eq!(
            case.declared.sum_all(&before),
            case.current.sum_all(&after),
            "{label}"
        );
        let indices = shuffled(values.len(), 3);
        assert_eq!(
            case.declared.lookup(&before, &indices),
            case.current.lookup(&after, &indices),
            "{label}"
        );
    }
}
