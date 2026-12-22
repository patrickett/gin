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
    let package = Package::open(root).expect("core manifest opens");
    let limits = Limits {
        target: package.target_triple(),
        // `core.os.macho` lays out whole objects while compiling: the budget `ginc` gives.
        work_max: Limits::default().work_max * 160,
        ..Limits::default()
    };
    package.check_all(GraphLimits::default(), limits)
}

#[test]
fn core_checks() {
    check_all(&core()).expect("core library checks");
}

#[test]
fn core_int_imports_the_shared_arithmetic_failure() {
    let copied = tempfile::tempdir().unwrap();
    copy(&core(), copied.path());
    let ints = copied.path().join("int/int.gin");
    let text = fs::read_to_string(&ints).unwrap();
    assert!(text.contains("core.ops use Arithmetic, ArithmeticFailure, Bounded"));
    let without = text.replace(
        "core.ops use Arithmetic, ArithmeticFailure, Bounded",
        "core.ops use Arithmetic, Bounded",
    );
    fs::write(&ints, without).unwrap();
    let Err(PackageError::Check {
        module,
        path,
        failure,
    }) = check_all(copied.path())
    else {
        panic!("ArithmeticFailure is declared in core.ops and must be imported to be used");
    };
    assert_eq!(module, "core.int");
    assert_eq!(path, Some(ints));
    assert_eq!(failure.error, SourceCheckError::UnknownName);
}
