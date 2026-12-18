use backend::{NativeCompiler, Profile};
use std::path::Path;
use std::process::Command;

fn main_module() -> &'static str {
    "module {
    llvm.linker_options [\"-lSystem\"]
    func.func private @exit(i32)
    func.func @main() -> i32 {
        %status = arith.constant 23 : i32
        func.call @exit(%status) : (i32) -> ()
        return %status : i32
    } }"
}

/// A `main` that only returns its status, asking for no library, so it compiles for any target.
fn status_module() -> &'static str {
    "module { func.func @main() -> i32 {
        %status = arith.constant 23 : i32
        return %status : i32
    } }"
}

fn assert_runs(objects: &[&Path], directory: &Path) {
    let executable = directory.join("program");
    let (linked, diagnostics) = NativeCompiler::link_executables(objects, &executable, None, None);
    assert!(linked, "{diagnostics:?}");
    assert_eq!(Command::new(executable).status().unwrap().code(), Some(23));
}

#[test]
fn modules_keep_private_symbols_and_cross_module_calls() {
    let directory = tempfile::tempdir().unwrap();
    let modules: Vec<_> = [("left", 11), ("right", 12)]
        .into_iter()
        .map(|(name, value)| {
            format!(
                "module {{
                llvm.func internal @helper() -> i64 {{
                    %value = llvm.mlir.constant({value} : i64) : i64
                    llvm.return %value : i64
                }}
                llvm.func @{name}() -> i64 {{
                    %value = llvm.call @helper() : () -> i64
                    llvm.return %value : i64
                }}
            }}"
            )
        })
        .chain(std::iter::once(
            "module {
            llvm.linker_options [\"-lSystem\"]
            func.func private @left() -> i64
            func.func private @right() -> i64
            func.func private @exit(i32)
            func.func @main() -> i32 {
                %left = func.call @left() : () -> i64
                %right = func.call @right() : () -> i64
                %sum = arith.addi %left, %right : i64
                %status = arith.trunci %sum : i64 to i32
                func.call @exit(%status) : (i32) -> ()
                return %status : i32
            }
        }"
            .to_owned(),
        ))
        .collect();
    let paths: Vec<_> = (0..3)
        .map(|index| directory.path().join(format!("module {index}.o")))
        .collect();
    let inputs: Vec<_> = modules
        .iter()
        .zip(&paths)
        .map(|(text, path)| (text.as_str(), path.as_path()))
        .collect();
    let compiler = NativeCompiler::default();
    for (profile, fast) in [
        (Profile::Debug, false),
        (Profile::Release, false),
        (Profile::Release, true),
    ] {
        let (emitted, diagnostics) = compiler.native_from_mlir_texts(&inputs, profile, fast, None);
        assert!(emitted, "{diagnostics:?}");
        assert_runs(
            &paths.iter().map(|p| p.as_path()).collect::<Vec<_>>(),
            directory.path(),
        );
    }
}

#[test]
fn a_literal_containing_the_split_marker_is_preserved() {
    let directory = tempfile::tempdir().unwrap();
    let marker = "// gin-native-module-boundary";
    let text = format!(
        "module {{
        llvm.mlir.global private constant @text(\"{marker}\") : !llvm.array<{} x i8>
    }}",
        marker.len()
    );
    let data = directory.path().join("data.o");
    let main = directory.path().join("main.o");
    let compiler = NativeCompiler::default();
    let (emitted, diagnostics) = compiler.native_from_mlir_texts(
        &[(&text, &data), (main_module(), &main)],
        Profile::Debug,
        false,
        None,
    );
    assert!(emitted, "{diagnostics:?}");
    let bytes = std::fs::read(&data).unwrap();
    assert!(
        bytes
            .windows(marker.len())
            .any(|bytes| bytes == marker.as_bytes())
    );
    assert_runs(&[&data, &main], directory.path());
}

#[test]
fn compiler_failures_are_collected_in_module_order() {
    let directory = tempfile::tempdir().unwrap();
    let first = directory.path().join("missing-first/first.o");
    let valid = directory.path().join("valid.o");
    let last = directory.path().join("missing-last/last.o");
    let compiler = NativeCompiler::default();
    let (emitted, diagnostics) = compiler.native_from_mlir_texts(
        &[
            (main_module(), &first),
            (main_module(), &valid),
            (main_module(), &last),
        ],
        Profile::Debug,
        false,
        None,
    );
    assert!(!emitted);
    assert_eq!(diagnostics.len(), 2, "{diagnostics:?}");
    assert!(format!("{:?}", diagnostics[0]).contains("missing-first"));
    assert!(format!("{:?}", diagnostics[1]).contains("missing-last"));
    assert!(valid.is_file());
}

#[test]
fn batch_objects_honor_the_target() {
    let directory = tempfile::tempdir().unwrap();
    let paths = [
        directory.path().join("one.o"),
        directory.path().join("two.o"),
    ];
    let compiler = NativeCompiler::default();
    let (emitted, diagnostics) = compiler.native_from_mlir_texts(
        &[(status_module(), &paths[0]), (status_module(), &paths[1])],
        Profile::Debug,
        false,
        Some("x86_64-unknown-linux-gnu"),
    );
    assert!(emitted, "{diagnostics:?}");
    for path in paths {
        let bytes = std::fs::read(path).unwrap();
        assert_eq!(&bytes[..4], b"\x7fELF");
        assert_eq!(&bytes[18..20], &[62, 0]);
    }
}

#[test]
fn duplicate_output_paths_are_rejected_before_compilation() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("same.o");
    let (emitted, diagnostics) = NativeCompiler::default().native_from_mlir_texts(
        &[(main_module(), &path), (main_module(), &path)],
        Profile::Debug,
        false,
        None,
    );
    assert!(!emitted);
    assert!(format!("{diagnostics:?}").contains("object output paths must be distinct"));
    assert!(!path.exists());
}
