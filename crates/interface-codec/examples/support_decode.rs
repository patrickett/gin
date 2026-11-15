use interface_codec::{Header, ModuleId, Node, decode_artifact, encode_artifact};
use std::hint::black_box;
use std::time::Instant;

fn header() -> Header {
    Header {
        module: ModuleId {
            package: "benchmark".to_owned(),
            version: "1.0.0".to_owned(),
            source: [17; 32],
            module: "library.records".to_owned(),
        },
        target: "aarch64-apple-darwin".to_owned(),
        compiler: "benchmark".to_owned(),
    }
}

fn body(count: usize) -> Node {
    Node::List(
        (0..count)
            .map(|index| {
                Node::record(
                    42,
                    vec![
                        Node::Uint(index as u64),
                        Node::Text(format!("function_{index}")),
                        Node::List(vec![
                            Node::Bool(true),
                            Node::Absent,
                            Node::Bytes(vec![17; 32]),
                        ]),
                    ],
                )
            })
            .collect(),
    )
}

fn main() {
    let arguments: Vec<_> = std::env::args().collect();
    let count: usize = arguments.get(1).expect("record count").parse().unwrap();
    let samples: usize = arguments.get(2).expect("sample count").parse().unwrap();
    let batch: usize = arguments.get(3).expect("batch size").parse().unwrap();
    assert!((1..=100_000).contains(&count));
    assert!((1..=10_000).contains(&samples));
    assert!((1..=100_000).contains(&batch));
    let body = body(count);
    let encoded = encode_artifact(&header(), &body, &body);
    let expected = decode_artifact(&encoded).expect("valid artifact");
    assert_eq!(expected.signature.body, body);
    assert_eq!(expected.instantiation.body, body);
    assert_eq!(expected.header(), &header());
    println!("bytes={}", encoded.len());
    for sample in 0..=samples {
        let start = Instant::now();
        for _ in 0..batch {
            black_box(decode_artifact(black_box(&encoded)).expect("valid artifact"));
        }
        let elapsed_ns = start.elapsed().as_nanos() as f64 / batch as f64;
        if sample > 0 {
            println!("{elapsed_ns:.3}");
        }
    }
}
