//! A text literal where an array is declared is an owned array of its bytes: read, written and
//! handed on at run time, each binding its own copy.
#[path = "support/package.rs"]
mod support;
use std::process::Command;

const TYPES: &str = "\
#unrestricted
Byte is in 0 to 255

#unrestricted
Ascii is in 0 to 127

#unrestricted
Wide is in 0 to 70000

at(n in 1 to 20, text ref [Byte; n], k in 0 to 9 where < n) Byte: text.[k]
ascii(n in 1 to 20, text ref [Ascii; n], k in 0 to 9 where < n) Ascii: text.[k]
wide(text ref [Wide; 10], k in 0 to 9) Wide: text.[k]
given(text [Byte; 10], k in 0 to 9) Byte: text.[k]
letters() [Byte; 10]: 'abcdefghij'
alphabet [Byte; 10] := 'abcdefghij'
made := letters()
";

fn statuses(body: &str) -> Vec<Option<i32>> {
    let directory = tempfile::tempdir().unwrap();
    let package = directory.path().join("app");
    let source = format!("{TYPES}\n#entry\nstart(n in 0 to 9) in 0 to 255:\n{body}");
    support::write_program(&package, "app", &source);
    let program = directory.path().join("program");
    let built = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "exe", "--output"])
        .arg(&program)
        .arg(&package)
        .output()
        .unwrap();
    assert!(built.status.success(), "{body}\n{built:?}");
    [0, 3, 9].map(|n| support::status(&program, n)).to_vec()
}

#[test]
fn each_byte_is_read_back_where_it_was_written() {
    let expected = vec![Some(97), Some(100), Some(106)];
    for body in [
        "    text [Byte; 10] := 'abcdefghij'\n    text.[n]\n",
        "    text [Byte; 10]: 'abcdefghij'\n    text.[n]\n",
        "    text := letters()\n    text.[n]\n",
        "    alphabet.[n]\n",
        "    made.[n]\n",
        "    found in 0 to 255: 0\n    for k in 0 to 9 do\n        when k = n then\n            found :: alphabet.[k]\n    found\n",
        "    at('abcdefghij', n)\n",
        "    ascii('abcdefghij', n)\n",
        "    wide('abcdefghij', n) % 256\n",
        "    given('abcdefghij', n)\n",
    ] {
        assert_eq!(statuses(body), expected, "{body}");
    }
}

#[test]
fn a_write_changes_only_its_own_copy() {
    let body = "    first [Byte; 10]: 'abcdefghij'\n    second [Byte; 10]: 'abcdefghij'\n    first.[3] :: 7\n    when n = 3 then\n        return first.[n]\n    second.[3]\n";
    assert_eq!(statuses(body), vec![Some(100), Some(7), Some(100)]);
}

/// Each of these falls through, with calls, stores and locals in its branches.
#[test]
fn a_condition_of_several_comparisons_chooses_its_branch() {
    for (condition, holds) in [
        ("n >= 3 and n <= 8", [false, true, false]),
        ("n = 0 or n = 9", [true, false, true]),
        ("not (n = 0 or n = 9)", [false, true, false]),
        ("n > 0 and n > 2 and n < 9", [false, true, false]),
        ("n is in 1 to 5 and n < 9", [false, true, false]),
        ("n < 9 and text.[n] = 100", [false, true, false]),
    ] {
        let expected: Vec<_> = holds.map(|held| Some(if held { 11 } else { 22 })).to_vec();
        let local = format!(
            "    text := letters()\n    out in 0 to 99: 0\n    when {condition} then\n        out :: 11\n    else\n        out :: 22\n    out\n"
        );
        assert_eq!(statuses(&local), expected, "{condition}");
        let store = format!(
            "    text: letters()\n    out: [22 as Byte; 2]\n    when {condition} then\n        out.[0] :: 11\n    out.[0]\n"
        );
        assert_eq!(statuses(&store), expected, "{condition}");
    }
}
