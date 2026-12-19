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
    std::fs::create_dir_all(root).unwrap();
    link_libraries(root);
    std::fs::write(root.join("mod.flask"), manifest(module)).unwrap();
    std::fs::write(root.join("main.gin"), exiting(source)).unwrap();
}

/// `source` whose `#entry` is an ordinary function, called by a new entry, `enter`, that begins the
/// process and ends it with what that function gives back.
pub fn exiting(source: &str) -> String {
    let (before, after) = source
        .split_once("#entry\n")
        .unwrap_or_else(|| panic!("no `#entry` in {source}"));
    let name_end = after.find(['(', ' ', ':']).unwrap();
    let name = &after[..name_end];
    let call = match after[name_end..].strip_prefix("()") {
        Some(_) => format!("{name}()"),
        None => {
            assert!(
                !after[name_end..].starts_with('('),
                "an entry with parameters: {source}"
            );
            name.to_owned()
        }
    };
    let newline = if after.ends_with('\n') { "" } else { "\n" };
    format!(
        "os.darwin use Process\n{before}{after}{newline}\n#entry\nenter():\n    process := Process.begin()\n    process.exit({call})\n"
    )
}
