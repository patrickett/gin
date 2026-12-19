#![cfg(unix)]

#[path = "support/package.rs"]
mod support;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

fn write_package(root: &Path, modules: usize, functions_per_module: usize) {
    assert!(modules > 0);
    assert!(functions_per_module > 0);
    std::fs::write(root.join("mod.flask"), support::manifest("app")).unwrap();
    support::link_libraries(root);
    let mut imports = String::new();
    let mut expression = "23".to_owned();
    for index in 1..modules {
        let name = format!("m{index}");
        std::fs::create_dir(root.join(&name)).unwrap();
        let mut functions = format!("{name}(value in 0 to 255) in 0 to 255: return value\n");
        for function in 1..functions_per_module {
            functions.push_str(&format!(
                "{name}extra{function}(value in 0 to 255) in 0 to 255: value\n"
            ));
        }
        std::fs::write(root.join(&name).join("main.gin"), functions).unwrap();
        imports.push_str(&format!("app.{name} use {name}\n"));
        expression = format!("{name}({expression})");
    }
    std::fs::write(
        root.join("main.gin"),
        support::exiting(
            "app",
            &format!("{imports}#entry\nmain() in 0 to 255: return {expression}\n"),
        ),
    )
    .unwrap();
}

#[test]
fn modules_share_bounded_translator_batches() {
    let found = Command::new("sh")
        .args(["-c", "command -v mlir-translate"])
        .output()
        .unwrap();
    assert!(found.status.success(), "{found:?}");
    let translator = String::from_utf8(found.stdout).unwrap();
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    write_package(root, 50, 1);
    let bin = root.join("bin");
    std::fs::create_dir(&bin).unwrap();
    let wrapper = bin.join("mlir-translate");
    std::fs::write(
        &wrapper,
        "#!/bin/sh\nprintf '%s\\n' \"$1\" >> \"$GIN_TOOL_LOG\"\n\
         exec \"$GIN_REAL_TRANSLATOR\" \"$@\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = std::env::join_paths(
        std::iter::once(bin).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let log = root.join("translator.log");
    let executable = root.join("program");
    let compilation = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .env("PATH", path)
        .env("GIN_TOOL_LOG", &log)
        .env("GIN_REAL_TRANSLATOR", translator.trim())
        .args(["--emit", "exe", "--quiet", "--output"])
        .arg(&executable)
        .arg(root)
        .output()
        .unwrap();
    assert!(compilation.status.success(), "{compilation:?}");
    assert_eq!(Command::new(executable).status().unwrap().code(), Some(23));
    let calls = std::fs::read_to_string(log).unwrap();
    assert_eq!(calls.lines().filter(|line| *line == "--help").count(), 1);
    assert_eq!(
        calls
            .lines()
            .filter(|line| *line == "--mlir-to-llvmir")
            .count(),
        2
    );
}

#[test]
#[ignore = "native build timing benchmark"]
fn native_build_phase_timings() {
    for (modules, functions) in [(1, 1), (10, 1), (50, 1), (9, 500)] {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        write_package(root, modules, functions);
        let executable = root.join("program");
        let report = root.join("timings.json");
        let mut phases = std::collections::BTreeMap::<String, Vec<f64>>::new();
        for iteration in 0..6 {
            let compilation = Command::new(env!("CARGO_BIN_EXE_ginc"))
                .env_remove("GIN_PROFILE_JSON")
                .env_remove("GINC_FAST_LLVM")
                .args(["--emit", "exe", "--profile", "debug", "--no-cache"])
                .arg("--timings-json")
                .arg(&report)
                .arg("--output")
                .arg(&executable)
                .arg(root)
                .output()
                .unwrap();
            assert!(compilation.status.success(), "{compilation:?}");
            assert_eq!(Command::new(&executable).status().unwrap().code(), Some(23));
            let report: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&report).unwrap()).unwrap();
            if iteration > 0 {
                for phase in report["phases"].as_array().unwrap() {
                    phases
                        .entry(phase["name"].as_str().unwrap().to_owned())
                        .or_default()
                        .push(phase["seconds"].as_f64().unwrap() * 1000.0);
                }
                phases
                    .entry("total".to_owned())
                    .or_default()
                    .push(report["total_seconds"].as_f64().unwrap() * 1000.0);
            }
        }
        for (phase, mut samples) in phases {
            samples.sort_by(f64::total_cmp);
            println!(
                "modules={modules} functions_per_library={functions} phase={phase} ms \
                 min={:.3} median={:.3} max={:.3}",
                samples[0], samples[2], samples[4]
            );
        }
    }
}
