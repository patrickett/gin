//! `or` lists: `.Name` declares a case of the union or function it is written in; a type in
//! scope is a member, a union flattening in with its cases kept; a union widens into one that
//! holds all its cases. Each with a negative control.
#[path = "support/said.rs"]
mod said;
use said::words;
use typecheck::{
    CheckedSourceFile, Limits, SourceCheckError, SourceCheckFailure, check_file_diagnostic,
};

fn run(text: &str) -> Result<CheckedSourceFile, SourceCheckFailure> {
    let file = parser::parse_strict(text).unwrap_or_else(|d| panic!("{text}: {d:?}"));
    check_file_diagnostic(&file, Limits::default())
}

fn accepts(text: &str) -> CheckedSourceFile {
    run(text).unwrap_or_else(|failure| panic!("{text}\n{failure:?}"))
}

fn refuses(text: &str, error: SourceCheckError) -> String {
    let failure = run(text).expect_err(text);
    assert_eq!(failure.error, error, "{text}: {failure:?}");
    words(&failure)
}

const FAILURE: &str = "\
#unrestricted
Small is in 0 to 9

#unrestricted
Failure is .Overflow or .DivideByZero

#unrestricted
Grown is .Value(Small) or Failure
";

/// The names of the cases of the union `name`, as the checker laid them out.
fn cases(file: &CheckedSourceFile, name: &str) -> Vec<String> {
    let union = file
        .aggregates
        .iter()
        .find(|aggregate| aggregate.name == name)
        .expect("the union");
    union
        .variants
        .iter()
        .map(|variant| {
            let typecheck::SourceType::Aggregate { id } = variant else {
                panic!("a case is an aggregate: {variant:?}");
            };
            let typecheck::CheckedSourceInstanceHead::Nominal { schema } =
                file.instances[*id as usize].head
            else {
                panic!("a case is nominal");
            };
            file.aggregates[schema as usize].name.clone()
        })
        .collect()
}

#[test]
fn a_dotted_name_declares_a_case_of_its_union() {
    let file = accepts(FAILURE);
    assert_eq!(
        cases(&file, "Failure"),
        ["Failure.Overflow", "Failure.DivideByZero"]
    );
}

#[test]
fn a_union_named_in_an_or_list_flattens_in_with_its_own_cases() {
    let file = accepts(FAILURE);
    assert_eq!(
        cases(&file, "Grown"),
        ["Grown.Value", "Failure.Overflow", "Failure.DivideByZero"]
    );
}

#[test]
fn a_case_reached_through_two_unions_is_one_case() {
    let text = format!("{FAILURE}\n#unrestricted\nBoth is Failure or Grown or .Busy\n");
    let file = accepts(&text);
    assert_eq!(
        cases(&file, "Both"),
        [
            "Failure.Overflow",
            "Failure.DivideByZero",
            "Grown.Value",
            "Both.Busy"
        ]
    );
}

#[test]
fn a_dotted_case_is_new_even_where_a_type_of_its_name_is_in_scope() {
    let text = format!("{FAILURE}\n#unrestricted\nTagged is .Small or .Failure\n");
    let file = accepts(&text);
    assert_eq!(cases(&file, "Tagged"), ["Tagged.Small", "Tagged.Failure"]);
}

#[test]
fn cases_are_built_and_matched_with_the_dot() {
    accepts(&format!(
        "{FAILURE}\ngrow(n Small) Grown: when n = 9 then .Overflow else .Value((n + 1) as Small)\n\
         f(n Small) in 0 to 9:\n    when grow(n) is\n        .Value(v) then v\n        .Overflow then 0\n        .DivideByZero then 0\n"
    ));
}

#[test]
fn a_case_without_its_dot_is_refused() {
    let build = format!(
        "{FAILURE}\ngrow(n Small) Grown: when n = 9 then Overflow else .Value((n + 1) as Small)\n"
    );
    let detail = refuses(&build, SourceCheckError::UnknownName);
    assert!(detail.contains("write `.Overflow`"), "{detail}");
    let matched = format!(
        "{FAILURE}\nf(g Grown) in 0 to 9:\n    when g is\n        .Value(v) then v\n        Overflow then 0\n        .DivideByZero then 0\n"
    );
    let detail = refuses(&matched, SourceCheckError::UnknownName);
    assert!(detail.contains("write `.Overflow`"), "{detail}");
    let declared = refuses(
        "#unrestricted\nColor is Red or Blue\n",
        SourceCheckError::UnknownName,
    );
    assert!(declared.contains("write `.Red`"), "{declared}");
}

