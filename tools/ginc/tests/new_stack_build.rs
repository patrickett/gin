//! Native builds on the new stack: profiles, `--fast-llvm`, `--emit obj`, and where an
//! artifact goes when `--output` is not given.
#[path = "support/package.rs"]
mod support;
use std::process::{Command, Output};

const MANIFEST: &str = "#settings\nmodule: \"app\"\nversion: 0.1.0\ntarget: \"library\"\n";
const PROGRAM: &str = "os.macho use start\nos.process use Process\n\n#entry\n#unchecked\nmain: start('app.enter') as (process Process)\n\nenter(process Process): process.exit(0)\n";

fn ginc() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ginc"));
    command
        .env_remove("GIN_PROFILE_JSON")
        .env_remove("GINC_TIMINGS")
        .env_remove("GINC_FAST_LLVM")
        .env("NO_COLOR", "1");
    command
}

fn package(files: &[(&str, &str)]) -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(
        directory.path().join("mod.flask"),
        format!("{MANIFEST}\n{}", support::DEPENDENCIES),
    )
    .unwrap();
    support::link_libraries(directory.path());
    for (path, text) in files {
        let path = directory.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    directory
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn the_default_output_is_under_target_by_profile_and_module_name() {
    for (flags, profile) in [
        (&[][..], "debug"),
        (&["--profile", "release"][..], "release"),
    ] {
        let directory = package(&[("main.gin", PROGRAM)]);
        let output = ginc()
            .args(["--emit", "exe"])
            .args(flags)
            .arg(directory.path())
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", stderr(&output));
        let artifact = directory.path().join("target").join(profile).join("app");
        assert!(artifact.is_file(), "{profile}: {}", stderr(&output));
        assert!(
            stderr(&output).contains(&format!("Artifact {}", artifact.display())),
            "{}",
            stderr(&output)
        );
        assert!(Command::new(&artifact).status().unwrap().success());
    }
}

#[test]
fn a_file_of_the_root_module_builds_the_package_at_the_same_default_output() {
    let directory = package(&[("main.gin", PROGRAM)]);
    let output = ginc()
        .args(["--emit", "exe"])
        .arg(directory.path().join("main.gin"))
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(directory.path().join("target/debug/app").is_file());
}

#[test]
fn a_module_folder_with_an_entry_builds_under_its_own_name() {
    let tool = PROGRAM.replace("'app.enter'", "'app.tool.enter'");
    let directory = package(&[("tool/tool.gin", &tool)]);
    let output = ginc()
        .args(["--emit", "exe"])
        .arg(directory.path().join("tool"))
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    // The package root is a library with no entry; the selected module is the program.
    assert!(directory.path().join("target/debug/tool").is_file());
}

#[test]
fn an_explicit_output_wins_and_leaves_no_target_directory() {
    let directory = package(&[("main.gin", PROGRAM)]);
    let program = directory.path().join("elsewhere");
    let output = ginc()
        .args(["--emit", "exe", "--output"])
        .arg(&program)
        .arg(directory.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(program.is_file());
    assert!(!directory.path().join("target").exists());
}

/// D1: a root with `#entry` is built by default, a library is only checked.
#[test]
fn the_default_action_builds_a_program_and_only_checks_a_library() {
    let program = package(&[("main.gin", PROGRAM)]);
    let output = ginc()
        .args(["--emit", "auto"])
        .arg(program.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(program.path().join("target/debug/app").is_file());
    let library = package(&[("main.gin", "one() in 0 to 1: return 1\n")]);
    let output = ginc()
        .args(["--emit", "auto"])
        .arg(library.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(!library.path().join("target").exists());
}

#[test]
fn building_a_library_as_an_executable_says_there_is_no_entry() {
    let library = package(&[("main.gin", "one() in 0 to 1: return 1\n")]);
    let output = ginc()
        .args(["--emit", "exe"])
        .arg(library.path())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains("error: package failed: the root module has no `#entry`"),
        "{}",
        stderr(&output)
    );
    assert!(!library.path().join("target/debug/app").exists());
}

/// The system enters a program by code: `#entry` on a function can be run by the interpreter but
/// not built.
#[test]
fn building_a_program_whose_entry_is_a_function_says_it_is_not_code() {
    let directory = package(&[("main.gin", "#entry\nstart() in 0 to 255: 0\n")]);
    let output = ginc()
        .args(["--emit", "exe"])
        .arg(directory.path())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains("the `#entry` `start` is a function"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn status_names_the_profile_and_the_optimization() {
    let directory = package(&[("main.gin", PROGRAM)]);
    let cases: [(&[&str], &str); 3] = [
        (&[], "debug [unoptimized]"),
        (&["--profile", "release"], "release [optimized]"),
        (
            &["--profile", "release", "--fast-llvm"],
            "release [fast LLVM]",
        ),
    ];
    for (flags, expected) in cases {
        let output = ginc()
            .args(["--emit", "exe"])
            .args(flags)
            .arg(directory.path())
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", stderr(&output));
        assert!(
            stderr(&output).contains(expected),
            "{expected}: {}",
            stderr(&output)
        );
    }
}

#[test]
fn emit_obj_writes_one_object_per_module_and_links_nothing() {
    let directory = package(&[
        (
            "main.gin",
            "app.util use five\n#entry\nstart() in 0 to 255: 0\n",
        ),
        ("util/util.gin", "five() in 0 to 16: return 5\n"),
    ]);
    let output = ginc()
        .args(["--emit", "obj"])
        .arg(directory.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    let objects = directory.path().join("target/debug/app.objects");
    let mut names: Vec<_> = std::fs::read_dir(&objects)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, ["app.o", "app.util.o"]);
    assert!(!directory.path().join("target/debug/app").exists());
    // An explicit directory is used as given, in either profile.
    let chosen = directory.path().join("objects");
    let output = ginc()
        .args(["--emit", "obj", "--profile", "release", "--output"])
        .arg(&chosen)
        .arg(directory.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(chosen.join("app.o").is_file() && chosen.join("app.util.o").is_file());
}

#[test]
fn a_library_also_yields_objects() {
    let library = tempfile::tempdir().unwrap();
    std::fs::write(library.path().join("mod.flask"), MANIFEST).unwrap();
    std::fs::create_dir(library.path().join("a")).unwrap();
    std::fs::write(
        library.path().join("a/a.gin"),
        "one() in 0 to 1: return 1\n",
    )
    .unwrap();
    let output = ginc()
        .args(["--emit", "obj"])
        .arg(library.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(
        library
            .path()
            .join("target/debug/library.objects/app.a.o")
            .is_file()
    );
}

/// `core` and `os` linked inside the package are packages of their own, not modules of it.
#[test]
fn a_library_with_its_dependencies_inside_it_yields_only_its_own_objects() {
    let library = tempfile::tempdir().unwrap();
    std::fs::write(
        library.path().join("mod.flask"),
        format!("{MANIFEST}\n{}", support::DEPENDENCIES),
    )
    .unwrap();
    support::link_libraries(library.path());
    std::fs::create_dir(library.path().join("a")).unwrap();
    std::fs::write(
        library.path().join("a/a.gin"),
        "core.target use register_bits\n\nwidth() in 0 to 64: register_bits\n",
    )
    .unwrap();
    let output = ginc()
        .args(["--emit", "obj"])
        .arg(library.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    let objects = library.path().join("target/debug/library.objects");
    assert!(objects.join("app.a.o").is_file());
    assert!(!objects.join("app.core.memory.pointer.o").exists());
}
