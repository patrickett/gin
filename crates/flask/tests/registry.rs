use flask::{MinimumRequirement, Registry, RegistryError, Release, ReleaseStatus, SecurityPolicy};
use semver::Version;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

fn release(name: &str, version: &str) -> Release {
    Release {
        name: name.into(),
        version: Version::parse(version).unwrap(),
        archive_sha256: format!("{:x}", Sha256::digest(b"source")),
        published_at: 0,
        dependencies: BTreeMap::new(),
        minimum_dependencies: None,
    }
}

fn policy() -> SecurityPolicy {
    SecurityPolicy {
        now: 300_000,
        metadata_expires_at: 400_000,
        cooldown_seconds: 259_200,
    }
}

fn eligible(registry: &mut Registry, release: Release) {
    let name = release.name.clone();
    let version = release.version.clone();
    registry.insert(release).unwrap();
    registry
        .set_status(&name, &version, ReleaseStatus::Eligible)
        .unwrap();
}

#[test]
fn immutable_releases_have_independent_revocable_status() {
    let mut registry = Registry::default();
    let pkg = release("http", "1.0.0");
    eligible(&mut registry, pkg.clone());
    assert!(matches!(
        registry.insert(pkg.clone()),
        Err(RegistryError::Immutable(_))
    ));
    registry
        .set_status(
            &pkg.name,
            &pkg.version,
            ReleaseStatus::Blocked {
                reason: "malware".into(),
            },
        )
        .unwrap();
    assert_eq!(registry.release("http", &pkg.version).unwrap(), &pkg);
    assert!(matches!(
        registry.check(&pkg, policy()),
        Err(RegistryError::Blocked { .. })
    ));
    pkg.verify_archive(b"source").unwrap();
    assert!(pkg.verify_archive(b"tampered").is_err());
}

#[test]
fn cooldown_quarantine_and_expiration_apply_transitively() {
    let minimum = |name| MinimumRequirement::parse(name, "1.0.0").unwrap();
    let mut registry = Registry::default();
    let mut http = release("http", "1.0.0");
    http.minimum_dependencies = Some(BTreeMap::from([("socket".into(), minimum("socket"))]));
    eligible(&mut registry, http);
    let mut socket = release("socket", "1.0.0");
    socket.published_at = policy().now - 10;
    registry.insert(socket.clone()).unwrap();
    let roots = BTreeMap::from([("http".into(), minimum("http"))]);
    let no_cooldown = SecurityPolicy {
        cooldown_seconds: 0,
        ..policy()
    };
    assert!(registry.resolve_minimum(&roots, no_cooldown).is_err());
    registry
        .set_status("socket", &socket.version, ReleaseStatus::Eligible)
        .unwrap();
    assert!(registry.resolve_minimum(&roots, policy()).is_err());
    registry.resolve_minimum(&roots, no_cooldown).unwrap();
    assert!(matches!(
        registry.resolve_minimum(
            &roots,
            SecurityPolicy {
                metadata_expires_at: policy().now,
                ..no_cooldown
            }
        ),
        Err(RegistryError::Expired)
    ));
}

#[test]
fn release_records_round_trip_and_reject_unknown_fields() {
    let pkg = release("http", "1.0.0");
    let mut value = serde_json::to_value(&pkg).unwrap();
    assert_eq!(
        serde_json::from_value::<Release>(value.clone()).unwrap(),
        pkg
    );
    value["install-script"] = "malware".into();
    assert!(serde_json::from_value::<Release>(value).is_err());
}

#[test]
fn security_events_retain_history() {
    let mut registry = Registry::default();
    eligible(&mut registry, release("http", "1.0.0"));
    eligible(&mut registry, release("http", "1.1.0"));
    let events = registry.security_events();
    assert_eq!(events.len(), 4);
    assert_eq!(events[0].revision, 1);
    assert_eq!(events[0].status, ReleaseStatus::Quarantined);
    assert_eq!(events[1].status, ReleaseStatus::Eligible);
}

#[test]
fn registry_names_and_versions_cannot_alias_case_insensitive_cache_paths() {
    for name in ["HTTP", "Http", "_http", "../http"] {
        assert!(Registry::default().insert(release(name, "1.0.0")).is_err());
    }
    for version in ["1.0.0-Alpha", "1.0.0+build"] {
        assert!(
            Registry::default()
                .insert(release("http", version))
                .is_err()
        );
    }
}