#[test]
fn a_dotted_case_must_be_a_case_of_the_expected_type() {
    let text = format!("{FAILURE}\ngrow(n Small) Grown: when n = 9 then .Missing else .Value(n)\n");
    let failure = run(&text).expect_err(&text);
    assert_ne!(failure.error, SourceCheckError::Malformed, "{failure:?}");
}

#[test]
fn a_union_widens_into_one_that_holds_all_its_cases() {
    let text = format!(
        "{FAILURE}\ncheck(n Small) Failure: when n = 9 then .Overflow else .DivideByZero\ngrow(n Small) Grown: check(n)\n"
    );
    accepts(&text);
}

#[test]
fn a_union_does_not_narrow_into_one_missing_its_cases() {
    let text = format!("{FAILURE}\nback(g Grown) Failure: g\n");
    refuses(&text, SourceCheckError::Type);
}

#[test]
fn a_widened_union_is_matched_by_the_wider_unions_cases() {
    let text = format!(
        "{FAILURE}\ncheck(n Small) Failure: when n = 9 then .Overflow else .DivideByZero\ngrow(n Small) Grown: check(n)\n\
         f(n Small) in 0 to 9:\n    when grow(n) is\n        .Value(v) then v\n        .Overflow then 1\n        .DivideByZero then 2\n"
    );
    accepts(&text);
}

#[test]
fn a_result_list_may_hold_a_dotted_case_and_a_union() {
    let text = format!(
        "{FAILURE}\ngrow(n Small) .Full(Small) or Failure: when n = 9 then .Overflow else .Full((n + 1) as Small)\n\
         f(n Small) in 0 to 9:\n    when grow(n) is\n        .Full(v) then v\n        .Overflow then 0\n        .DivideByZero then 0\n"
    );
    accepts(&text);
}

#[test]
fn a_result_list_can_name_a_shared_case_without_the_rest_of_its_union() {
    let source = format!(
        "{FAILURE}\n\
         grow(n Small) Small or Failure.Overflow:\n\
         \x20   when n = 9 then Failure.Overflow else (n + 1) as Small\n\
         run(n Small) in 0 to 99:\n\
         \x20   when grow(n) is\n\
         \x20       k in domain of Small then k\n\
         \x20       .Overflow then 99\n"
    );
    let file = accepts(&source);
    assert_eq!(cases(&file, "grow"), ["Failure.Overflow", "grow.#number"]);
    refuses(
        &source.replace("then Failure.Overflow", "then Failure.DivideByZero"),
        SourceCheckError::Type,
    );
    refuses(
        &source.replace("Small or Failure.Overflow", "Small or Failure.Missing"),
        SourceCheckError::UnknownName,
    );
}

#[test]
fn a_record_is_a_member_and_is_returned_without_wrapping() {
    accepts(
        "#unrestricted\nPoint has x in 0 to 9\n#unrestricted\nShape is Point or .Empty\n\
         make(n in 0 to 9) Shape: when n = 0 then .Empty else Point(x: n)\n\
         f(n in 0 to 9) in 0 to 9:\n    when make(n) is\n        Point(x) then x\n        .Empty then 0\n",
    );
}

#[test]
fn a_bare_name_that_is_no_type_still_declares_a_case() {
    accepts(
        "#unrestricted\nColor is .Red or .Blue\nf(c Color) in 0 to 1: when c is\n    .Red then 0\n    .Blue then 1\n",
    );
}

const NUMBERS: &str = "\
#unrestricted
Small is in 0 to 9

#unrestricted
Mid is in 5 to 20

#unrestricted
Far is in 30 to 40

#unrestricted
Failure is .Overflow or .DivideByZero
";

/// The range of the number case of the union `name`.
fn numbers_of(file: &CheckedSourceFile, name: &str) -> (String, String) {
    let case = file
        .aggregates
        .iter()
        .find(|aggregate| aggregate.name == format!("{name}.#number"))
        .expect("a number case");
    let typecheck::SourceType::Integer { lower, upper } = case.fields[0].ty else {
        panic!("a number case holds an integer");
    };
    (lower.to_string(), upper.to_string())
}

