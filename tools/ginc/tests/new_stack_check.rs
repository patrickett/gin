//! Real compiler binary checks only: these tests do not emit or execute Gin code.
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use diagnostic::DiagnosticPathExt;
use ginc::cli::{Args, Emit};
use ginc::compile::{CompileResult, GinCompiler};
use ginc::reporting::{CheckOptions, MessageFormat};
use serde_json::Value;

const VALID: &str = include_str!("../../../crates/typecheck/examples/source-echo.gin");
const INVALID: &str = include_str!("../../../crates/typecheck/examples/source-echo-invalid.gin");

fn fixture(text: &str) -> (tempfile::TempDir, PathBuf) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("input.gin");
    std::fs::write(&path, text).unwrap();
    (directory, path)
}

fn command(path: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ginc"));
    command
        .args(["--emit", "check"])
        .arg("--message-format=json")
        .arg(path)
        .env_remove("GIN_PROFILE_JSON")
        .env_remove("GINC_TIMINGS")
        .env_remove("GINC_FAST_LLVM");
    command
}

fn messages(output: &Output) -> Vec<Value> {
    let stdout = std::str::from_utf8(&output.stdout).unwrap();
    stdout
        .lines()
        .map(|line| {
            serde_json::from_str(line).unwrap_or_else(|error| panic!("{error}: {line}\n{output:?}"))
        })
        .collect()
}

fn finished(messages: &[Value]) -> &Value {
    let summaries: Vec<_> = messages
        .iter()
        .filter(|message| message["reason"] == "check-finished")
        .collect();
    assert_eq!(summaries.len(), 1, "{messages:?}");
    summaries[0]
}

fn diagnostic<'a>(messages: &'a [Value], code: &str) -> &'a Value {
    messages
        .iter()
        .find(|message| message["reason"] == "diagnostic" && message["code"] == code)
        .unwrap_or_else(|| panic!("missing {code}: {messages:?}"))
}

