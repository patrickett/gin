use std::hint::black_box;
use std::time::Instant;

use ginterpreter::check::check_text;
use ginterpreter::image::Image;
use ginterpreter::session::Session;

fn source(count: usize, shared: bool) -> String {
    let mut source = String::from("function_0(value in 0 to 9) in 0 to 9 := value\n");
    for index in 1..count {
        let expression = if shared && index > 1 {
            format!("function_{}(function_{}(value))", index - 1, index - 2)
        } else {
            format!("function_{}(value)", index - 1)
        };
        source.push_str(&format!(
            "function_{index}(value in 0 to 9) in 0 to 9 := {expression}\n"
        ));
    }
    source
}

fn measure(name: &str, source: &str, samples: usize, iterations: usize) {
    let checked = check_text("<image-performance>", source);
    assert!(checked.complete(), "{:?}", checked.flaws);
    let expected = Image::build(&checked).closure;
    let mut times = Vec::new();
    let mut sessions = Vec::new();
    for _ in 0..samples {
        let start = Instant::now();
        for _ in 0..iterations {
            black_box(Image::build(black_box(&checked)));
        }
        times.push(start.elapsed().as_secs_f64() * 1000.0 / iterations as f64);
        let start = Instant::now();
        let mut session = Session::default();
        let result = session.declare(black_box(source)).unwrap();
        sessions.push(start.elapsed().as_secs_f64() * 1000.0);
        assert!(result.accepted);
    }
    assert_eq!(Image::build(&checked).closure, expected);
    println!(
        "{{\"workload\":\"{name}\",\"bytes\":{},\"milliseconds\":{times:?},\
         \"session_milliseconds\":{sessions:?},\"hashes\":{expected:?}}}",
        source.len()
    );
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--profile") {
        let checked = check_text("<image-performance>", &source(26, true));
        assert!(checked.complete());
        let repetitions = std::env::args()
            .nth(2)
            .map(|value| value.parse::<usize>().unwrap())
            .unwrap_or(200);
        assert!((1..=1_000_000).contains(&repetitions));
        for _ in 0..repetitions {
            black_box(Image::build(black_box(&checked)));
        }
        return;
    }
    for count in [10, 18, 26] {
        measure(&format!("shared-{count}"), &source(count, true), 11, 4);
    }
    measure("chain-100", &source(100, false), 11, 4);
    for count in [1, 10, 100] {
        let independent: String = (0..count)
            .map(|index| format!("function_{index}(value in 0 to 9) in 0 to 9 := value\n"))
            .collect();
        measure(&format!("independent-{count}"), &independent, 11, 100);
    }
}
