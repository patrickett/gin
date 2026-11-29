use flask::{FlaskConfig, parse_target};
use target_lexicon::{Architecture, OperatingSystem};

#[test]
fn parse_linux_triple() {
    let t = parse_target("x86_64-unknown-linux-gnu").unwrap();
    assert_eq!(t.architecture, Architecture::X86_64);
    assert_eq!(t.operating_system, OperatingSystem::Linux);
}

#[test]
fn parse_wasm_triple() {
    let t = parse_target("wasm32-unknown-unknown").unwrap();
    assert_eq!(t.architecture, Architecture::Wasm32);
    assert_eq!(t.operating_system, OperatingSystem::Unknown);
}

#[test]
fn reject_bare_arch() {
    assert!(parse_target("x86_64").is_err());
}

#[test]
fn deny_unknown_targets_field() {
    let raw = "#settings\nmodule: 'x'\nversion: 0.0.0\ntargets: []\n";
    let err = FlaskConfig::parse_manifest(raw).unwrap_err();
    assert!(err.to_string().contains("targets"));
}

#[test]
fn a_manifest_target_is_a_triple_or_library() {
    let manifest =
        |target: &str| format!("#settings\nmodule: 'x'\nversion: 0.0.0\ntarget: '{target}'\n");
    assert!(FlaskConfig::parse_manifest(&manifest("aarch64-apple-darwin")).is_ok());
    assert!(FlaskConfig::parse_manifest(&manifest("library")).is_ok());
    assert!(FlaskConfig::parse_manifest(&manifest("x86_64")).is_err());
}
