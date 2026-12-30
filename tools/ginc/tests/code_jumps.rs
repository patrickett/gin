//! Jumps in a routine go to labels, which are linear values: each is come to once, by code whose
//! registers hold what the label says.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]
use std::path::Path;
use std::process::{Command, Output};

fn compile(root: &Path, main: &str) -> Output {
    let core = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../core");
    std::os::unix::fs::symlink(core.canonicalize().unwrap(), root.join("core")).unwrap();
    std::fs::write(root.join("main.gin"), main).unwrap();
    std::fs::write(
        root.join("mod.flask"),
        "#settings\nmodule: \"app\"\nversion: 0.1.0\ntarget: \"aarch64-apple-darwin\"\n\n#dependencies\ncore: \"./core\"\n",
    )
    .unwrap();
    Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "exe", "--output"])
        .arg(root.join("program"))
        .arg(root)
        .env_remove("GINC_FAST_LLVM")
        .output()
        .unwrap()
}

/// A program that exits with what a routine of two numbers, whose steps are `steps`, makes of
/// `given`.
fn program(steps: &str, given: &str) -> String {
    format!(
        "\
core.os.arm64 use Word
core.os.darwin use Process
core.os.macho use Ahead, EntryTwo, Fault, One, Routine, Two, add, arrive_one, arrive_two, assemble_two, begin_two, copy, discard, jump_one, jump_two, load, loop_one, loop_three, loop_two, repeat_one, repeat_three, repeat_two, return_to_caller, subtract, test_different, test_equal, test_less, test_not_less

steps() Routine(Two) or Fault:
    entry: begin_two()
    entry is EntryTwo(code, first, second){steps}

routine := steps()

f: assemble_two('app.f', routine)

#entry
start(process Process): process.exit(f({given}))
"
    )
}

fn gives(steps: &str, answers: &[(&str, i32)]) {
    for (given, answer) in answers {
        let directory = tempfile::tempdir().unwrap();
        let output = compile(directory.path(), &program(steps, given));
        assert!(output.status.success(), "{steps}\n{output:?}");
        let status = Command::new(directory.path().join("program"))
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(*answer), "{given}\n{steps}");
    }
}

/// `steps` with `from` turned to `to` is refused for `reason`: an error code or, when the code is
/// worked out, the fault it is instead of a routine.
fn refused(steps: &str, from: &str, to: &str, reason: &str) {
    let changed = steps.replacen(from, to, 1);
    assert_ne!(changed, steps, "{from}");
    let directory = tempfile::tempdir().unwrap();
    let output = compile(directory.path(), &program(&changed, "6, 7"));
    assert!(!output.status.success(), "{changed}");
    let messages = String::from_utf8_lossy(&output.stderr);
    assert!(messages.contains(reason), "{reason}\n{changed}\n{messages}");
}

/// The lesser of two numbers.
const LEAST: &str = "
    test: test_less(code, first, second)
    label: jump_one(code, test, first)
    discard(code, first)
    arrive_one(code, label, second)
    return_to_caller(code, second)";

/// `first * second`, by adding.
const TIMES: &str = "
    one: load(code, 1)
    zero: load(code, 0)
    total: load(code, 0)
    none: test_equal(code, first, zero)
    skip: jump_one(code, none, total)
    label: loop_two(code, first, total)
    total :: add(code, total, second)
    first :: subtract(code, first, one)
    test: test_different(code, first, zero)
    repeat_two(code, label, test, first, total)
    discard(code, first)
    arrive_one(code, skip, total)
    discard(code, one)
    discard(code, zero)
    discard(code, second)
    return_to_caller(code, total)";

/// The greatest common divisor, by subtracting: each time around, a jump past trading the two.
const DIVISOR: &str = "
    zero: load(code, 0)
    label: loop_two(code, first, second)
    order: test_not_less(code, first, second)
    skip: jump_two(code, order, first, second)
    arrive_two(code, skip, second, first)
    second :: subtract(code, second, first)
    test: test_different(code, second, zero)
    repeat_two(code, label, test, second, first)
    discard(code, second)
    discard(code, zero)
    return_to_caller(code, first)";

#[test]
fn a_jump_ahead_brings_a_number_to_its_label() {
    gives(
        LEAST,
        &[("3, 5", 3), ("5, 3", 3), ("18446744073709551615, 5", 5)],
    );
}

#[test]
fn a_loop_goes_around_while_its_test_holds() {
    gives(TIMES, &[("6, 7", 42), ("1, 9", 9), ("0, 9", 0)]);
}

#[test]
fn a_label_inside_a_loop_is_come_to_each_time_around() {
    gives(DIVISOR, &[("84, 36", 12), ("36, 84", 12), ("7, 5", 1)]);
}

/// Numbers that trade registers going around pass through a free one.
#[test]
fn numbers_trade_registers_going_around() {
    let trade = "
    one: load(code, 1)
    zero: load(code, 0)
    turns: load(code, 4)
    label: loop_three(code, turns, first, second)
    turns :: subtract(code, turns, one)
    test: test_different(code, turns, zero)
    repeat_three(code, label, test, turns, second, first)
    discard(code, turns)
    discard(code, first)
    discard(code, one)
    discard(code, zero)
    return_to_caller(code, second)";
    gives(trade, &[("3, 5", 3)]);
    gives(
        &trade.replace("load(code, 4)", "load(code, 3)"),
        &[("3, 5", 5)],
    );
}

