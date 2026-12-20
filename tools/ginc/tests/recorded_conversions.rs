//! Shapes the recorder reproduces so that a program lowers as the checker proved it: a
//! membership test whose upper bound the operand's interval already meets (a domain wider than
//! the machine word), an `#unrestricted` domain read as the number a result `in domain of D`
//! holds, a binding `in domain of D`, a domain's own method reading a value of the domain as a
//! number, a choice between a domain value and a number, a choice between members of a sum whose
//! arms change a local, and a `mut` call on a `:` record local given an owned parameter. Each is built and run natively, with a
//! case on either side of its choice.
#[path = "support/package.rs"]
mod support;
use std::path::Path;
use std::process::Command;

fn package(main: &str) -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    support::write_program(directory.path(), "conversions", main);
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

/// What the program built from `main` exits with when its entry is given each of `inputs`.
fn run(main: &str, inputs: impl IntoIterator<Item = usize>) -> Vec<Option<i32>> {
    let (directory, built) = build(main);
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let program = Path::new(directory.path()).join("program");
    inputs
        .into_iter()
        .map(|input| support::status(&program, input))
        .collect()
}

/// `value is in domain of Size` over a signed word: the upper bound (2^64 - 1) is past every word, so
/// only the lower bound is compared.
const MEMBERSHIP: &str = "#unrestricted
Size is in 0 to 18446744073709551615

fits(value in -9223372036854775808 to 9223372036854775807) in 0 to 1:
    return when value is in domain of Size then 1 else 0

value(n in 0 to 9) in -9223372036854775808 to 9223372036854775807:
    when
        n = 0 then 5
        n = 1 then 9223372036854775807
        n = 2 then -1
        else -9223372036854775808

#entry
main(n in 0 to 9) in 0 to 1:
    return fits(value(n))
";

#[test]
fn a_membership_wider_than_the_word_compares_only_its_lower_bound() {
    // Negative control: below the lower bound is still outside.
    assert_eq!(run(MEMBERSHIP, 0..4), [Some(1), Some(1), Some(0), Some(0)]);
}

const OPEN_READ: &str = "#unrestricted
Code is in -100 to 100

#unrestricted
Holder has
    code Code

    read(self ref) in domain of Code:
        return self.code

#entry
main(n in 0 to 9) in 0 to 100:
    holder: Holder(code: n * 10 - 50)
    value in domain of Code: holder.read
    return when value < 0 then 0 else value
";

#[test]
fn an_open_domain_is_returned_as_the_number_a_result_in_it_holds() {
    // Negative control: a negative code takes the other arm.
    assert_eq!(run(OPEN_READ, [0, 5, 9]), [Some(0), Some(0), Some(40)]);
}

/// `x in domain of D: …` binds a number in `D`'s range, from a literal or from a `D` value.
const DOMAIN_OF: &str = "#unrestricted
Tiny is in 0 to 100

widen(t Tiny) in 0 to 200:
    x in domain of Tiny: 4
    y in domain of Tiny: t
    x + y

#entry
main(n in 0 to 9) in 0 to 200:
    return widen(n * 10)
";

#[test]
fn a_binding_in_the_domain_of_a_type_lowers_and_runs() {
    assert_eq!(run(DOMAIN_OF, [9, 0]), [Some(94), Some(4)]);
}

/// `x in domain of D: self` in a method of `D` itself.
const RECEIVER_DOMAIN: &str = "Grow has
    grown(self) in 0 to 20

#unrestricted
Small is in 0 to 9
Small has Grow
    grown(self) in 0 to 20:
        size in domain of Small: self
        size + 5

#entry
main(n in 0 to 9) in 0 to 20:
    s Small := n
    s.grown
";

#[test]
fn a_binding_in_the_domain_of_the_receiver_lowers_and_runs() {
    assert_eq!(run(RECEIVER_DOMAIN, [0, 9]), [Some(5), Some(14)]);
}