#[test]
fn a_range_is_a_member_holding_its_numbers() {
    let file = accepts(&format!(
        "{NUMBERS}\n#unrestricted\nGrown is Small or Failure\n"
    ));
    assert_eq!(numbers_of(&file, "Grown"), ("0".into(), "9".into()));
    // The number case follows the cases written in the list.
    assert_eq!(
        cases(&file, "Grown"),
        ["Failure.Overflow", "Failure.DivideByZero", "Grown.#number"]
    );
}

#[test]
fn ranges_that_touch_or_overlap_merge_into_one() {
    let file = accepts(&format!(
        "{NUMBERS}\n#unrestricted\nWide is Small or Mid or .Empty\n"
    ));
    assert_eq!(numbers_of(&file, "Wide"), ("0".into(), "20".into()));
}

#[test]
fn a_number_goes_into_the_union_and_out_through_an_in_arm() {
    accepts(&format!(
        "{NUMBERS}\n#unrestricted\nGrown is Small or Failure\n\
         grow(n Small) Grown: when n = 9 then .Overflow else (n + 1) as Small\n\
         run(n in 0 to 9) in 0 to 99:\n    s Small: n\n    when grow(s) is\n        k in 0 to 9 then k\n        .Overflow then 98\n        .DivideByZero then 99\n"
    ));
}

const SPLIT: &str = "\
#unrestricted
Failure is .Overflow or .DivideByZero

#unrestricted
Grown is in 0 to 9 or Failure
";

fn split(arms: &str) -> String {
    format!(
        "{SPLIT}\nrun(g Grown) in 0 to 99:\n    when g is\n{arms}        .Overflow then 98\n        .DivideByZero then 99\n"
    )
}

#[test]
fn in_arms_may_split_the_unions_numbers() {
    accepts(&split(
        "        k in 0 to 3 then k + 10\n        k in 4 to 9 then k + 20\n",
    ));
    // In each arm the number is known to lie in that arm's range.
    refuses(
        &split("        k in 0 to 3 then k + 10\n        k in 4 to 9 then k + 91\n"),
        SourceCheckError::Type,
    );
}

#[test]
fn in_arms_must_take_every_number_once() {
    let detail = refuses(
        &split("        k in 0 to 5 then k\n"),
        SourceCheckError::Type,
    );
    assert!(detail.contains("leave out 6 to 9"), "{detail}");
    let detail = refuses(
        &split("        k in 0 to 3 then k\n        k in 6 to 9 then k\n"),
        SourceCheckError::Type,
    );
    assert!(detail.contains("leave out 4 to 5"), "{detail}");
    let detail = refuses(
        &split("        k in 0 to 5 then k\n        k in 5 to 9 then k\n"),
        SourceCheckError::Duplicate,
    );
    assert!(detail.contains("two arms take the number 5"), "{detail}");
}

#[test]
fn an_in_arm_needs_a_union_that_holds_numbers() {
    let text = format!(
        "{NUMBERS}\nrun(f Failure) in 0 to 99:\n    when f is\n        k in 0 to 5 then k\n        .Overflow then 98\n        .DivideByZero then 99\n"
    );
    refuses(&text, SourceCheckError::Type);
}

#[test]
fn a_result_list_holds_a_range() {
    accepts(&format!(
        "{NUMBERS}\nparse(n in 0 to 9) Small or .Empty: when n = 0 then .Empty else n as Small\n\
         run(n in 0 to 9) in 0 to 99:\n    when parse(n) is\n        k in 0 to 9 then k\n        .Empty then 99\n"
    ));
}

#[test]
fn unions_that_both_hold_numbers_combine_their_numbers() {
    let text = format!(
        "{NUMBERS}\n#unrestricted\nA is Small or .Empty\n#unrestricted\nB is Mid or .Busy\n#unrestricted\nBoth is A or B\n"
    );
    let file = accepts(&text);
    assert_eq!(numbers_of(&file, "Both"), ("0".into(), "20".into()));
    // Each widens into the combined union.
    accepts(&format!("{text}into(a A) Both: a\nalso(b B) Both: b\n"));
}

