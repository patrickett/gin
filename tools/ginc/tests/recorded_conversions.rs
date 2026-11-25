//! Shapes the recorder reproduces so that a program lowers as the checker proved it: a
//! membership test whose upper bound the operand's interval already meets (a domain wider than
//! the machine word), an `#unrestricted` domain read as the number a result `in domain of D`
//! holds, a binding `in domain of D`, a choice between members of a sum whose arms change a
//! local, and a `mut` call on an owned record parameter. Each is built and run natively, with a
//! case on either side of its choice.
use std::path::Path;
use std::process::Command;

fn package(main: &str) -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(
        directory.path().join("mod.flask"),
        "#settings\nmodule: \"conversions\"\nversion: 0.1.0\n",
    )
    .unwrap();
    std::fs::write(directory.path().join("main.gin"), main).unwrap();
    directory
}

fn build(main: &str) -> (tempfile::TempDir, std::process::Output) {
    let directory = package(main);
    let program = directory.path().join("program");
    let built = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "exe", "--output"])
        .arg(&program)
        .arg(directory.path())
        .output()
        .unwrap();
    (directory, built)
}

fn run(main: &str) -> Option<i32> {
    let (directory, built) = build(main);
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    Command::new(Path::new(directory.path()).join("program"))
        .status()
        .unwrap()
        .code()
}

/// `value is in domain of Size` over a signed word: the upper bound (2^64 - 1) is past every word, so
/// only the lower bound is compared.
fn membership(argument: &str) -> String {
    format!(
        "#unrestricted
Size is in 0 to 18446744073709551615

fits(value in -9223372036854775808 to 9223372036854775807) in 0 to 1:
    return when value is in domain of Size then 1 else 0

#entry
main in 0 to 1:
    return fits({argument})
"
    )
}

#[test]
fn a_membership_wider_than_the_word_compares_only_its_lower_bound() {
    assert_eq!(run(&membership("5")), Some(1));
    assert_eq!(run(&membership("9223372036854775807")), Some(1));
    // Negative control: below the lower bound is still outside.
    assert_eq!(run(&membership("-1")), Some(0));
}

const OPEN_READ: &str = "#unrestricted
Code is in -100 to 100

#unrestricted
Holder has
    code Code

    read(self ref) in domain of Code:
        return self.code

#entry
main in 0 to 100:
    holder: Holder(code: 42)
    value in domain of Code: holder.read
    return when value < 0 then 0 else value
";

#[test]
fn an_open_domain_is_returned_as_the_number_a_result_in_it_holds() {
    assert_eq!(run(OPEN_READ), Some(42));
    // Negative control: a negative code takes the other arm.
    assert_eq!(run(&OPEN_READ.replace("code: 42", "code: -7")), Some(0));
}

/// `x in domain of D: …` binds a number in `D`'s range, from a literal or from a `D` value.
const DOMAIN_OF: &str = "#unrestricted
Tiny is in 0 to 100

widen(t Tiny) in 0 to 200:
    x in domain of Tiny: 4
    y in domain of Tiny: t
    x + y

#entry
main in 0 to 200:
    return widen(90)
";

#[test]
fn a_binding_in_the_domain_of_a_type_lowers_and_runs() {
    assert_eq!(run(DOMAIN_OF), Some(94));
    // Negative control: a different value gives a different sum.
    assert_eq!(run(&DOMAIN_OF.replace("widen(90)", "widen(1)")), Some(5));
}

/// A domain named only inside a body, never in a signature, still lowers: here a loop carries
/// two wrapping `Word`s and counts the trailing zeros of `n`.
const BODY_ONLY: &str = "#unrestricted
#wrap
Word is in 0 to 18446744073709551615

zeros(n in 1 to 255) in 0 to 64:
    v Word: n
    i Word: 64
    while v > 0 do
        v :: v << 1
        i :: i - 1
    count in domain of Word: i
    when count > 64 then 64 else count

#entry
main in 0 to 64:
    return zeros(N)
";

#[test]
fn a_domain_named_only_in_a_body_lowers_and_runs() {
    for (n, zeros) in [(1, 0), (8, 3), (96, 5), (128, 7)] {
        let source = BODY_ONLY.replace("zeros(N)", &format!("zeros({n})"));
        assert_eq!(run(&source), Some(zeros), "zeros({n})");
    }
}

/// A record named only inside a body, changed in a loop.
const BODY_ONLY_RECORD: &str = "#unrestricted
Tally has
    count in 0 to 9

counted(n in 0 to 3) in 0 to 9:
    tally: Tally(count: 1)
    for i in 0 to n do
        tally.count :: tally.count + 1
    tally.count

#entry
main in 0 to 9:
    return counted(N)
";

#[test]
fn a_record_named_only_in_a_body_lowers_and_runs() {
    for n in 0..=3 {
        let source = BODY_ONLY_RECORD.replace("counted(N)", &format!("counted({n})"));
        assert_eq!(run(&source), Some(n + 2), "counted({n})");
    }
}

const CHANGED_ARMS: &str = "#unrestricted
Counter has
    count in 0 to 100

    bump(self mut) in 0 to 100:
        self.count :: when self.count < 100 then self.count + 1 else self.count
        return self.count

#unrestricted
Count is in 0 to 110

#unrestricted
Outcome is .Counted(Count) or .Refused

#unrestricted
Box has
    counter Counter

    step(self mut, code in -5 to 5) Outcome:
        return when code < 0 then .Refused else (when code = 1 then .Counted(self.counter.bump) else .Counted(self.counter.bump + 10))

score(outcome Outcome) in 0 to 200: return when outcome is
    .Counted(count) then count
    .Refused then 150

#entry
main in 0 to 200:
    box: Box(counter: Counter(count: 3))
    first: box.step(CODE)
    return score(first)
";

#[test]
fn a_choice_between_members_changes_a_local_in_its_arms() {
    assert_eq!(run(&CHANGED_ARMS.replace("CODE", "1")), Some(4));
    assert_eq!(run(&CHANGED_ARMS.replace("CODE", "2")), Some(14));
    // Negative control: the arm that changes nothing.
    assert_eq!(run(&CHANGED_ARMS.replace("CODE", "-1")), Some(150));
}

const OWNED_MUT: &str = "#unrestricted
Pen has
    column in 0 to 50

    right(self mut):
        self.column :: when self.column < 50 then self.column + 1 else self.column
        return

    finish(pen Pen) in 0 to 50:
        pen.right
        pen.right
        return pen.column

#entry
main in 0 to 50:
    return Pen.finish(Pen(column: START))
";

#[test]
fn a_mut_call_rebinds_an_owned_record_parameter() {
    assert_eq!(run(&OWNED_MUT.replace("START", "3")), Some(5));
    // Negative control: at the edge the method leaves the column alone.
    assert_eq!(run(&OWNED_MUT.replace("START", "50")), Some(50));
}
