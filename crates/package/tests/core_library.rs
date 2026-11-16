//! The repository's own `core` library, checked as a package.
use std::fs;
use std::path::{Path, PathBuf};

use package::{GraphLimits, Package, PackageError};
use typecheck::{Limits, SourceCheckError};

fn core() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../core")
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let target = to.join(path.file_name().unwrap());
        if path.is_dir() {
            copy(&path, &target);
        } else {
            fs::copy(&path, &target).unwrap();
        }
    }
}

fn check_all(root: &Path) -> Result<package::CheckedPackage, PackageError> {
    Package::open(root)
        .expect("core manifest opens")
        .check_all(GraphLimits::default(), Limits::default())
}

#[test]
fn core_checks() {
    check_all(&core()).expect("core library checks");
}

#[test]
fn core_int_names_its_sibling_imports() {
    let copied = tempfile::tempdir().unwrap();
    copy(&core(), copied.path());
    let unsigned = copied.path().join("int/unsigned.gin");
    let text = fs::read_to_string(&unsigned).unwrap();
    assert!(text.lines().any(|line| line == "use ArithmeticFailure"));
    let without: String = text
        .lines()
        .filter(|line| *line != "use ArithmeticFailure")
        .map(|line| format!("{line}\n"))
        .collect();
    fs::write(&unsigned, without).unwrap();
    let Err(PackageError::Check {
        module,
        path,
        failure,
    }) = check_all(copied.path())
    else {
        panic!("ArithmeticFailure is declared in failure.gin and must be imported to be used");
    };
    assert_eq!(module, "core.int");
    assert_eq!(path, Some(unsigned));
    assert_eq!(failure.error, SourceCheckError::UnknownName);
}