#[test]
fn a_case_named_twice_in_one_union_is_refused() {
    refuses(
        "#unrestricted\nTwice is .Empty or .Empty\n",
        SourceCheckError::Duplicate,
    );
}

const GROW: &str = "\
#unrestricted
Failure is .Overflow or .DivideByZero

Grow has
    grow(self) .Value(Self) or .Failed(Failure)

#unrestricted
Small is in 0 to 9

#unrestricted
Big is in 0 to 99
";

const USE: &str = "\
f(s Small) in 0 to 9:
    when s.grow() is
        .Value(v) then v
        .Failed(...) then 0
";

#[test]
fn a_provider_that_writes_no_result_takes_its_traits_list() {
    let text = format!(
        "{GROW}\nSmall has Grow\n    grow(self):\n        n in domain of Self: self\n        when n = 9 then .Failed(.Overflow) else .Value((n + 1) as Self)\n\n{USE}"
    );
    accepts(&text);
}

#[test]
fn each_provider_takes_the_list_over_its_own_type() {
    let text = format!(
        "{GROW}\nSmall has Grow\n    grow(self):\n        n in domain of Self: self\n        when n = 9 then .Failed(.Overflow) else .Value((n + 1) as Self)\n\n\
         Big has Grow\n    grow(self):\n        n in domain of Self: self\n        when n = 99 then .Failed(.Overflow) else .Value((n + 1) as Self)\n\n{USE}\
         g(b Big) in 0 to 99:\n    when b.grow() is\n        .Value(v) then v\n        .Failed(...) then 0\n"
    );
    accepts(&text);
}

#[test]
fn a_provider_may_still_write_the_traits_list() {
    let text = format!(
        "{GROW}\nSmall has Grow\n    grow(self) .Value(Self) or .Failed(Failure):\n        n in domain of Self: self\n        when n = 9 then .Failed(.Overflow) else .Value((n + 1) as Self)\n\n{USE}"
    );
    accepts(&text);
}

#[test]
fn a_provider_returning_a_case_the_list_lacks_is_refused() {
    let text = format!(
        "{GROW}\nSmall has Grow\n    grow(self):\n        n in domain of Self: self\n        when n = 9 then .Missing else .Value((n + 1) as Self)\n"
    );
    run(&text).expect_err(&text);
}

#[test]
fn a_list_with_claims_must_be_written_by_the_provider() {
    let text = "\
#unrestricted
Failure is .Overflow or .DivideByZero

Grow has
    grow(self) .Value(Self) where (1 = 1) or .Failed(Failure)

#unrestricted
Small is in 0 to 9

Small has Grow
    grow(self):
        n in domain of Self: self
        when n = 9 then .Failed(.Overflow) else .Value((n + 1) as Self)
";
    let detail = refuses(text, SourceCheckError::Type);
    assert!(
        detail.contains("write the result and its claims"),
        "{detail}"
    );
}

#[test]
fn unnamed_ranges_are_members_too() {
    let file = accepts(
        "#unrestricted\nMaybe is .Nothing or in 0 to 3 or in 4 to 9\n#unrestricted\nFirst is in -5 to 3 or .Nothing\n",
    );
    assert_eq!(numbers_of(&file, "Maybe"), ("0".into(), "9".into()));
    assert_eq!(numbers_of(&file, "First"), ("-5".into(), "3".into()));
}

#[test]
fn a_result_header_may_list_an_unnamed_range() {
    accepts(
        "parse(n in 0 to 9) .Empty or in 1 to 9: when n = 0 then .Empty else n\n\
         run(n in 0 to 9) in 0 to 99:\n    when parse(n) is\n        k in 1 to 9 then k\n        .Empty then 99\n",
    );
}

const SHAPES: &str = "\
#unrestricted
Point has x in 0 to 9

#unrestricted
Failure is .Overflow or .DivideByZero

#unrestricted
Shape is Point or .Empty or Failure

code(f Failure) in 0 to 99: when f is
    .Overflow then 97
    .DivideByZero then 96
";

