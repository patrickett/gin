use std::hint::black_box;
use std::time::Instant;

fn source(count: usize, wrapped: bool) -> String {
    let parameters = (0..8)
        .map(|index| format!("parameter_{index}_with_a_long_name Int"))
        .collect::<Vec<_>>()
        .join(", ");
    let mut source = String::new();
    for index in 0..count {
        if wrapped {
            source.push_str(&format!(
                "function_{index}({parameters}) Int:\n  return parameter_0_with_a_long_name\n"
            ));
        } else {
            source.push_str(&format!(
                "-- function {index}: 日本語 😀\n\
                 function_{index}(value Int) Int:\n  return value + 1 -- result\n"
            ));
        }
    }
    source
}

fn measure(name: &str, source: &str, samples: usize, iterations: usize) {
    let (expected, gave_up) = ginfmt::format_detailed(source, ginfmt::Options::default()).unwrap();
    assert!(!gave_up);
    assert_eq!(ginfmt::format(&expected).unwrap(), expected);
    let mut times = Vec::new();
    for _ in 0..samples {
        let start = Instant::now();
        for _ in 0..iterations {
            black_box(ginfmt::format(black_box(source)).unwrap());
        }
        times.push(start.elapsed().as_secs_f64() * 1000.0 / iterations as f64);
    }
    assert_eq!(ginfmt::format(source).unwrap(), expected);
    println!(
        "{{\"workload\":\"{name}\",\"bytes\":{},\"milliseconds\":{times:?}}}",
        source.len()
    );
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--profile") {
        let source = source(1000, false);
        for _ in 0..600 {
            black_box(ginfmt::format(black_box(&source)).unwrap());
        }
        return;
    }
    for count in [10, 100, 1000] {
        measure(&format!("commented-{count}"), &source(count, false), 11, 4);
    }
    let canonical = ginfmt::format(&source(1000, false)).unwrap();
    measure("canonical-1000", &canonical, 11, 4);
    measure("wrapped-100", &source(100, true), 11, 4);
}
