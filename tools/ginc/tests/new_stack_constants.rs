//! Recorded compile-time queries and exact arithmetic lower to real artifacts: the MLIR carries
//! the number, and the native executable exits with it.
#[path = "support/package.rs"]
mod support;
use std::path::Path;
use std::process::{Command, Output};

fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn package(main: &str) -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    write(
        directory.path(),
        "mod.flask",
        "#settings\nmodule: \"consts\"\nversion: 0.1.0\n",
    );
    write(directory.path(), "main.gin", main);
    directory
}

fn ginc(arguments: &[&str], package: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(arguments)
        .arg(package)
        .output()
        .unwrap()
}

fn mlir(main: &str) -> String {
    let output = ginc(&["--emit", "mlir"], package(main).path());
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

/// What the program built from `main` exits with when its entry is given each of `inputs`.
fn run(main: &str, inputs: &[usize]) -> Vec<Option<i32>> {
    let directory = tempfile::tempdir().unwrap();
    support::write_program(directory.path(), "consts", main);
    let program = directory.path().join("program");
    let built = ginc(
        &["--emit", "exe", "--output", program.to_str().unwrap()],
        directory.path(),
    );
    assert!(built.status.success(), "{built:?}");
    inputs
        .iter()
        .map(|input| support::status(&program, *input))
        .collect()
}

const POINT: &str = "#unrestricted\nPoint has\n    x in 0 to 9\n    y in 0 to 300\n\n";

#[test]
fn a_size_is_an_emitted_constant_and_the_executable_exits_with_it() {
    let text = mlir(&format!("{POINT}size() in 0 to 255: return #size(Point)\n"));
    assert!(text.contains("arith.constant 4 : i8"), "{text}");
    assert_eq!(
        run(
            &format!("{POINT}#entry\nstart(n in 0 to 9) in 0 to 255: return #size(Point) + n\n"),
            &[0, 9]
        ),
        [Some(4), Some(13)]
    );
    assert_eq!(
        run(
            &format!(
                "{POINT}#entry\nstart(n in 0 to 9) in 0 to 255: return #size(Point) * 10 + #alignment(Point) + n\n"
            ),
            &[0, 9]
        ),
        [Some(42), Some(51)]
    );
}

#[test]
fn a_size_that_depends_on_a_type_parameter_lowers_per_instance() {
    // The node becomes the instance's number: `Word` is one byte, `Pair` two.
    let source = "#unrestricted\nWord has value in 0 to 255\n#unrestricted\nPair has\n    a in 0 to 255\n    b in 0 to 255\n\nwidth(element) in 0 to 4611686018427387904: return #size(element)\n\n#entry\nstart(n in 0 to 9) in 0 to 255:\n    x in 0 to 4611686018427387904: width(Word)\n    y in 0 to 4611686018427387904: width(Pair)\n    when y > x then\n        return 7 + n\n    return 1 + n\n";
    assert_eq!(run(source, &[0, 9]), [Some(7), Some(16)]);
    // Control: the same size twice is not greater.
    let same = source.replace("width(Pair)", "width(Word)");
    assert_eq!(run(&same, &[0, 9]), [Some(1), Some(10)]);
}

#[test]
fn a_sum_size_per_instance_matches_the_checker() {
    // Instantiation lays out `Slot(...)` by the checker's rule: `Small` spares values, so
    // `.Vacant` is one of them (1 byte); `Byte` spares none, so a tag comes first (2 bytes);
    // `Wide` is 8-aligned, so the tag is padded to 8 (16 bytes).
    let source = "#unrestricted\nSmall is in 0 to 200\n#unrestricted\nByte is in 0 to 255\n#unrestricted\nWide is in 0 to 18446744073709551615\n#unrestricted\nSlot(element) is .Vacant or .Full(element)\n\nwidth(element) in 0 to 4611686018427387904: return #size(element)\n\n#entry\nstart(n in 0 to 9) in 0 to 255:\n    when width(Slot(Small)) = 1 then\n        when width(Slot(Byte)) = 2 then\n            when width(Slot(Wide)) = 16 then\n                return 42 + n\n            return 3\n        return 2\n    return 1\n";
    assert_eq!(run(source, &[0, 9]), [Some(42), Some(51)]);
}