#[test]
fn a_bare_type_member_arm_narrows_the_local() {
    accepts(&format!(
        "{SHAPES}run(s Shape) in 0 to 99:\n    when s is\n        Point then s.x\n        .Empty then 98\n        .Overflow then 97\n        .DivideByZero then 96\n"
    ));
    // Outside the arm the local is the union again.
    refuses(
        &format!(
            "{SHAPES}run(s Shape) in 0 to 99:\n    n in 0 to 99: when s is\n        Point then s.x\n        .Empty then 98\n        Failure then 97\n    s.x + n\n"
        ),
        SourceCheckError::UnknownName,
    );
}

#[test]
fn a_bare_union_arm_takes_all_its_cases_and_narrows_the_local() {
    accepts(&format!(
        "{SHAPES}run(s Shape) in 0 to 99:\n    when s is\n        Point(x) then x\n        .Empty then 98\n        Failure then code(s)\n"
    ));
    // Its cases are taken: naming one of them again is a duplicate.
    refuses(
        &format!(
            "{SHAPES}run(s Shape) in 0 to 99:\n    when s is\n        Point(x) then x\n        .Empty then 98\n        Failure then 97\n        .Overflow then 1\n"
        ),
        SourceCheckError::Duplicate,
    );
}

const MAYBE: &str = "\
#unrestricted
Point has x in 0 to 9

#unrestricted
Failure is .Overflow or .DivideByZero

#unrestricted
Small is in 0 to 9

#unrestricted
Maybe(x) is x or .None
";

#[test]
fn a_type_parameter_is_a_member_made_with_a_record() {
    accepts(&format!(
        "{MAYBE}find(n in 0 to 9) Maybe(Point): when n = 0 then .None else Point(x: n)\n\
         run(n in 0 to 9) in 0 to 99:\n    when find(n) is\n        Point(x) then x\n        .None then 99\n"
    ));
}

#[test]
fn a_type_parameter_made_with_a_union_flattens_it() {
    accepts(&format!(
        "{MAYBE}find(n in 0 to 9) Maybe(Failure): when n = 0 then .None else when n = 1 then .Overflow else .DivideByZero\n\
         run(n in 0 to 9) in 0 to 99:\n    when find(n) is\n        .Overflow then 1\n        .DivideByZero then 2\n        .None then 99\n"
    ));
}

const NESTED: &str = "\
inner(n in 0 to 9) Maybe(Point): when n = 0 then .None else Point(x: n)
outer(n in 0 to 9) Maybe(Maybe(Point)): when n = 9 then .None else inner(n)
";

#[test]
fn a_union_may_hold_its_own_case_and_its_arguments() {
    accepts(&format!(
        "{MAYBE}{NESTED}run(n in 0 to 9) in 0 to 99:\n    when outer(n) is\n        Point(x) then x\n        Maybe(Point).None then 98\n        .None then 99\n"
    ));
}

#[test]
fn the_arguments_case_is_built_with_its_union_named() {
    accepts(&format!(
        "{MAYBE}{NESTED}empty() Maybe(Maybe(Point)): Maybe(Point).None\nits_own() Maybe(Maybe(Point)): .None\n"
    ));
}

#[test]
fn a_match_over_both_instances_must_cover_each() {
    let source = format!(
        "{MAYBE}{NESTED}run(n in 0 to 9) in 0 to 99:\n    when outer(n) is\n        Point(x) then x\n        .None then 99\n"
    );
    refuses(&source, SourceCheckError::Type);
    // The argument's case alone leaves the union's own uncovered.
    let source = format!(
        "{MAYBE}{NESTED}run(n in 0 to 9) in 0 to 99:\n    when outer(n) is\n        Point(x) then x\n        Maybe(Point).None then 98\n"
    );
    refuses(&source, SourceCheckError::Type);
}

#[test]
fn a_qualified_case_must_be_a_case_of_the_subject() {
    let source = format!(
        "{MAYBE}{NESTED}run(n in 0 to 9) in 0 to 99:\n    when inner(n) is\n        Point(x) then x\n        Maybe(Small).None then 98\n        .None then 99\n"
    );
    run(&source).expect_err(&source);
}

const GAPPY: &str = "\
#unrestricted
Gappy is in 0 to 3 or in 10 to 12 or .Nothing
";

/// The intervals of the number case of the union `name`, from the layout beside its span.
fn intervals_of(file: &CheckedSourceFile, name: &str) -> Vec<(String, String)> {
    let case = file
        .aggregates
        .iter()
        .find(|aggregate| aggregate.name == format!("{name}.#number"))
        .expect("a number case");
    case.numbers
        .iter()
        .map(|interval| {
            let (low, high) = interval.expect("an interval");
            (low.to_string(), high.to_string())
        })
        .collect()
}

