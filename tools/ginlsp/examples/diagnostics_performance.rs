use ginlsp::analysis::{Analysis, Unit};
use ginlsp::diagnostics::convert;
use ginterpreter::check::check_text;
use std::fmt::Write;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::hint::black_box;
use std::path::Path;
use std::time::Instant;

fn source(lines: usize, errors: usize) -> String {
    let mut text = String::new();
    let mut errors_written = 0;
    for line in 0..lines {
        if line == errors_written * lines / errors {
            writeln!(text, "bad{line} := 'unclosed").unwrap();
            errors_written += 1;
        } else {
            writeln!(text, "-- line {line}: Unicode 😀 and ordinary source text").unwrap();
        }
    }
    text
}

fn analysis(text: &str) -> Analysis {
    Analysis {
        unit: Unit::File("benchmark.gin".into()),
        checked: check_text("benchmark.gin", text),
        loaded: Vec::new(),
    }
}

fn main() {
    let arguments: Vec<_> = std::env::args().collect();
    assert_eq!(
        arguments.len(),
        6,
        "operation lines errors samples iterations"
    );
    let operation = arguments[1].as_str();
    assert!(matches!(operation, "convert" | "analyze"));
    let lines: usize = arguments[2].parse().unwrap();
    let errors: usize = arguments[3].parse().unwrap();
    let samples: usize = arguments[4].parse().unwrap();
    let iterations: usize = arguments[5].parse().unwrap();
    assert!((1..=10_000).contains(&lines));
    assert!((1..=lines.min(100)).contains(&errors));
    assert!((1..=1_000).contains(&samples));
    assert!((1..=100_000).contains(&iterations));
    let text = source(lines, errors);
    let prepared = analysis(&text);
    assert_eq!(prepared.checked.flaws.len(), errors);
    assert!(prepared.checked.warnings.is_empty());
    let path = Path::new("benchmark.gin");
    let uri_of = |_: &Path| None;
    let expected = convert(&prepared, path, &uri_of);
    assert_eq!(expected[path].len(), errors);
    for (error, diagnostic) in expected[path].iter().enumerate() {
        let line = error * lines / errors;
        assert_eq!(diagnostic.range.start.line as usize, line);
        assert_eq!(
            diagnostic.range.start.character,
            format!("bad{line} := ").len() as u32
        );
    }
    let mut checksum = DefaultHasher::new();
    serde_json::to_vec(&expected).unwrap().hash(&mut checksum);
    println!(
        "lines={lines},errors={errors},checksum={:x}",
        checksum.finish()
    );
    for sample in 0..=samples {
        let start = Instant::now();
        for _ in 0..iterations {
            match operation {
                "convert" => black_box(convert(black_box(&prepared), path, &uri_of)),
                "analyze" => black_box(convert(&analysis(black_box(&text)), path, &uri_of)),
                _ => unreachable!(),
            };
        }
        let elapsed_ns = start.elapsed().as_nanos() as f64 / iterations as f64;
        if sample > 0 {
            println!("{elapsed_ns:.3}");
        }
    }
}
