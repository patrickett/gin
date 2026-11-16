//! Collecting checks: a failing declaration is set aside and its module checked again, every
//! module that can be checked is, and every flaw is reported with its file.
use std::fs;
use std::path::Path;

use package::{FlawKind, GraphLimits, ModuleFlaw, Package, PackageReport, REMOVALS_MODULE_MAX};
use typecheck::Limits;

const MANIFEST: &str = "#settings\nmodule: \"app\"\nversion: 0.1.0\ntarget: \"library\"\n";
const BAD: &str = "bad(n in 0 to 9) in 0 to 9: n - 3\n";
const GOOD: &str = "good() in 0 to 9: 1\n";

fn package(files: &[(&str, &str)]) -> (tempfile::TempDir, Package) {
    let root = tempfile::tempdir().unwrap();
    write(root.path(), "mod.flask", MANIFEST);
    for (path, text) in files {
        write(root.path(), path, text);
    }
    let package = Package::open(root.path()).expect("manifest opens");
    (root, package)
}

fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn collect_root(package: &Package) -> PackageReport {
    package
        .check_collecting(GraphLimits::default(), Limits::default())
        .expect("the graph walks")
}

fn collect_all(package: &Package) -> PackageReport {
    package
        .check_all_collecting(GraphLimits::default(), Limits::default())
        .expect("the graph walks")
}

fn flaws_in<'a>(report: &'a PackageReport, module: &str) -> Vec<&'a ModuleFlaw> {
    report
        .flaws
        .iter()
        .filter(|flaw| report.graph.modules[flaw.module].name == module)
        .collect()
}

fn capsule_of<'a>(
    report: &'a PackageReport,
    module: &str,
) -> Option<&'a typecheck::CheckedSourceModule> {
    let index = report.graph.modules.iter().position(|m| m.name == module)?;
    report.capsules[index].as_ref()
}

#[test]
fn an_independent_module_checks_while_a_flawed_one_is_reported() {
    let (_root, package) = package(&[("a/a.gin", BAD), ("b/b.gin", GOOD)]);
    let report = collect_all(&package);
    assert!(
        capsule_of(&report, "app.b").is_some(),
        "b checks on its own"
    );
    assert!(
        capsule_of(&report, "app.a").is_some(),
        "a recovers without its flawed declaration"
    );
    let a = flaws_in(&report, "app.a");
    assert_eq!(a.len(), 1, "{a:?}");
    assert!(matches!(a[0].kind, FlawKind::Check(_)));
    assert!(a[0].path.as_ref().unwrap().ends_with("a/a.gin"));
    assert!(flaws_in(&report, "app.b").is_empty());
}

#[test]
fn flawed_declarations_in_two_files_of_one_module_are_both_reported() {
    let (_root, package) = package(&[
        ("main.gin", "one(n in 0 to 9) in 0 to 9: n - 3\n"),
        ("other.gin", "two(n in 0 to 9) in 0 to 9: n - 4\n"),
    ]);
    let report = collect_root(&package);
    let flaws = flaws_in(&report, "app");
    assert_eq!(flaws.len(), 2, "{flaws:?}");
    let mut files: Vec<_> = flaws.iter().map(|f| f.path.clone().unwrap()).collect();
    files.sort();
    assert!(
        files[0].ends_with("main.gin") && files[1].ends_with("other.gin"),
        "{files:?}"
    );
    let later = flaws
        .iter()
        .find(|f| !f.knock_on_of.is_empty())
        .expect("the second flaw follows a removal");
    assert_eq!(later.knock_on_of.len(), 1);
    assert!(later.knock_on_of[0].qualified().starts_with("app."));
    assert!(capsule_of(&report, "app").is_some());
}

#[test]
fn a_dependent_of_a_set_aside_declaration_gets_a_knock_on_flaw() {
    let (_root, package) = package(&[
        ("main.gin", "use app.util six\nagain() in 0 to 9: 1\n"),
        (
            "util/util.gin",
            "six(n in 0 to 9) in 0 to 9: n - 3\nfive() in 0 to 16: 5\n",
        ),
    ]);
    let report = collect_root(&package);
    assert!(
        report.capsules.iter().all(Option::is_some),
        "both modules recover"
    );
    let util = flaws_in(&report, "app.util");
    assert_eq!(util.len(), 1, "{util:?}");
    assert!(util[0].knock_on_of.is_empty());
    let main = flaws_in(&report, "app");
    assert_eq!(main.len(), 1, "{main:?}");
    assert!(
        main[0]
            .knock_on_of
            .iter()
            .any(|removal| removal.qualified() == "app.util.six"),
        "{:?}",
        main[0].knock_on_of
    );
}

#[test]
fn a_syntax_error_in_one_module_does_not_stop_another() {
    let (_root, package) = package(&[("bad/bad.gin", "f(: return\n"), ("good/good.gin", GOOD)]);
    let report = collect_all(&package);
    assert!(capsule_of(&report, "app.good").is_some());
    assert!(capsule_of(&report, "app.bad").is_none());
    let bad = flaws_in(&report, "app.bad");
    assert!(
        bad.iter().any(|f| matches!(f.kind, FlawKind::Syntax(_))
            && f.path.as_ref().unwrap().ends_with("bad.gin")),
        "{bad:?}"
    );
    assert!(
        bad.iter()
            .any(|f| matches!(&f.kind, FlawKind::Skipped(reason) if reason.contains("syntax")))
    );
    assert!(flaws_in(&report, "app.good").is_empty());
}

#[test]
fn a_module_that_cannot_recover_is_skipped_and_its_dependents_say_why() {
    let flawed: String = (0..=REMOVALS_MODULE_MAX)
        .map(|i| format!("f{i}(n in 0 to 9) in 0 to 9: n - 3\n"))
        .collect();
    let (_root, package) = package(&[
        ("main.gin", "use app.lib f0\nagain() in 0 to 9: 1\n"),
        ("lib/lib.gin", flawed.as_str()),
    ]);
    let report = collect_root(&package);
    assert!(capsule_of(&report, "app.lib").is_none());
    assert!(capsule_of(&report, "app").is_none());
    let lib = flaws_in(&report, "app.lib");
    let checks = lib
        .iter()
        .filter(|f| matches!(f.kind, FlawKind::Check(_)))
        .count();
    assert_eq!(checks, REMOVALS_MODULE_MAX + 1);
    assert!(
        matches!(&lib.last().unwrap().kind, FlawKind::Skipped(reason) if reason.contains("more than"))
    );
    let main = flaws_in(&report, "app");
    assert_eq!(main.len(), 1, "{main:?}");
    assert!(
        matches!(&main[0].kind, FlawKind::Skipped(reason) if reason.contains("`app.lib`")),
        "{main:?}"
    );
    assert!(main[0].file.is_none() && main[0].path.is_none());
}

#[test]
fn strict_checks_still_stop_at_the_first_flaw() {
    let (_root, package) = package(&[(
        "main.gin",
        "one(n in 0 to 9) in 0 to 9: n - 3\ntwo(n in 0 to 9) in 0 to 9: n - 4\n",
    )]);
    assert!(
        package
            .check(GraphLimits::default(), Limits::default())
            .is_err()
    );
    let report = collect_root(&package);
    assert_eq!(flaws_in(&report, "app").len(), 2);
}