#[test]
fn a_label_is_come_to_once_with_what_it_says() {
    for (steps, from, to, reason) in [
        (
            LEAST,
            "    arrive_one(code, label, second)\n",
            "",
            "source-check-unconsumed",
        ),
        (
            LEAST,
            "    return_to_caller(code, second)",
            "    arrive_one(code, label, second)\n    return_to_caller(code, second)",
            "source-check-use-after-move",
        ),
        (
            LEAST,
            "label: jump_one(",
            "label Ahead(Two): jump_one(",
            "source-check-type",
        ),
        (
            LEAST,
            "    label: jump_one(code, test, first)\n    discard(code, first)\n    arrive_one(code, label, second)",
            "    discard(code, first)",
            "source-check-unconsumed",
        ),
        (
            TIMES,
            "repeat_two(code, label, test, first, total)",
            "arrive_two(code, label, first, total)",
            "source-check-type",
        ),
    ] {
        refused(steps, from, to, reason);
    }
}

/// What a register holds at a label is found when the code is worked out.
#[test]
fn a_label_is_not_come_to_with_other_registers() {
    // Written only when the jump is not taken.
    let unset = LEAST.replace(
        "    return_to_caller(code, second)",
        "    discard(code, extra)\n    return_to_caller(code, second)",
    );
    let early = unset.replacen("    test:", "    extra: load(code, 9)\n    test:", 1);
    gives(&early, &[("3, 5", 3)]);
    refused(
        &unset,
        "    discard(code, first)",
        "    extra: load(code, 9)\n    discard(code, first)",
        "but this is `Fault.RegisterChanged(2)`",
    );
    // Needed the next time around.
    refused(
        TIMES,
        "    test: ",
        "    one :: add(code, one, zero)\n    test: ",
        "but this is `Fault.RegisterChanged(2)`",
    );
}

#[test]
fn flags_are_of_the_last_test_alone() {
    let two = "
    test: test_less(code, first, second)
    label: jump_one(code, test, first)
    arrive_one(code, label, first)
    other: test_less(code, first, second)
    past: jump_one(code, other, first)
    arrive_one(code, past, first)
    discard(code, second)
    return_to_caller(code, first)";
    gives(two, &[("3, 5", 3)]);
    let early = "    other: test_less(code, first, second)\n    label:";
    let steps = two.replacen("    other: test_less(code, first, second)\n", "", 1);
    refused(
        &steps,
        "    label:",
        early,
        "but this is `Fault.FlagsInUse`",
    );
}

#[test]
fn a_jump_brings_each_register_once() {
    let steps = "
    test: test_less(code, first, second)
    label: jump_two(code, test, first, second)
    arrive_two(code, label, second, first)
    first :: subtract(code, first, second)
    discard(code, second)
    return_to_caller(code, first)";
    gives(steps, &[("3, 5", 2), ("5, 3", 2)]);
    refused(
        steps,
        "test, first, second)",
        "test, first, first)",
        "but this is `Fault.RegisterBroughtTwice`",
    );
}

/// Both routines jump with their second instruction, but not from the same code.
#[test]
fn a_label_of_another_routine_is_refused() {
    let steps = "
    other: begin_two()
    other is EntryTwo(theirs: code, x: first, y: second)
    test: test_less(code, first, second)
    label: jump_one(code, test, first)
    their_test: test_equal(theirs, x, y)
    their_label: jump_one(theirs, their_test, x)
    arrive_one(code, label, first)
    arrive_one(theirs, their_label, x)
    discard(code, second)
    discard(theirs, y)
    made: return_to_caller(theirs, x)
    when made is Routine
        spare: unused(made)
    return_to_caller(code, first)

unused(routine Routine(Two)) in 0 to 1:
    other: assemble_two('app.unused', routine)
    0";
    refused(
        steps,
        "arrive_one(code, label, first)\n    arrive_one(theirs, their_label, x)",
        "arrive_one(code, their_label, first)\n    arrive_one(theirs, label, x)",
        "but this is `Fault.LabelOfAnotherRoutine`",
    );
    // Until its jump theirs is the same code, so its label is one of this routine too.
    let same = steps
        .replace("test_equal(theirs", "test_less(theirs")
        .replace(
            "made: return_to_caller(theirs, x)",
            "made: return_to_caller(code, first)",
        )
        .replace(
            "    return_to_caller(code, first)\n",
            "    return_to_caller(theirs, x)\n",
        );
    refused(
        &same,
        "arrive_one(theirs, their_label, x)",
        "arrive_one(code, their_label, first)",
        "but this is `Fault.JumpWithoutLabel`",
    );
}

#[test]
fn a_label_does_not_take_a_register_that_holds_another_number() {
    refused(
        LEAST,
        "    discard(code, first)
    arrive_one(code, label, second)",
        "    arrive_one(code, label, second)
    discard(code, first)",
        "but this is `Fault.RegisterTaken(0)`",
    );
}