fn files(directory: &Path) -> Vec<String> {
    let mut names: Vec<_> = std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn compiler_binary_checks_real_new_source_fixtures_without_artifacts() {
    for text in [
        VALID,
        include_str!("../../../crates/typecheck/examples/window-source.gin"),
        "Marker has
finish(value Marker):
    Marker := value
    return
drain(values (Marker, Marker)):
    for value in values do
        finish(value)
    return
",
    ] {
        let (directory, path) = fixture(text);
        let before = files(directory.path());
        let output = command(&path)
            .current_dir(directory.path())
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let messages = messages(&output);
        assert_eq!(finished(&messages)["success"], true);
        assert_eq!(finished(&messages)["errors"], 0);
        assert_eq!(files(directory.path()), before);
        assert!(!String::from_utf8_lossy(&output.stderr).contains("Built"));
    }
}

#[test]
fn semantic_failure_points_at_the_failing_expression_inside_its_construct() {
    let text = format!("-- hé 🦀\ngood(): return\n{INVALID}");
    let (directory, path) = fixture(&text);
    let source = parser::parse_strict(&text).unwrap();
    let construct = source.span_table.get(source.items[1].span_id);
    let output = command(&path)
        .current_dir(directory.path())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let messages = messages(&output);
    let failure = diagnostic(&messages, "source-check-unproved");
    assert_eq!(
        failure["file"],
        path.normalize_diagnostic_path().to_str().unwrap()
    );
    // The primary range is the exact expression the checker was proving (the returned `0`),
    // which lies inside the construct; the construct itself is the related range. This is the
    // same data the REPL and the JSONL protocol report (`crate::flaw`).
    let start = usize::try_from(failure["range"]["byte_start"].as_u64().unwrap()).unwrap();
    let end = usize::try_from(failure["range"]["byte_end"].as_u64().unwrap()).unwrap();
    assert_eq!(&text[start..end], "0");
    assert!(construct.start() <= start && end <= construct.end());
    assert_eq!(failure["label"], "the expression being checked");
    let related = &failure["related"][0];
    assert_eq!(related["label"], "enclosing source construct");
    assert_eq!(related["range"]["byte_start"], construct.start());
    assert_eq!(related["range"]["byte_end"], construct.end());
    assert_eq!(failure["range"]["start"]["line"], 4);
    // What the checker had proved there is reported as arguments.
    let facts: Vec<&Value> = failure["args"].as_array().unwrap().iter().collect();
    assert!(
        facts
            .iter()
            .any(|a| a[1] == "0 <= value <= 16" || a.to_string().contains("0 <= value <= 16")),
        "{facts:?}"
    );
    assert_eq!(failure["dependency"], false);
    assert_eq!(finished(&messages)["success"], false);
    assert_eq!(finished(&messages)["errors"], 1);
}

#[test]
fn parser_failures_keep_parser_codes_and_never_reach_the_checker() {
    let text = "-- hé 🦀\nbroken := @\n";
    let (_directory, path) = fixture(text);
    let output = command(&path).output().unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let messages = messages(&output);
    let failures: Vec<_> = messages
        .iter()
        .filter(|message| message["reason"] == "diagnostic")
        .collect();
    assert!(!failures.is_empty());
    assert!(failures.iter().all(|message| {
        message["code"].as_str().unwrap().starts_with("parse-")
            || message["code"].as_str().unwrap().starts_with("lex-")
    }));
    let at = text.find('@').unwrap();
    assert!(failures.iter().any(|message| {
        message["range"]["byte_start"]
            .as_u64()
            .is_some_and(|start| start >= at as u64)
    }));
    assert_eq!(finished(&messages)["success"], false);
}

#[test]
fn unsupported_source_is_not_silently_checked_by_another_engine() {
    // Division used to be the construct the new checker lacked; it now has `/` and the other
    // integer operations (`integer_ops.rs`), so a comparison stands in for "legacy-valid, not
    // yet supported here".
    let text = "main: 1 = 2\n";
    let (_directory, path) = fixture(text);
    let output = command(&path).output().unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let messages = messages(&output);
    diagnostic(&messages, "source-check-unsupported");
    assert_eq!(finished(&messages)["success"], false);
}

#[test]
fn loose_file_check_ignores_unrelated_sources_and_writes_requested_profile() {
    let (directory, path) = fixture(VALID);
    std::fs::write(directory.path().join("other.gin"), "not valid Gin @@@").unwrap();
    let profile = directory.path().join("profile.json");
    std::fs::write(&profile, "leave unchanged").unwrap();
    let before = files(directory.path());
    let output = command(&path)
        .current_dir(directory.path())
        .env("GIN_PROFILE_JSON", &profile)
        .env("GINC_TIMINGS", "1")
        .env("GINC_FAST_LLVM", "1")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(finished(&messages(&output))["success"], true);
    let profile: Value = serde_json::from_slice(&std::fs::read(profile).unwrap()).unwrap();
    assert!(profile.is_object(), "{profile:?}");
    assert_eq!(files(directory.path()), before);
}

#[test]
fn all_omitted_errors_still_mean_failure() {
    let (_directory, path) = fixture(INVALID);
    let output = command(&path).arg("--max-errors=0").output().unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let messages = messages(&output);
    assert!(
        messages
            .iter()
            .all(|message| message["reason"] != "diagnostic")
    );
    let summary = finished(&messages);
    assert_eq!(summary["success"], false);
    assert_eq!(summary["errors"], 1);
    assert_eq!(summary["omitted_errors"], 1);
}

#[test]
fn check_rejects_native_options_even_when_explicitly_defaulted() {
    let (directory, path) = fixture(VALID);
    let options: &[&[&str]] = &[
        &["--profile", "release"],
        &["--output", "do-not-create"],
        &["--no-cache"],
        &["--fast-llvm"],
    ];
    for options in options {
        let output = command(&path)
            .current_dir(directory.path())
            .args(*options)
            .output()
            .unwrap();
        assert!(!output.status.success(), "{options:?}: {output:?}");
        assert_eq!(files(directory.path()), ["input.gin"]);
    }
}

#[test]
fn reporting_options_work_with_the_default_check_action() {
    let (_directory, path) = fixture(VALID);
    for options in [
        &["--message-format", "json"][..],
        &["--max-errors", "1"][..],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
            .arg(&path)
            .args(options)
            .env_remove("GIN_PROFILE_JSON")
            .output()
            .unwrap();
        assert!(output.status.success(), "{options:?}: {output:?}");
    }
}

#[test]
fn a_directory_without_a_manifest_is_not_a_package_and_is_not_discovered() {
    let (directory, _path) = fixture(VALID);
    let before = files(directory.path());
    let output = command(directory.path()).output().unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let messages = messages(&output);
    assert_eq!(finished(&messages)["success"], false);
    assert_eq!(files(directory.path()), before);
}

#[test]
fn programmatic_entry_points_check_without_artifacts() {
    let (directory, path) = fixture(VALID);
    for entry in 0..3 {
        let mut args = Args {
            input: path.clone(),
            emit: Emit::Check,
            message_format: MessageFormat::Json,
            ..Default::default()
        };
        let result = match entry {
            0 => GinCompiler::compile(&mut args),
            1 => GinCompiler::compile_cli(&mut args),
            2 => GinCompiler::check(&mut args, CheckOptions::default()),
            _ => unreachable!(),
        };
        assert!(matches!(result, CompileResult::Success { output: None }));
        assert_eq!(files(directory.path()), ["input.gin"]);

        args.emit = Emit::Obj;
        let result = GinCompiler::check(&mut args, CheckOptions::default());
        assert!(matches!(result, CompileResult::Success { output: None }));
        assert_eq!(files(directory.path()), ["input.gin"]);
    }
}

const MANIFEST: &str = "#settings\nmodule: \"app\"\nversion: 0.1.0\ntarget: \"library\"\n";

fn package(files: &[(&str, &str)]) -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("mod.flask"), MANIFEST).unwrap();
    for (path, text) in files {
        let path = directory.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    directory
}

