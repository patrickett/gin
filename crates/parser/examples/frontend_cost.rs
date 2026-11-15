use std::fmt::Write;
use std::hint::black_box;
use std::time::Instant;

fn main() {
    let arguments: Vec<_> = std::env::args().collect();
    assert_eq!(arguments.len(), 5, "operation count samples iterations");
    let operation = arguments[1].as_str();
    let count: usize = arguments[2].parse().unwrap();
    let samples: usize = arguments[3].parse().unwrap();
    let iterations: usize = arguments[4].parse().unwrap();
    assert!((1..=10_000).contains(&count));
    assert!((1..=10_000).contains(&samples));
    assert!((1..=100_000).contains(&iterations));
    let mut source = String::new();
    let mut offsets = Vec::new();
    for index in 0..count {
        offsets.push(source.len());
        writeln!(
            source,
            "function{index}(value in 0 to 255) in 0 to 255: return value"
        )
        .unwrap();
    }
    let file = parser::parse_strict(&source).unwrap();
    assert_eq!(file.items.len(), count);
    let token_count = lexer::Lexer::new(&source).count();
    for sample in 0..=samples {
        let start = Instant::now();
        for iteration in 0..iterations {
            match operation {
                "lookup" => {
                    let index = (iteration * 97) % count;
                    let hit = file.node_at_offset(black_box(offsets[index])).unwrap();
                    assert_eq!(hit.node.span.start(), offsets[index]);
                    black_box(hit);
                }
                "parse" => {
                    let parsed = parser::parse_strict(black_box(&source)).unwrap();
                    assert_eq!(parsed.items.len(), count);
                    black_box(parsed);
                }
                "lex" => {
                    let tokens = lexer::Lexer::new(black_box(&source)).count();
                    assert_eq!(tokens, token_count);
                    black_box(tokens);
                }
                "syntax" => {
                    black_box(file.syntax_nodes());
                }
                _ => panic!("unknown operation"),
            }
        }
        let elapsed_ns = start.elapsed().as_nanos();
        if sample > 0 {
            println!("{operation},{count},{sample},{iterations},{elapsed_ns}");
        }
    }
}
