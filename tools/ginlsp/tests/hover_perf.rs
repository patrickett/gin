//! Hover latency through the real binary, and hover scaling in-process. Timing tests are ignored:
//! run with `cargo test -p ginlsp --release --test hover_perf -- --ignored --nocapture --test-threads=1`.
//! Budgets are generous on purpose; the printed numbers are the point.
mod common;

use common::{Client, uri};
use ginlsp::hover::{HoverState, hover};
use ginlsp::position::LineIndex;
use lsp_types::Position;
use std::time::{Duration, Instant};

struct Stats {
    n: usize,
    p50: Duration,
    p95: Duration,
    p99: Duration,
    max: Duration,
}

fn stats(mut samples: Vec<Duration>) -> Stats {
    assert!(!samples.is_empty());
    samples.sort();
    let at = |p: f64| samples[((samples.len() - 1) as f64 * p).round() as usize];
    Stats {
        n: samples.len(),
        p50: at(0.50),
        p95: at(0.95),
        p99: at(0.99),
        max: *samples.last().unwrap(),
    }
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

fn report(label: &str, s: &Stats) {
    println!(
        "{label}: n={} p50={:.2} ms p95={:.2} ms p99={:.2} ms max={:.2} ms",
        s.n,
        ms(s.p50),
        ms(s.p95),
        ms(s.p99),
        ms(s.max)
    );
}

#[test]
#[ignore = "perf; run with --ignored --release"]
fn typing_replay_hovers_after_every_keystroke() {
    let mut snippet = String::from("limit := 4\n");
    for i in 0..60 {
        snippet.push_str(&format!("f{i}() in 0 to 9: return {}\n", i % 10));
    }
    assert!(snippet.lines().count() >= 60);
    let dir = tempfile::tempdir().unwrap();
    let uri = uri(&dir.path().canonicalize().unwrap().join("typed.gin"));
    let mut client = Client::initialized(&[]);
    client.open(&uri, "");
    let mut samples = Vec::new();
    let total_start = Instant::now();
    for (version, (start_byte, ch)) in (2..).zip(snippet.char_indices()) {
        let prefix = &snippet[..start_byte + ch.len_utf8()];
        // The last identifier character typed so far.
        let i = prefix
            .char_indices()
            .rev()
            .find(|(_, c)| c.is_alphanumeric() || *c == '_')
            .map(|(i, _)| i)
            .unwrap();
        let line = prefix[..i].matches('\n').count() as u32;
        let line_start = prefix[..i].rfind('\n').map_or(0, |p| p + 1);
        let col = prefix[line_start..i].encode_utf16().count() as u32;
        let start = Instant::now();
        client.change(&uri, version, prefix);
        let reply = client.hover(&uri, line, col);
        samples.push(start.elapsed());
        assert!(reply.get("error").is_none(), "keystroke {version}: {reply}");
        if let Some(range) = reply["result"].get("range").filter(|r| !r.is_null()) {
            let lines: Vec<&str> = prefix.split('\n').collect();
            let (sl, sc) = (
                range["start"]["line"].as_u64().unwrap() as usize,
                range["start"]["character"].as_u64().unwrap(),
            );
            let (el, ec) = (
                range["end"]["line"].as_u64().unwrap() as usize,
                range["end"]["character"].as_u64().unwrap(),
            );
            assert!(
                el < lines.len(),
                "range line {el} outside {} lines",
                lines.len()
            );
            assert!(
                ec <= lines[el].encode_utf16().count() as u64,
                "range end past its line"
            );
            assert!((sl, sc) <= (el, ec), "range start after its end");
        }
    }
    let total = total_start.elapsed();
    let keystrokes = snippet.chars().count();
    assert_eq!(samples.len(), keystrokes);
    report(
        "typing replay (change + hover per keystroke)",
        &stats(samples),
    );
    println!(
        "typing replay: {keystrokes} keystrokes, total {:.1} ms",
        ms(total)
    );
    client.shutdown();
}

#[test]
#[ignore = "perf; run with --ignored --release"]
fn scaling_of_state_build_and_query_with_function_count() {
    let mut rows = Vec::new();
    for n in SCALING_FUNCTION_COUNTS {
        let text = scaling_source(n);
        let index = LineIndex::new(&text);
        // Best of three builds, to keep one slow run from deciding the ratio.
        let build = (0..3)
            .map(|_| {
                let start = Instant::now();
                let state = checked_scaling_state(&text);
                let elapsed = start.elapsed();
                drop(state);
                elapsed
            })
            .min()
            .unwrap();
        let state = checked_scaling_state(&text);
        let lines: Vec<usize> = (0..50).map(|k| k * n / 50).collect();
        // One untimed pass first, so allocation and cache warm-up are not charged to the queries.
        for &line in &lines {
            let found = hover(
                &state,
                &text,
                &index,
                index.offset(&text, Position::new(line as u32, 1)),
            );
            assert_scaling_value(found, line % 10);
        }
        let mut total = Duration::ZERO;
        let mut queries = 0u32;
        for _ in 0..5 {
            for &line in &lines {
                let offset = index.offset(&text, Position::new(line as u32, 1));
                let start = Instant::now();
                let found = hover(&state, &text, &index, offset);
                total += start.elapsed();
                queries += 1;
                assert_scaling_value(found, line % 10);
            }
        }
        let per_query = total / queries;
        println!(
            "functions={n:5}  build={:9.3} ms  per-query={:9.4} ms  (build/n={:.4} ms)",
            ms(build),
            ms(per_query),
            ms(build) / n as f64
        );
        rows.push((build, per_query));
    }
    let (build_small, query_small) = rows[0];
    let (build_large, query_large) = rows[2];
    let query_ratio = query_large.as_secs_f64() / query_small.as_secs_f64();
    let build_ratio = build_large.as_secs_f64() / build_small.as_secs_f64();
    println!("query ratio 100/10 = {query_ratio:.2}x (budget < 20x)");
    println!("build ratio 100/10 = {build_ratio:.2}x (linear is 10x; budget <= 20x)");
    assert!(
        query_ratio < 20.0,
        "per-query time grows {query_ratio:.2}x from 10 to 100 functions"
    );
    assert!(
        build_ratio <= 20.0,
        "build time grows {build_ratio:.2}x from 10 to 100 functions"
    );
}

const SCALING_FUNCTION_COUNTS: [usize; 3] = [10, 50, 100];

#[test]
#[ignore = "performance; run in release mode with --ignored --nocapture"]
fn first_hover_of_each_function_reuses_the_checked_document() {
    for count in [10, 100, 250] {
        let text = scaling_source(count);
        let index = LineIndex::new(&text);
        let offsets: Vec<_> = (0..count)
            .map(|line| index.offset(&text, Position::new(line as u32, 1)))
            .collect();
        let mut first = Vec::new();
        let mut cached = Vec::new();
        for sample in 0..16 {
            let state = checked_scaling_state(&text);
            for samples in [&mut first, &mut cached] {
                let start = Instant::now();
                let results: Vec<_> = offsets
                    .iter()
                    .map(|&offset| hover(&state, &text, &index, offset))
                    .collect();
                let elapsed = start.elapsed();
                if sample != 0 {
                    samples.push(elapsed);
                }
                for (line, result) in results.into_iter().enumerate() {
                    assert_scaling_value(result, line % 10);
                }
            }
        }
        report(&format!("functions={count} first pass"), &stats(first));
        report(&format!("functions={count} cached pass"), &stats(cached));
    }
}

fn scaling_source(functions: usize) -> String {
    (0..functions)
        .map(|index| format!("f{index}() in 0 to 9: return {}\n", index % 10))
        .collect()
}

fn checked_scaling_state(text: &str) -> HoverState {
    let state = HoverState::new("scale.gin", text);
    assert!(
        state.original.complete(),
        "scaling fixture must check before timing hover"
    );
    assert!(state.original.flaws.is_empty());
    state
}

fn assert_scaling_value(found: Option<lsp_types::Hover>, expected: usize) {
    let lsp_types::HoverContents::Markup(contents) = found.expect("a semantic hover").contents
    else {
        panic!("expected markup");
    };
    assert!(
        contents.value.contains(&format!("value = {expected}")),
        "{}",
        contents.value
    );
}

#[test]
fn scaling_fixtures_produce_checked_values() {
    for count in SCALING_FUNCTION_COUNTS {
        let text = scaling_source(count);
        let state = checked_scaling_state(&text);
        let index = LineIndex::new(&text);
        for line in [0, count / 2, count - 1] {
            let offset = index.offset(&text, Position::new(line as u32, 1));
            assert_scaling_value(hover(&state, &text, &index, offset), line % 10);
        }
    }
}

#[test]
#[should_panic(expected = "scaling fixture must check")]
fn a_fallback_hover_cannot_satisfy_the_scaling_benchmark() {
    checked_scaling_state("broken() in 0 to 9: missing\n");
}