#[test]
fn ranges_with_a_gap_keep_it() {
    let file = accepts(GAPPY);
    assert_eq!(numbers_of(&file, "Gappy"), ("0".into(), "12".into()));
    assert_eq!(
        intervals_of(&file, "Gappy"),
        [("0".into(), "3".into()), ("10".into(), "12".into())]
    );
    // Ranges that touch keep no gap.
    let file = accepts(&format!(
        "{NUMBERS}\n#unrestricted\nWide is Small or Mid or .Empty\n"
    ));
    assert!(intervals_of(&file, "Wide").is_empty());
}

#[test]
fn a_number_put_in_must_lie_outside_the_gaps() {
    accepts(&format!(
        "{GAPPY}pick(n in 0 to 9) Gappy: when n < 4 then n else when n < 7 then n + 6 else .Nothing\n"
    ));
    let detail = refuses(
        &format!("{GAPPY}pick(n in 0 to 9) Gappy: n + 0\n"),
        SourceCheckError::Unproved,
    );
    assert!(detail.contains("reaches a gap"), "{detail}");
}

#[test]
fn in_arms_take_the_intervals_and_may_skip_or_span_the_gaps() {
    let run = |arms: &str| {
        format!("{GAPPY}run(g Gappy) in 0 to 99:\n    when g is\n{arms}        .Nothing then 99\n")
    };
    accepts(&run(
        "        k in 0 to 3 then k\n        k in 10 to 12 then k\n",
    ));
    accepts(&run("        k in 0 to 12 then k\n"));
    let detail = refuses(&run("        k in 0 to 3 then k\n"), SourceCheckError::Type);
    assert!(detail.contains("leave out 10 to 12"), "{detail}");
    let detail = refuses(
        &run(
            "        k in 0 to 3 then k\n        k in 5 to 8 then k\n        k in 10 to 12 then k\n",
        ),
        SourceCheckError::Type,
    );
    assert!(detail.contains("takes none"), "{detail}");
}

#[test]
fn widening_compares_the_intervals() {
    let text = "#unrestricted\nStop is .Stop or .Halt\n#unrestricted\nGappy is in 0 to 3 or in 10 to 12 or Stop\n\
                #unrestricted\nLow is in 0 to 3 or Stop\n#unrestricted\nRun is in 0 to 9 or Stop\n";
    accepts(&format!("{text}up(l Low) Gappy: l\n"));
    refuses(
        &format!("{text}up(r Run) Gappy: r\n"),
        SourceCheckError::Type,
    );
}

#[test]
fn combined_unions_keep_the_gap_between_their_numbers() {
    let text = format!(
        "{NUMBERS}\n#unrestricted\nA is Small or .Empty\n#unrestricted\nC is Far or .Busy\n#unrestricted\nBoth is A or C\n"
    );
    let file = accepts(&text);
    assert_eq!(
        intervals_of(&file, "Both"),
        [("0".into(), "9".into()), ("30".into(), "40".into())]
    );
}

#[test]
fn a_type_parameter_member_made_with_a_range_holds_its_numbers() {
    let text = format!(
        "{MAYBE}#unrestricted\nChecked(x) is x or Failure\n\
         grow(n Small) Checked(Small):\n    a in domain of Small: n\n    sum: a + 1\n    when sum is in domain of Small then sum else .Overflow\n\
         run(n Small) in 0 to 99:\n    when grow(n) is\n        k in 0 to 9 then k\n        .Overflow then 98\n        .DivideByZero then 99\n"
    );
    accepts(&text);
    // The numbers are the range's: an arm must take all of them.
    let short = text.replace(
        "        k in 0 to 9 then k\n",
        "        k in 0 to 5 then k\n",
    );
    refuses(&short, SourceCheckError::Type);
    // A union that also lists ranges beside its parameter member is refused for now.
    let detail = refuses(
        &format!("{MAYBE}#unrestricted\nBoth(x) is x or in 0 to 3\n"),
        SourceCheckError::Unsupported,
    );
    assert!(detail.contains("may not also list ranges"), "{detail}");
}
