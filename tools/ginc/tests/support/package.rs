//! A test program as a package that has this repository's `core` and `os`, and that ends through
//! its process, as `os.darwin` begins it: an executable links libSystem only when one of its
//! objects asks for it.

#![allow(dead_code)]

use std::path::Path;

/// The `#dependencies` section of a package whose `core` and `os` are the ones `link_libraries`
/// puts beside its manifest.
pub const DEPENDENCIES: &str = "#dependencies\ncore: './core'\nos: './os'\n";

/// Links this repository's `core` and `os` into `root`.
pub fn link_libraries(root: &Path) {
    for library in ["core", "os"] {
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(library);
        std::os::unix::fs::symlink(source.canonicalize().unwrap(), root.join(library)).unwrap();
    }
}

/// The manifest of a package named `module` that has `core` and `os`.
pub fn manifest(module: &str) -> String {
    format!("#settings\nmodule: '{module}'\nversion: 0.1.0\n\n{DEPENDENCIES}")
}

/// Writes a package named `module` at `root` whose `main.gin` is `source` made `exiting`.
pub fn write_program(root: &Path, module: &str, source: &str) {
    write_main(root, module, &exiting(source));
}

/// Writes a package named `module` at `root` whose `main.gin` is `source` made
/// `exiting_constant`.
pub fn write_constant_program(root: &Path, module: &str, source: &str) {
    write_main(root, module, &exiting_constant(source));
}

fn write_main(root: &Path, module: &str, main: &str) {
    std::fs::create_dir_all(root).unwrap();
    link_libraries(root);
    std::fs::write(root.join("mod.flask"), manifest(module)).unwrap();
    std::fs::write(root.join("main.gin"), main).unwrap();
}

/// What a program `exiting` makes passes an entry that takes a number: how many arguments it was
/// run with past its name, below 10. It is known only when the program runs, so the checker
/// cannot work the entry's call out while compiling.
pub const INPUT: &str = "(process.count + 9) % 10";

/// The arguments that make a program `exiting` made pass its entry `input`.
pub fn arguments(input: usize) -> Vec<&'static str> {
    assert!(input < 10, "an input of {input} is past 9");
    vec!["x"; input]
}

/// The status the program at `program` exits with when its entry is given `input`.
pub fn status(program: &Path, input: usize) -> Option<i32> {
    std::process::Command::new(program)
        .args(arguments(input))
        .status()
        .unwrap()
        .code()
}

/// `source` whose `#entry` takes one parameter, given `INPUT`, made `exiting_constant`. An entry
/// that takes nothing is refused: the checker would work out its call while compiling, and the
/// program built would exit with a constant, running none of the code the test is about.
pub fn exiting(source: &str) -> String {
    let (main, given) = entered(source);
    assert!(
        given,
        "an entry that takes no input is worked out while compiling; give it one, or use \
         `exiting_constant` for a program whose status does not matter: {source}"
    );
    main
}

/// `source` whose `#entry` is an ordinary function, called by a new entry, `enter`, that begins the
/// process and ends it with what that function gives back. An entry that takes one parameter is
/// given `INPUT`; one that takes nothing may be worked out while compiling, so this is for a
/// program built only to see that it builds, links or starts.
pub fn exiting_constant(source: &str) -> String {
    entered(source).0
}

/// `source` with the entry `enter`, and whether `enter` gives the entry of `source` `INPUT`.
fn entered(source: &str) -> (String, bool) {
    let (before, after) = source
        .split_once("#entry\n")
        .unwrap_or_else(|| panic!("no `#entry` in {source}"));
    let name_end = after.find(['(', ' ', ':']).unwrap();
    let name = &after[..name_end];
    let rest = &after[name_end..];
    let (input, call) = if rest.starts_with("()") {
        (String::new(), format!("{name}()"))
    } else if rest.starts_with('(') {
        let parameters = &rest[1..rest.find(')').unwrap()];
        assert!(
            !parameters.contains(','),
            "an entry with more than one parameter: {source}"
        );
        (format!("    input := {INPUT}\n"), format!("{name}(input)"))
    } else {
        (String::new(), name.to_owned())
    };
    let newline = if after.ends_with('\n') { "" } else { "\n" };
    let main = format!(
        "os.darwin use Process\n{before}{after}{newline}\n#entry\nenter():\n    process := Process.begin()\n{input}    process.exit({call})\n"
    );
    (main, !input.is_empty())
}
