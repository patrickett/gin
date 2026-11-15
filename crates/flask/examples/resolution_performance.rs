use flask::{MinimumRequirement, Registry, Release, ReleaseStatus, SecurityPolicy};
use semver::{Version, VersionReq};
use std::collections::BTreeMap;
use std::hint::black_box;
use std::time::Instant;

fn registry(count: usize, width: usize, legacy: bool) -> Registry {
    let mut registry = Registry::default();
    for index in 0..count {
        let name = format!("package_{index}");
        let requirements: BTreeMap<_, _> = (index + 1..count.min(index + 1 + width))
            .map(|dependency| {
                let name = format!("package_{dependency}");
                let requirement = MinimumRequirement::parse(&name, "1.0.0").unwrap();
                (name, requirement)
            })
            .collect();
        let dependencies = if legacy {
            requirements
                .keys()
                .map(|name| (name.clone(), VersionReq::parse("^1.0.0").unwrap()))
                .collect()
        } else {
            BTreeMap::new()
        };
        registry
            .insert(Release {
                name: name.clone(),
                version: Version::new(1, 0, 0),
                archive_sha256: "a".repeat(64),
                interface_sha256: "b".repeat(64),
                published_at: 0,
                dependencies,
                minimum_dependencies: (!legacy).then_some(requirements),
            })
            .unwrap();
        registry
            .set_status(&name, &Version::new(1, 0, 0), ReleaseStatus::Eligible)
            .unwrap();
    }
    registry
}

fn main() {
    let arguments: Vec<_> = std::env::args().collect();
    assert_eq!(arguments.len(), 6, "mode packages width samples iterations");
    let mode = arguments[1].as_str();
    assert!(matches!(mode, "minimum" | "legacy"));
    let count: usize = arguments[2].parse().unwrap();
    let width: usize = arguments[3].parse().unwrap();
    let samples: usize = arguments[4].parse().unwrap();
    let iterations: usize = arguments[5].parse().unwrap();
    assert!((1..=4_000).contains(&count));
    assert!((1..=16).contains(&width));
    assert!((1..=1_000).contains(&samples));
    assert!((1..=100_000).contains(&iterations));
    let registry = registry(count, width, mode == "legacy");
    let requirements = BTreeMap::from([(
        "root".to_owned(),
        MinimumRequirement::parse("root", "package_0@1.0.0").unwrap(),
    )]);
    let policy = SecurityPolicy {
        now: 300_000,
        metadata_expires_at: 400_000,
        cooldown_seconds: 259_200,
    };
    let expected = registry.resolve_minimum(&requirements, policy).unwrap();
    assert_eq!(expected.packages.len(), count);
    assert_eq!(expected.direct["root"], "package_0@1.0.0");
    let encoded = serde_json::to_vec(&expected).unwrap();
    use sha2::{Digest, Sha256};
    println!("checksum={:x}", Sha256::digest(&encoded));
    for sample in 0..=samples {
        let start = Instant::now();
        for _ in 0..iterations {
            black_box(
                registry
                    .resolve_minimum(black_box(&requirements), policy)
                    .unwrap(),
            );
        }
        let elapsed_ns = start.elapsed().as_nanos() as f64 / iterations as f64;
        if sample > 0 {
            println!("{elapsed_ns:.3}");
        }
    }
}
