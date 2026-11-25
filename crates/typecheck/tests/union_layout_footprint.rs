//! Memory footprint of sum layouts, before (an 8-byte hash tag and one payload area) and after
//! (`typecheck::sum_layout_in_file`). Every case states whether it should shrink and by how
//! much, so a case that stops benefiting, or one that starts costing more, fails here.
//!
//! See the table with `cargo test -p typecheck --test union_layout_footprint -- --nocapture`.
//! Speed is measured by `cargo bench -p typecheck --bench union_layout`.
#[path = "../benches/support/union_corpus.rs"]
mod union_corpus;

use typecheck::{Limits, check_file};
use union_corpus::{Expect, load};

const MILLION: u64 = 1_000_000;

#[test]
fn each_case_shrinks_exactly_where_it_should() {
    let cases = load();
    println!(
        "\n{:<20} {:>9} {:>9} {:>11} {:>11} {:>7}  {:<12} why",
        "case", "before B", "after B", "before/1M", "after/1M", "ratio", "after rule"
    );
    let mut failures = Vec::new();
    for case in &cases {
        let (before, after) = (case.baseline.size, case.current.size);
        println!(
            "{:<20} {:>9} {:>9} {:>9}MB {:>9}MB {:>6.2}x  {:<12} {}",
            case.spec.label,
            before,
            after,
            before * MILLION / 1_000_000,
            after * MILLION / 1_000_000,
            before as f64 / after.max(1) as f64,
            case.current.describe(),
            case.spec.why,
        );
        // Never worse than the baseline, in size or alignment.
        if after > before || case.current.alignment > case.baseline.alignment {
            failures.push(format!(
                "{}: grew from {before} to {after}",
                case.spec.label
            ));
        }
        match case.spec.expect {
            Expect::Smaller { factor } if after * factor > before => failures.push(format!(
                "{}: expected at most 1/{factor} of {before} bytes, got {after}",
                case.spec.label
            )),
            Expect::Exactly(size) if after != size => failures.push(format!(
                "{}: expected exactly {size} bytes, got {after}",
                case.spec.label
            )),
            Expect::Unchanged if after != before => failures.push(format!(
                "{}: expected {before} bytes unchanged, got {after}",
                case.spec.label
            )),
            _ => {}
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn the_checker_reports_the_same_size_as_the_instantiated_file() {
    let cases = load();
    let mut source = union_corpus::SOURCE.to_owned();
    for (index, case) in cases.iter().enumerate() {
        let (size, alignment) = (case.current.size, case.current.alignment);
        let ty = case.spec.ty;
        source.push_str(&format!(
            "size_{index}() in {size} to {size}: return #size({ty})\n\
             alignment_{index}() in {alignment} to {alignment}: return #alignment({ty})\n"
        ));
    }
    let parsed = parser::parse_strict(&source).expect("strict source syntax");
    check_file(&parsed, Limits::default()).expect("checker agrees with sum_layout_in_file");
}

#[test]
fn both_rules_decode_the_same_values() {
    for case in load() {
        let values = case.baseline.draw(&case.current, 4096, 7);
        let (before, after) = (case.baseline.encode(&values), case.current.encode(&values));
        assert_eq!(
            case.baseline.scan(&before),
            case.current.scan(&after),
            "match: {}",
            case.spec.label
        );
        let indices = union_corpus::shuffled(values.len(), 3);
        assert_eq!(
            case.baseline.lookup(&before, &indices),
            case.current.lookup(&after, &indices),
            "lookup: {}",
            case.spec.label
        );
        let first = values.iter().filter(|(member, _)| *member == 0).count() as u64;
        assert_eq!(
            case.baseline.count_first(&before),
            first,
            "count: {}",
            case.spec.label
        );
        assert_eq!(
            case.current.count_first(&after),
            first,
            "count: {}",
            case.spec.label
        );
    }
}
