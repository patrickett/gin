//! `or` lists with `.Name` cases, flattened unions, widening and record members compute what
//! the source says for every input under `lli`, the input being the number of arguments so
//! nothing is known at compile time.
use std::io::Write;
use std::process::{Command, Stdio};

fn mlir(text: &str) -> String {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("input.gin");
    std::fs::write(&path, text).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .arg("--emit")
        .arg("mlir")
        .arg(&path)
        .output()
        .unwrap();
    assert!(output.status.success(), "{text}\n{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn pipe(program: &str, arguments: &[&str], input: &str) -> String {
    let mut child = Command::new(program)
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{program}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// Run the lowered `function` for each `n` in `0..=9` and compare with `expected`.
fn run_every_input(source: &str, function: &str, expected: impl Fn(i64) -> i64) {
    let text = mlir(source);
    let start = text.find("module {").unwrap();
    let end = text.rfind("\n}").unwrap() + 2;
    let wrapper = text[start..end].replacen(
        "module {",
        &format!("module {{\n  func.func @main(%argc: i32) -> i32 {{\n    %one = arith.constant 1 : i32\n    %count = arith.subi %argc, %one : i32\n    %n = arith.extsi %count : i32 to i64\n    %r = func.call @{function}(%n) : (i64) -> i64\n    %out = arith.trunci %r : i64 to i32\n    return %out : i32\n  }}"),
        1,
    );
    let lowered = pipe(
        "mlir-opt",
        &[
            "--convert-scf-to-cf",
            "--convert-arith-to-llvm",
            "--convert-cf-to-llvm",
            "--convert-func-to-llvm",
            "--reconcile-unrealized-casts",
        ],
        &wrapper,
    );
    let llvm = pipe("mlir-translate", &["--mlir-to-llvmir"], &lowered);
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("lowered.ll");
    std::fs::write(&file, llvm).unwrap();
    for n in 0..=9i64 {
        let status = Command::new("lli")
            .arg(&file)
            .args(vec!["x"; n as usize])
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(expected(n) as i32), "{function}({n})");
    }
}

const FAILURE: &str = "\
#unrestricted
Small is in 0 to 9

#unrestricted
Failure is .Overflow or .DivideByZero

#unrestricted
Grown is .Value(Small) or Failure

check(n Small) Failure: when n = 9 then .Overflow else .DivideByZero
";

#[test]
fn a_shared_add_default_checks_unsigned_and_signed_ranges() {
    let source = format!(
        "{}\
#unrestricted
Small is in 0 to 9
Small has Add
#unrestricted
Signed is in -9 to 9
Signed has Add

unsigned(n in 0 to 9) in 0 to 99:
    a Small: n
    b Small: 1
    when a + b is
        k in domain of Small then k
        .Overflow then 99

signed(n in 0 to 9) in -9 to 99:
    a Signed: 0 - n
    b Signed: -1
    when a + b is
        k in domain of Signed then 0 - k
        .Overflow then 99
",
        include_str!("../../../core/ops/arithmetic.gin")
    );
    for function in ["unsigned", "signed"] {
        run_every_input(&source, function, |n| if n == 9 { 99 } else { n + 1 });
    }
}

#[test]
fn composed_arithmetic_runs_all_five_operators_with_shared_failures() {
    for operator in ["+", "-", "*", "/", "%"] {
        let source = format!(
            "{}\
#unrestricted
Signed is in -5 to 5
Signed has Arithmetic

run(n in 0 to 9) in 0 to 99:
    a Signed: -5
    b Signed: n - 5
    when a {operator} b is
        k in domain of Signed then k + 5
        .Overflow then 98
{}",
            include_str!("../../../core/ops/arithmetic.gin"),
            if matches!(operator, "/" | "%") {
                "        .DivideByZero then 99\n"
            } else {
                ""
            },
        );
        run_every_input(&source, "run", |n| {
            let a = -5;
            let b = n - 5;
            if matches!(operator, "/" | "%") && b == 0 {
                return 99;
            }
            let result = match operator {
                "+" => a + b,
                "-" => a - b,
                "*" => a * b,
                "/" => a / b,
                "%" => a % b,
                _ => unreachable!(),
            };
            if (-5..=5).contains(&result) {
                result + 5
            } else {
                98
            }
        });
    }
}

#[test]
fn composed_arithmetic_preserves_full_width_division_and_multiplication() {
    let source = format!(
        "{}\
#unrestricted
Signed is in -9223372036854775808 to 9223372036854775807
Signed has Arithmetic
#unrestricted
Unsigned is in 0 to 18446744073709551615
Unsigned has Arithmetic

divide(n in 0 to 9) in 0 to 99:
    a Signed: -9223372036854775808
    b Signed: n - 1
    when a / b is
        k in domain of Signed then when k = -9223372036854775808 then 42 else 0
        .Overflow then 98
        .DivideByZero then 99

multiply(n in 0 to 9) in 0 to 99:
    a Unsigned: 18446744073709551615
    b Unsigned: n
    when a * b is
        k in domain of Unsigned then when k = 18446744073709551615 then 42 else 0
        .Overflow then 98
",
        include_str!("../../../core/ops/arithmetic.gin")
    );
    run_every_input(&source, "divide", |n| match n {
        0 => 98,
        1 => 99,
        2 => 42,
        _ => 0,
    });
    run_every_input(&source, "multiply", |n| match n {
        0 => 0,
        1 => 42,
        _ => 98,
    });
}

#[test]
fn a_flattened_union_is_built_widened_and_matched() {
    let source = format!(
        "{FAILURE}\
grow(n Small) Grown: when n > 6 then check(n) else .Value((n + 1) as Small)

run(n in 0 to 9) in 0 to 9:
    when grow(n) is
        .Value(v) then v
        .Overflow then 0
        .DivideByZero then 9
"
    );
    run_every_input(&source, "run", |n| match n {
        9 => 0,
        7 | 8 => 9,
        _ => n + 1,
    });
}

#[test]
fn a_result_list_holds_its_own_case_and_a_union() {
    let source = format!(
        "{FAILURE}\
grow(n Small) .Full(Small) or Failure: when n < 4 then .Full(n) else check(n)

run(n in 0 to 9) in 0 to 9:
    when grow(n) is
        .Full(v) then v
        .Overflow then 8
        .DivideByZero then 7
"
    );
    run_every_input(&source, "run", |n| match n {
        0..=3 => n,
        9 => 8,
        _ => 7,
    });
}

#[test]
fn cases_of_the_same_name_in_two_unions_stay_apart() {
    let source = "\
#unrestricted
Small is in 0 to 9

#unrestricted
A is .Value(Small) or .Empty

#unrestricted
B is .Value(Small) or .Empty or .Busy

a(n Small) A: when n = 0 then .Empty else .Value(n)
b(n Small) B: when n = 0 then .Empty else when n = 9 then .Busy else .Value(n)

first(n in 0 to 9) in 0 to 9:
    when a(n) is
        .Value(v) then v
        .Empty then 5

second(n in 0 to 9) in 0 to 9:
    when b(n) is
        .Value(v) then v
        .Empty then 6
        .Busy then 4
";
    run_every_input(source, "first", |n| if n == 0 { 5 } else { n });
    run_every_input(source, "second", |n| match n {
        0 => 6,
        9 => 4,
        _ => n,
    });
}

#[test]
fn a_record_member_is_returned_without_wrapping() {
    let source = "\
#unrestricted
Point has x in 0 to 9

#unrestricted
Shape is Point or .Empty

make(n in 0 to 9) Shape: when n = 0 then .Empty else Point(x: n)

run(n in 0 to 9) in 0 to 9:
    when make(n) is
        Point(x) then x
        .Empty then 7
";
    run_every_input(source, "run", |n| if n == 0 { 7 } else { n });
}

#[test]
fn a_generic_union_carries_its_type_argument() {
    let source = "\
#unrestricted
Failure is .Overflow or .DivideByZero

#unrestricted
Checked(x) is .Value(x) or .Failed(Failure)

#unrestricted
Small is in 0 to 9

grow(n Small) Checked(Small): when n = 9 then .Failed(.Overflow) else .Value((n + 1) as Small)

run(n in 0 to 9) in 0 to 9:
    when grow(n) is
        .Value(v) then v
        .Failed(_) then 0
";
    run_every_input(source, "run", |n| if n == 9 { 0 } else { n + 1 });
}

#[test]
fn a_provider_takes_its_traits_result_list() {
    let source = "\
#unrestricted
Failure is .Overflow or .DivideByZero

Grow has
    grow(self) .Value(Self) or .Failed(Failure)

#unrestricted
Small is in 0 to 9

Small has Grow
    grow(self):
        n in domain of Self: self
        when n = 9 then .Failed(.Overflow) else .Value((n + 1) as Self)

run(n in 0 to 9) in 0 to 9:
    s Small: n
    when s.grow() is
        .Value(v) then v
        .Failed(_) then 0
";
    run_every_input(source, "run", |n| if n == 9 { 0 } else { n + 1 });
}

const NUMBERS: &str = "\
#unrestricted
Small is in 0 to 9

#unrestricted
Mid is in 5 to 20

#unrestricted
Failure is .Overflow or .DivideByZero
";

#[test]
fn a_range_member_holds_a_number_put_in_without_wrapping() {
    let source = format!(
        "{NUMBERS}
#unrestricted
Grown is Small or Failure

grow(n Small) Grown: when n = 9 then .Overflow else (n + 1) as Small

run(n in 0 to 9) in 0 to 99:
    s Small: n
    when grow(s) is
        k in 0 to 9 then k
        .Overflow then 98
        .DivideByZero then 99
"
    );
    run_every_input(&source, "run", |n| if n == 9 { 98 } else { n + 1 });
}

#[test]
fn merged_ranges_hold_numbers_of_either() {
    let source = format!(
        "{NUMBERS}
#unrestricted
Wide is Small or Mid or .Empty

pick(n in 0 to 9) Wide: when n = 0 then .Empty else when n < 5 then n as Small else (n + 10) as Mid

run(n in 0 to 9) in 0 to 99:
    when pick(n) is
        k in 0 to 20 then k
        .Empty then 99
"
    );
    run_every_input(&source, "run", |n| match n {
        0 => 99,
        1..=4 => n,
        _ => n + 10,
    });
}

#[test]
fn a_result_list_holds_a_range() {
    let source = format!(
        "{NUMBERS}
parse(n in 0 to 9) Small or .Empty: when n = 0 then .Empty else n as Small

run(n in 0 to 9) in 0 to 99:
    when parse(n) is
        k in 0 to 9 then k
        .Empty then 99
"
    );
    run_every_input(&source, "run", |n| if n == 0 { 99 } else { n });
}

#[test]
fn a_union_holds_numbers_of_a_full_unsigned_word() {
    let source = "\
#unrestricted
Word is in 0 to 18446744073709551615

#unrestricted
Next is Word or .Overflow

next(w Word) Next:
    a in domain of Word: w
    sum: a + 1
    when sum is in domain of Word then sum as Word else .Overflow

run(n in 0 to 9) in 0 to 99:
    big in 0 to 18446744073709551615: 18446744073709551615 - n
    when next(big as Word) is
        k in 0 to 18446744073709551615 then when k = 18446744073709551615 then 1 else 2
        .Overflow then 0
";
    run_every_input(source, "run", |n| match n {
        0 => 0,
        1 => 1,
        _ => 2,
    });
}

#[test]
fn an_unnamed_range_in_a_result_holds_its_numbers() {
    let source = "\
parse(n in 0 to 9) .Empty or in 1 to 9: when n = 0 then .Empty else n

run(n in 0 to 9) in 0 to 99:
    when parse(n) is
        k in 1 to 9 then k
        .Empty then 99
";
    run_every_input(source, "run", |n| if n == 0 { 99 } else { n });
}

#[test]
fn in_arms_split_a_unions_numbers() {
    let source = "\
#unrestricted
Failure is .Overflow or .DivideByZero

#unrestricted
Grown is in 0 to 9 or Failure

grow(n in 0 to 9) Grown: when n = 9 then .Overflow else n + 0

run(n in 0 to 9) in 0 to 99:
    when grow(n) is
        k in 0 to 3 then k + 10
        k in 4 to 9 then k + 20
        .Overflow then 98
        .DivideByZero then 99
";
    run_every_input(source, "run", |n| match n {
        0..=3 => n + 10,
        9 => 98,
        _ => n + 20,
    });
}

#[test]
fn unions_holding_numbers_combine_and_widen() {
    let source = "\
#unrestricted
A is in 0 to 9 or .Empty

#unrestricted
B is in 5 to 20 or .Busy

#unrestricted
Both is A or B

a(n in 0 to 9) A: when n = 0 then .Empty else n + 0
b(n in 0 to 9) B: when n = 9 then .Busy else n + 10
pick(n in 0 to 9) Both: when n < 5 then a(n) else b(n)

run(n in 0 to 9) in 0 to 99:
    when pick(n) is
        k in 0 to 20 then k
        .Empty then 98
        .Busy then 99
";
    run_every_input(source, "run", |n| match n {
        0 => 98,
        1..=4 => n,
        9 => 99,
        _ => n + 10,
    });
}

#[test]
fn arms_name_members_by_their_type() {
    let source = "\
#unrestricted
Point has x in 0 to 9

#unrestricted
Failure is .Overflow or .DivideByZero

#unrestricted
Shape is Point or .Empty or Failure

make(n in 0 to 9) Shape: when n = 0 then .Empty else when n = 9 then .Overflow else when n = 8 then .DivideByZero else Point(x: n)

code(f Failure) in 0 to 99: when f is
    .Overflow then 97
    .DivideByZero then 96

run(n in 0 to 9) in 0 to 99:
    s Shape: make(n)
    when s is
        Point then s.x
        .Empty then 98
        Failure then code(s)
";
    run_every_input(source, "run", |n| match n {
        0 => 98,
        8 => 96,
        9 => 97,
        _ => n,
    });
}

#[test]
fn a_type_parameter_member_runs_with_a_record_and_a_union() {
    let source = "\
#unrestricted
Point has x in 0 to 9

#unrestricted
Failure is .Overflow or .DivideByZero

#unrestricted
Maybe(x) is x or .None

find(n in 0 to 9) Maybe(Point): when n = 0 then .None else Point(x: n)
fail(n in 0 to 9) Maybe(Failure): when n = 0 then .None else when n = 1 then .Overflow else .DivideByZero

first(n in 0 to 9) in 0 to 99:
    when find(n) is
        Point(x) then x
        .None then 99

second(n in 0 to 9) in 0 to 99:
    when fail(n) is
        .Overflow then 1
        .DivideByZero then 2
        .None then 99
";
    run_every_input(source, "first", |n| if n == 0 { 99 } else { n });
    run_every_input(source, "second", |n| match n {
        0 => 99,
        1 => 1,
        _ => 2,
    });
}

#[test]
fn a_union_with_a_gap_between_its_numbers_runs() {
    let source = "\
#unrestricted
Gappy is in 0 to 3 or in 10 to 12 or .Nothing

pick(n in 0 to 9) Gappy: when n < 4 then n else when n < 7 then n + 6 else .Nothing

run(n in 0 to 9) in 0 to 99:
    when pick(n) is
        k in 0 to 3 then k
        k in 10 to 12 then k + 50
        .Nothing then 99
";
    run_every_input(source, "run", |n| match n {
        0..=3 => n,
        4..=6 => n + 56,
        _ => 99,
    });
}

#[test]
fn a_generic_union_made_with_a_range_holds_its_numbers() {
    let source = "\
#unrestricted
Failure is .Overflow or .DivideByZero

#unrestricted
Checked(x) is x or Failure

#unrestricted
Small is in 0 to 9

grow(n Small) Checked(Small):
    a in domain of Small: n
    sum: a + 1
    when sum is in domain of Small then sum else .Overflow

run(n in 0 to 9) in 0 to 99:
    s Small: n
    when grow(s) is
        k in 0 to 4 then k
        k in 5 to 9 then k + 20
        .Overflow then 98
        .DivideByZero then 99
";
    run_every_input(source, "run", |n| match n {
        9 => 98,
        0..=3 => n + 1,
        _ => n + 21,
    });
}

#[test]
fn a_union_holding_its_own_case_and_its_arguments_tells_them_apart() {
    let source = "\
#unrestricted
Point has x in 0 to 9

#unrestricted
Maybe(x) is x or .None

inner(n in 0 to 9) Maybe(Point): when n = 0 then .None else Point(x: n)
outer(n in 0 to 9) Maybe(Maybe(Point)): when n = 9 then .None else when n = 8 then Maybe(Point).None else inner(n)

run(n in 0 to 9) in 0 to 99:
    when outer(n) is
        Point(x) then x
        Maybe(Point).None then 98
        .None then 99
";
    run_every_input(source, "run", |n| match n {
        9 => 99,
        0 | 8 => 98,
        _ => n,
    });
}

#[test]
fn a_member_beside_the_niche_keeps_its_data() {
    let source = "\
#unrestricted
Amount is in 0 to 40

#unrestricted
Shape is .Single(value Amount) or .Pair(first Amount, second Amount)

make(n in 0 to 9) Shape: when n < 4 then .Single(value: n + 30) else .Pair(first: n, second: n + 1)

run(n in 0 to 9) in 0 to 99:
    when make(n) is
        .Single(value) then value + 50
        .Pair(first, second) then first + second
";
    run_every_input(source, "run", |n| match n {
        0..=3 => n + 80,
        _ => 2 * n + 1,
    });
}

#[test]
fn several_members_beside_the_niche_keep_their_data() {
    let source = "\
#unrestricted
Amount is in 0 to 40

#unrestricted
Mixed is .Pair(first Amount, second Amount) or .Single(value Amount) or .Empty

make(n in 0 to 9) Mixed:
    when n = 0 then return .Empty
    when n < 4 then return .Single(value: n + 20)
    .Pair(first: n, second: n + 1)

run(n in 0 to 9) in 0 to 99:
    when make(n) is
        .Pair(first, second) then first + second
        .Single(value) then value
        .Empty then 99
";
    run_every_input(source, "run", |n| match n {
        0 => 99,
        1..=3 => n + 20,
        _ => 2 * n + 1,
    });
}

#[test]
fn a_union_with_data_beside_its_niche_widens() {
    let source = "\
#unrestricted
Amount is in 0 to 40

#unrestricted
Shape is .Single(value Amount) or .Pair(first Amount, second Amount)

#unrestricted
Drawn is Shape or .Blank

make(n in 0 to 9) Shape: when n < 4 then .Single(value: n + 30) else .Pair(first: n, second: n + 1)

draw(n in 0 to 9) Drawn: when n = 9 then .Blank else make(n)

run(n in 0 to 9) in 0 to 99:
    when draw(n) is
        .Single(value) then value + 50
        .Pair(first, second) then first + second
        .Blank then 7
";
    run_every_input(source, "run", |n| match n {
        0..=3 => n + 80,
        9 => 7,
        _ => 2 * n + 1,
    });
}

/// `Small` leaves 251 to 255 above it and 0 to 4 below: seven members beside it take all five
/// above, then 0 and 1, two runs of values to tell `Small` apart from.
#[test]
fn members_beside_a_niche_in_two_runs_of_values_are_told_apart() {
    let source = "\
#unrestricted
Small is in 5 to 250

#unrestricted
Many is Small or .A or .B or .C or .D or .E or .F or .G

make(n in 0 to 9) Many:
    when n = 0 then return .A
    when n = 1 then return .B
    when n = 2 then return .C
    when n = 3 then return .D
    when n = 4 then return .E
    when n = 5 then return .F
    when n = 6 then return .G
    n + 0

run(n in 0 to 9) in 0 to 260:
    when make(n) is
        k in domain of Small then k + 10
        .A then 1
        .B then 2
        .C then 3
        .D then 4
        .E then 5
        .F then 6
        .G then 7
";
    let text = mlir(source);
    assert!(text.contains("arith.cmpi uge"), "{text}");
    run_every_input(source, "run", |n| match n {
        0..=6 => n + 1,
        _ => n + 10,
    });
}
