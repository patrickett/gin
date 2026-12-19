//! `#entry` marks the function the program starts at; what it takes and returns is its author's.
use typecheck::{Limits, SourceCheckError, check_file, check_module_files};

fn check(text: &str) -> Result<typecheck::CheckedSourceFile, SourceCheckError> {
    let file = parser::parse_strict(text).expect("strict entry fixture");
    check_file(&file, Limits::default())
}

#[test]
fn the_marked_function_is_the_entry() {
    let checked = check("#entry\nmain() in 0 to 255: return 0\n").unwrap();
    assert_eq!(checked.entry, Some(0));
    assert_eq!(checked.functions[0].name, "main");
}

#[test]
fn the_entry_index_follows_declaration_order_not_marker_order() {
    let checked = check("five() in 0 to 16: return 5\n#entry\nstart() in 0 to 16: return five()\n");
    assert_eq!(checked.unwrap().entry, Some(1));
}

#[test]
fn no_marker_means_no_entry() {
    assert_eq!(check("main() in 0 to 255: return 0\n").unwrap().entry, None);
}

#[test]
fn an_entry_takes_and_returns_what_its_author_chooses() {
    for text in [
        "#entry\nmain(count in 0 to 2147483647, words in 0 to 18446744073709551615, environment in 0 to 18446744073709551615) in 0 to 255: count % 256\n",
        "#entry\nmain():\n    return\n",
        "#entry\nmain() in 0 to 1000: 0\n",
        "#unrestricted\nPair has\n    left in 0 to 9\n    right in 0 to 9\n\n#entry\nmain(pair Pair) in 0 to 255: pair.left\n",
    ] {
        assert_eq!(check(text).unwrap().entry, Some(0), "{text:?}");
    }
}

#[test]
fn a_marker_must_pair_with_exactly_one_function() {
    let cases = [
        (
            "#entry\n#entry\nmain() in 0 to 255: return 0\n",
            SourceCheckError::Duplicate,
        ),
        (
            "#entry\na() in 0 to 255: return 0\n#entry\nb() in 0 to 255: return 0\n",
            SourceCheckError::Duplicate,
        ),
        (
            "a() in 0 to 255: return 0\n#entry\n",
            SourceCheckError::Malformed,
        ),
        (
            "#entry\nlib use thing\na() in 0 to 255: return 0\n",
            SourceCheckError::Malformed,
        ),
    ];
    for (text, expected) in cases {
        assert_eq!(check(text).unwrap_err(), expected, "{text:?}");
    }
}

#[test]
fn a_marker_cannot_reach_across_files() {
    let files = [
        parser::parse_strict_file("#entry\n", 0).unwrap(),
        parser::parse_strict_file("main() in 0 to 255: return 0\n", 1).unwrap(),
    ];
    let failure = check_module_files("app", &files, &[], Limits::default());
    assert_eq!(failure.unwrap_err(), SourceCheckError::Malformed);
}

#[test]
fn the_entry_in_a_later_file_indexes_the_whole_module() {
    let files = [
        ast::SourceFile {
            name: Some("five".to_owned()),
            ..parser::parse_strict_file("five() in 0 to 16: return 5\n", 0).unwrap()
        },
        parser::parse_strict_file(
            "app.five use five\n\n#entry\nmain() in 0 to 16: return five()\n",
            1,
        )
        .unwrap(),
    ];
    let module = check_module_files("app", &files, &[], Limits::default()).unwrap();
    assert_eq!(module.checked().entry, Some(1));
}

/// `#entry` on a code binding marks the function the code is, not the value it is worked out from.
#[test]
fn a_code_binding_can_be_the_entry() {
    let checked = check(
        "#unrestricted\nByte is in 0 to 255\n\nbytes() [Byte; 2]: [1 as Byte, 2 as Byte]\n\n#entry\n#unchecked\nmain: bytes() as ()\n",
    )
    .unwrap();
    let entry = &checked.functions[checked.entry.unwrap() as usize];
    assert_eq!(entry.name, "main");
    assert!(entry.code.is_some());
}
