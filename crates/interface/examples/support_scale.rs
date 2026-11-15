use interface::{
    DeclarationRef, Fingerprint, InterfaceDeclaration, PackageInstanceId, PublicInterface,
};
use std::hint::black_box;
use std::time::Instant;

fn subject() -> PackageInstanceId {
    PackageInstanceId {
        package: "benchmark".to_owned(),
        version: "1.0.0".to_owned(),
        source: "workspace".to_owned(),
        instance: "root".to_owned(),
    }
}

fn declarations(count: usize, external: bool) -> Vec<InterfaceDeclaration> {
    (0..count)
        .rev()
        .map(|index| {
            let module_path = format!("module.{}", index / 64);
            let declaration_path = format!("Declaration{index}");
            let reference = if external && index % 2 == 0 {
                DeclarationRef::External {
                    package: subject(),
                    module_path,
                    declaration_path,
                }
            } else {
                DeclarationRef::Subject {
                    module_path,
                    declaration_path,
                }
            };
            InterfaceDeclaration {
                reference,
                fingerprint: Fingerprint::from_bytes(&index.to_le_bytes()),
            }
        })
        .collect()
}

fn encode(declarations: &[InterfaceDeclaration]) -> Vec<u8> {
    PublicInterface::from_subject_and_declarations(subject(), declarations.to_owned())
        .canonical_bytes()
}

fn main() {
    let arguments: Vec<_> = std::env::args().collect();
    let count: usize = arguments
        .get(1)
        .expect("declaration count")
        .parse()
        .unwrap();
    let samples: usize = arguments.get(2).expect("sample count").parse().unwrap();
    let batch: usize = arguments.get(3).expect("batch size").parse().unwrap();
    assert!((1..=100_000).contains(&count));
    assert!((1..=10_000).contains(&samples));
    assert!((1..=100_000).contains(&batch));
    let external = arguments.get(4).is_some_and(|mode| mode == "mixed");
    let declarations = declarations(count, external);
    let expected = encode(&declarations);
    let decoded = PublicInterface::decode(&expected).expect("valid interface");
    assert_eq!(decoded.declarations.len(), count);
    assert_eq!(decoded.canonical_bytes(), expected);
    println!("checksum={:?}", Fingerprint::from_bytes(&expected).0);
    for sample in 0..=samples {
        let start = Instant::now();
        for _ in 0..batch {
            black_box(encode(black_box(&declarations)));
        }
        let elapsed_ns = start.elapsed().as_nanos() as f64 / batch as f64;
        if sample > 0 {
            println!("{elapsed_ns:.3}");
        }
    }
}
