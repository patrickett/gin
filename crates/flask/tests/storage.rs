use flask::GinHome;
use semver::Version;

#[test]
fn dependency_paths_are_in_the_cache_and_reject_bad_names() {
    let cache = tempfile::tempdir().unwrap();
    let home = GinHome::new(cache.path().to_path_buf());
    assert!(
        home.dependency("../outside", &Version::new(1, 0, 0))
            .is_err()
    );
    assert_eq!(
        home.dependency("http", &Version::new(1, 0, 1)).unwrap(),
        cache.path().join("cache/deps/http@1.0.1")
    );
}