#[test]
fn a_package_directory_checks_across_its_folder_modules() {
    let directory = package(&[
        (
            "main.gin",
            "use app.util five\nagain() in 0 to 16: return five()\n",
        ),
        ("util/five.gin", "five() in 0 to 16: return 5\n"),
    ]);
    let before = files(directory.path());
    let output = command(directory.path()).output().unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(finished(&messages(&output))["success"], true);
    assert_eq!(files(directory.path()), before);
}

#[test]
fn a_package_failure_is_located_in_the_file_that_caused_it() {
    let directory = package(&[
        ("main.gin", "use app.util missing\n"),
        ("util/five.gin", "five() in 0 to 16: return 5\n"),
    ]);
    let output = command(directory.path()).output().unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let messages = messages(&output);
    let found = diagnostic(&messages, "source-check-unknown-name");
    assert!(found.to_string().contains("main.gin"), "{found}");
    assert_eq!(finished(&messages)["success"], false);
}

#[test]
fn package_syntax_errors_name_their_file_and_cycles_are_reported() {
    let broken = package(&[("main.gin", "bad(\n")]);
    let output = command(broken.path()).output().unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("main.gin"),
        "{output:?}"
    );
    let cyclic = package(&[
        ("main.gin", "use app.a one\n"),
        ("a/a.gin", "use app.a one\n"),
    ]);
    let output = command(cyclic.path()).output().unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("import cycle"),
        "{output:?}"
    );
}

const REDUNDANT: &str = "#unrestricted\nByte is in 0 to 255\nByte has\n    finish(self): return\n";

#[test]
fn a_redundant_terminal_is_a_located_warning_that_does_not_fail_the_check() {
    let (directory, path) = fixture(REDUNDANT);
    let output = command(&path)
        .current_dir(directory.path())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let messages = messages(&output);
    let warning = diagnostic(&messages, "source-check-redundant-terminal");
    assert_eq!(warning["severity"], "warn", "{warning}");
    assert!(warning["message"].as_str().unwrap().contains("`finish`"));
    let span = &warning["range"];
    let start = usize::try_from(span["byte_start"].as_u64().unwrap()).unwrap();
    assert_eq!(&REDUNDANT[start..start + 4], "fini");
    let summary = finished(&messages);
    assert_eq!(summary["success"], true);
    assert_eq!(summary["warnings"], 1);
    assert_eq!(summary["errors"], 0);
}

#[test]
fn a_redundant_terminal_in_a_package_module_names_its_file() {
    let directory = package(&[
        ("main.gin", "use app.util Byte\n"),
        ("util/byte.gin", REDUNDANT),
    ]);
    let output = command(directory.path()).output().unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let messages = messages(&output);
    let warning = diagnostic(&messages, "source-check-redundant-terminal");
    assert!(warning.to_string().contains("byte.gin"), "{warning}");
    assert_eq!(finished(&messages)["warnings"], 1);
}

#[test]
fn a_failure_message_names_the_culprit_when_the_checker_knows_it() {
    let text = "#unrestricted\nBox(element) has item element\nRes has v in 0 to 9\nuse_it(b Box(Res)): return\n";
    let (directory, path) = fixture(text);
    let output = command(&path)
        .current_dir(directory.path())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let messages = messages(&output);
    let failure = diagnostic(&messages, "source-check-unrestricted-argument");
    let message = failure["message"].as_str().unwrap();
    assert!(
        message.contains("`Res`") && message.contains("`Box`"),
        "{message}"
    );
}