/// A domain's own method reads a value of the domain as its number however the number is
/// wanted: a binding in a written range, a binding in the domain of another parameter of the
/// domain's type, and an argument to a function that takes a number.
const RECEIVER_READS: &str = "plus(x in 0 to 9) in 0 to 20: x + 5

#unrestricted
Small is in 0 to 9
Small has
    ranged(self) in 0 to 20:
        size in 0 to 9: self
        size + 5
    other(self, given Small) in 0 to 20:
        size in domain of Small: given
        size + 5
    given(self) in 0 to 20:
        plus(self)

#entry
main(n in 0 to 9) in 0 to 99:
    s Small := n
    t Small := 9 - n
    s.ranged + t.other(s) + s.given
";

#[test]
fn a_domain_method_reads_a_value_of_its_domain_as_a_number() {
    assert_eq!(run(RECEIVER_READS, [0, 9]), [Some(15), Some(42)]);
}

/// A choice between a domain value and a number, used as a number: in a domain's own method,
/// bound in a range, bound with nothing written, and as an operand.
const CHOICE_READ: &str = "#unrestricted
Small is in 0 to 9
Small has
    ranged(self, k in 0 to 1) in 0 to 9:
        size in 0 to 9: when k = 0 then self else 3
        size
    bare(self, k in 0 to 1) in 0 to 9:
        size := when k = 0 then self else 3
        size

operand(s Small, k in 0 to 1) in 0 to 20:
    (when k = 0 then s else 3) + 5

#entry
main(n in 0 to 9) in 0 to 99:
    s Small := n
    k := n % 2
    s.ranged(k) + s.bare(k) * 2 + operand(s, k) * 3
";

#[test]
fn a_choice_between_a_domain_value_and_a_number_is_read_as_a_number() {
    let expected = |n: i32| {
        let chosen = if n % 2 == 0 { n } else { 3 };
        chosen * 3 + (chosen + 5) * 3
    };
    assert_eq!(
        run(CHOICE_READ, [0, 4, 9]),
        [Some(expected(0)), Some(expected(4)), Some(expected(9))]
    );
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
main(n in 0 to 9) in 0 to 64:
    return zeros(n * 16 + 16)
";

#[test]
fn a_domain_named_only_in_a_body_lowers_and_runs() {
    let zeros: Vec<Option<i32>> = (0..10)
        .map(|n: u32| Some((n * 16 + 16).trailing_zeros() as i32))
        .collect();
    assert_eq!(run(BODY_ONLY, 0..10), zeros);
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
main(n in 0 to 9) in 0 to 9:
    return counted(n % 4)
";

#[test]
fn a_record_named_only_in_a_body_lowers_and_runs() {
    let counts: Vec<Option<i32>> = (0..10).map(|n| Some(n % 4 + 2)).collect();
    assert_eq!(run(BODY_ONLY_RECORD, 0..10), counts);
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
main(n in 0 to 9) in 0 to 200:
    box: Box(counter: Counter(count: 3))
    first: box.step(n - 5)
    return score(first)
";

#[test]
fn a_choice_between_members_changes_a_local_in_its_arms() {
    // Negative control: the arm that changes nothing.
    assert_eq!(
        run(CHANGED_ARMS, [6, 7, 4, 0]),
        [Some(4), Some(14), Some(150), Some(150)]
    );
}

const OWNED_MUT: &str = "#unrestricted
Pen has
    column in 0 to 50

    right(self mut):
        self.column :: when self.column < 50 then self.column + 1 else self.column
        return

    finish(given Pen) in 0 to 50:
        pen: given
        pen.right
        pen.right
        return pen.column

#entry
main(n in 0 to 9) in 0 to 50:
    return Pen.finish(Pen(column: n * 5 + 5))
";

#[test]
fn a_mut_call_rebinds_a_record_local_given_an_owned_parameter() {
    // Negative control: at the edge the method leaves the column alone.
    assert_eq!(run(OWNED_MUT, [0, 8, 9]), [Some(7), Some(47), Some(50)]);
}
