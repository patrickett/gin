//! `[a, b, c]`: an array of written elements, each computed where it is written, held in memory
//! and read back by index.
use std::process::Command;

/// The exit status of the program built from `source`.
fn status(source: &str) -> i32 {
    let directory = tempfile::tempdir().unwrap();
    let package = directory.path().join("app");
    std::fs::create_dir(&package).unwrap();
    std::fs::write(
        package.join("mod.flask"),
        "#settings\nmodule: 'app'\nversion: 0.0.0\n",
    )
    .unwrap();
    std::fs::write(package.join("main.gin"), source).unwrap();
    let program = directory.path().join("program");
    let built = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "exe", "--output"])
        .arg(&program)
        .arg(&package)
        .output()
        .unwrap();
    assert!(built.status.success(), "{source}\n{built:?}");
    Command::new(&program).status().unwrap().code().unwrap()
}

const BYTES: &str = "\
#unrestricted
Byte is in 0 to 255

low(word in 0 to 0xFFFFFFFF) Byte: word % 256

bytes(word in 0 to 0xFFFFFFFF) [Byte; 4]:
    [low(word), low(word / 256), low(word / 65536), low(word / 16777216)]
";

#[test]
fn each_element_is_stored_in_order() {
    for (index, expected) in [(0, 0x01), (1, 0x10), (2, 0x00), (3, 0xD4)] {
        let source = format!(
            "{BYTES}\n#entry\nstart() in 0 to 255:\n    four := bytes(0xD4001001)\n    four.[{index}]\n"
        );
        assert_eq!(status(&source), expected, "element {index}");
    }
}

#[test]
fn elements_of_a_record_type_keep_their_fields() {
    let source = "\
#unrestricted
Pair has
    low in 0 to 9
    high in 0 to 9

pairs() [Pair; 2]: [Pair(low: 1, high: 2), Pair(low: 3, high: 4)]

#entry
start() in 0 to 255:
    both := pairs()
    both.[1].high * 10 + both.[0].low
";
    assert_eq!(status(source), 41);
}