#[test]
fn unreachable_code_is_a_located_warning_that_does_not_fail_the_check() {
    let text = "f(x in 0 to 9) in 0 to 9:\n  when x < 0 then 1 else x\n";
    let (directory, path) = fixture(text);
    let output = command(&path)
        .current_dir(directory.path())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let messages = messages(&output);
    let warning = diagnostic(&messages, "source-check-unreachable-code");
    assert_eq!(warning["severity"], "warn", "{warning}");
    let start = usize::try_from(warning["range"]["byte_start"].as_u64().unwrap()).unwrap();
    assert_eq!(&text[start..start + 1], "1");
    assert_eq!(finished(&messages)["warnings"], 1);
}

#[test]
fn an_unchecked_cast_is_located_at_the_operation_and_accepted_by_the_marker() {
    let prelude = "#unrestricted\nByte is in 0 to 255\n#unrestricted\nAddress is in 0 to 65535\n";
    let missing = format!("{prelude}raw(address Address) @Byte: return address as @Byte\n");
    let (_directory, path) = fixture(&missing);
    let output = command(&path).output().unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let reported = messages(&output);
    let failure = diagnostic(&reported, "source-check-missing-acceptance");
    let start = usize::try_from(failure["range"]["byte_start"].as_u64().unwrap()).unwrap();
    let end = usize::try_from(failure["range"]["byte_end"].as_u64().unwrap()).unwrap();
    assert_eq!(&missing[start..end], "address as @Byte");
    assert!(
        failure["message"].as_str().unwrap().contains("#unchecked("),
        "{failure}"
    );

    let accepted =
        format!("{prelude}raw(address Address) @Byte: return #unchecked(address as @Byte)\n");
    let (_directory, path) = fixture(&accepted);
    let output = command(&path).output().unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");

    // A marker on a checked cast is its own error.
    let stale =
        format!("{prelude}narrow(address in 0 to 100) Byte: return #unchecked(address as Byte)\n");
    let (_directory, path) = fixture(&stale);
    let output = command(&path).output().unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    diagnostic(&messages(&output), "source-check-unneeded-acceptance");
}

#[test]
fn warnings_of_the_package_itself_are_always_shown() {
    let (_directory, path) =
        fixture("f(a in 0 to 9) in 0 to 9:\n    when a < 5 then return 1\n    return #todo\n");
    let output = command(&path).output().unwrap();
    let messages = messages(&output);
    assert_eq!(finished(&messages)["warnings"], 1, "{messages:?}");
    assert_eq!(finished(&messages)["hidden_warnings"], 0);
    assert!(
        messages
            .iter()
            .any(|m| m["reason"] == "diagnostic" && m["dependency"] == false)
    );
}

#[test]
fn errors_of_a_dependency_are_never_hidden() {
    let workspace = tempfile::tempdir().unwrap();
    let lib = workspace.path().join("lib");
    let app = workspace.path().join("app");
    std::fs::create_dir_all(&lib).unwrap();
    std::fs::create_dir_all(&app).unwrap();
    std::fs::write(
        lib.join("mod.flask"),
        "#settings\nmodule: \"lib\"\nversion: 0.1.0\ntarget: \"library\"\n",
    )
    .unwrap();
    std::fs::write(lib.join("util.gin"), "bad() in 0 to 1: return 5\n").unwrap();
    std::fs::write(app.join("mod.flask"), "#settings\nmodule: \"app\"\nversion: 0.1.0\ntarget: \"library\"\n\n#dependencies\nlib: \"../lib\"\n").unwrap();
    std::fs::write(
        app.join("main.gin"),
        "use lib bad\nagain() in 0 to 1: return 1\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "check", "--message-format=json"])
        .arg(&app)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let messages = messages(&output);
    assert_eq!(
        diagnostic(&messages, "source-check-type")["severity"],
        "flaw"
    );
    assert_eq!(
        diagnostic(&messages, "source-check-type")["dependency"],
        true
    );
    std::fs::write(lib.join("util.gin"), "bad(\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "check", "--message-format=json"])
        .arg(&app)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let records = self::messages(&output);
    let parser_failure = records
        .iter()
        .find(|record| record["reason"] == "diagnostic")
        .unwrap();
    assert!(
        parser_failure["code"]
            .as_str()
            .unwrap()
            .starts_with("parse-")
    );
    assert_eq!(parser_failure["dependency"], true);
}
