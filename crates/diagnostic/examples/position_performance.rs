use diagnostic::source_position;
use std::hint::black_box;
use std::time::Instant;

fn main() {
    let arguments: Vec<_> = std::env::args().collect();
    assert_eq!(arguments.len(), 5, "mode lines samples iterations");
    let mode = arguments[1].as_str();
    let line = match mode {
        "ascii" => "name in 0 to 999: return value -- a source line\n",
        "unicode" => "name := 'αβγ 😀 café' -- a source line\r\n",
        _ => panic!("expected ascii or unicode"),
    };
    let lines: usize = arguments[2].parse().unwrap();
    let samples: usize = arguments[3].parse().unwrap();
    let iterations: usize = arguments[4].parse().unwrap();
    assert!((1..=100_000).contains(&lines));
    assert!((1..=1_000).contains(&samples));
    assert!((1..=100_000).contains(&iterations));
    let text = line.repeat(lines);
    let offsets = [
        0,
        line.len() / 2,
        text.len() / 2,
        text.len() - 1,
        text.len(),
    ];
    assert_eq!(source_position(&text, text.len()), (lines + 1, 1));
    println!("mode={mode},lines={lines},bytes={}", text.len());
    for sample in 0..=samples {
        let start = Instant::now();
        for _ in 0..iterations {
            for offset in offsets {
                black_box(source_position(black_box(&text), black_box(offset)));
            }
        }
        let elapsed_ns = start.elapsed().as_nanos() as f64 / (iterations * offsets.len()) as f64;
        if sample > 0 {
            println!("{elapsed_ns:.3}");
        }
    }
}
