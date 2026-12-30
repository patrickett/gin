//! A failure is a value: a `when` passes the smaller union it was given on as a case of a wider
//! one, and what only runs while compiling is left out of the program.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[path = "support/package.rs"]
mod package;

use std::process::Command;

use package::{link_libraries, manifest};

/// What `source` exits with, built for debugging and for release.
fn exits(source: &str) -> i32 {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    link_libraries(root);
    std::fs::write(root.join("mod.flask"), manifest("program")).unwrap();
    std::fs::write(root.join("main.gin"), source).unwrap();
    let [debug, release] = ["debug", "release"].map(|profile| {
        let program = root.join(profile);
        let built = Command::new(env!("CARGO_BIN_EXE_ginc"))
            .args(["--profile", profile, "--emit", "exe", "--output"])
            .arg(&program)
            .arg(root)
            .output()
            .unwrap();
        let messages = String::from_utf8_lossy(&built.stderr);
        assert!(built.status.success(), "{source}\n{messages}");
        Command::new(&program).status().unwrap().code().unwrap()
    });
    assert_eq!(debug, release, "{source}");
    debug
}

const TYPES: &str = "\
core.os.arm64 use Word
core.os.darwin use Process

#unrestricted
Slot is in 0 to 16

#unrestricted
Fault is .Busy or .Changed(Slot)

#unrestricted
Good has
    n Word
";

#[test]
fn a_case_passes_a_union_on_in_a_wider_one() {
    for (state, answer) in [
        ("State.Fine", 7),
        ("State.Bad(Fault.Busy)", 50),
        ("State.Bad(Fault.Changed(9 as Slot))", 69),
    ] {
        let source = format!(
            "{TYPES}
State is .Fine or .Bad(Fault)

state(n Word) State: when n = 1 then {state} else State.Bad(Fault.Changed(1 as Slot))

run(n Word) Good or Fault:
    now: state(n)
    when now is
        .Bad(first) then first
        .Fine then Good(n: 7)

#entry
start(process Process):
    got: when run(process.count) is
        Good(n) then n
        .Busy then 50
        .Changed(slot) then slot + 60
    process.exit(got)
"
        );
        assert_eq!(exits(&source), answer, "{state}");
    }
}

/// `picked` is worked out while compiling, where a named number is an index as it is when the
/// program runs, and no code is made for `pick`, whose result no register holds.
#[test]
fn a_constant_is_worked_out_through_an_index_of_a_named_number() {
    let source = format!(
        "{TYPES}
Row has
    list [Slot; 4]

pick(slots ref [Slot; 4]) Row or Fault:
    list: [0 as Slot; 4]
    for i in 0 to 3 do
        at in 0 to 3: slots.[i] % 4
        list.[at] :: slots.[slots.[i] % 4]
    when list.[0] = 3 return Row(list: list)
    Fault.Busy

picked := pick([3 as Slot, 2 as Slot, 1 as Slot, 0 as Slot])

sum(row Row) in 0 to 80:
    row is Row(list)
    list.[0] + list.[1] * 4

#entry
start(process Process): process.exit(sum(picked))
"
    );
    assert_eq!(exits(&source), 3 + 2 * 4);
}
