//! `Flaw(OutOfMemory)`: a case arm names a variant of the payload union too.
mod support;

use ast_build::{
    Arm, E, Function, Pattern, Source, Taken, Union, bind_as, case, function, int, name, numbers,
    on, record, ret, source, take, union, when_is, within,
};
use support::check;
use typecheck::{
    CheckedSourceModule, Limits, SourceCheckError, check_file_diagnostic, check_module,
};

/// `AllocError` and `Code`, with an `Outcome` whose `.Flaw` holds an `AllocError`.
fn outcome() -> Source {
    alloc_error_and_code().with(
        union("Outcome")
            .case("Value", ["Code"])
            .case("Flaw", ["AllocError"]),
    )
}

fn alloc_error_and_code() -> Source {
    source()
        .with(
            union("AllocError")
                .case("OutOfMemory", [])
                .case("Fragmented", [])
                .unrestricted(),
        )
        .with(numbers("Code", 0, 9).unrestricted())
}

/// `f(r Outcome) in 0 to 3` that returns the case of `r`
fn f(arms: impl Into<Vec<Arm>>) -> Function {
    function("f")
        .param("r", "Outcome")
        .gives(within(0, 3))
        .body([ret(when_is("r", arms))])
}

fn matching(arms: impl Into<Vec<Arm>>) -> Result<(), SourceCheckError> {
    answer(&outcome().with(f(arms)))
}

fn answer(source: &Source) -> Result<(), SourceCheckError> {
    check(source).map(|_| ())
}

fn value() -> Arm {
    on("Value").with("_").then(0)
}

fn flaw(error: &str) -> Pattern {
    on("Flaw").with(on(error))
}

const TYPES: &str = "\
#unrestricted
AllocError is .OutOfMemory or .Fragmented

#unrestricted
Code is in 0 to 9

Outcome is .Value(Code) or .Flaw(AllocError)

";

fn run(tail: &str) -> Result<(), SourceCheckError> {
    let text = format!("{TYPES}{tail}");
    let file = parser::parse_strict(&text).unwrap_or_else(|d| panic!("{text}\n{d:?}"));
    check_file_diagnostic(&file, Limits::default())
        .map(|_| ())
        .map_err(|failure| failure.error)
}

#[test]
fn an_exhaustive_nested_match_is_accepted() {
    let memory = || flaw("OutOfMemory").then(1);
    let fragmented = || flaw("Fragmented").then(2);
    assert_eq!(matching([value(), memory(), fragmented()]), Ok(()));
    // Arms of one variant need not be adjacent, and a binder of the outer variant's other fields works.
    assert_eq!(matching([memory(), value(), fragmented()]), Ok(()));
}

#[test]
fn a_missing_inner_variant_is_refused() {
    assert_eq!(
        matching([value(), flaw("OutOfMemory").then(1)]),
        Err(SourceCheckError::Type)
    );
}

#[test]
fn a_duplicate_inner_variant_is_refused() {
    assert_eq!(
        matching([
            value(),
            flaw("OutOfMemory").then(1),
            flaw("OutOfMemory").then(2),
            flaw("Fragmented").then(2),
        ]),
        Err(SourceCheckError::Duplicate)
    );
}

#[test]
fn a_wrong_inner_variant_name_is_refused() {
    let wrong = [
        value(),
        flaw("OutOfMemory").then(1),
        flaw("Nonexistent").then(2),
    ];
    assert_eq!(matching(wrong), Err(SourceCheckError::UnknownName));
    // Nesting inside a variant that holds no union.
    let plain = [
        on("Value").with(on("OutOfMemory")).then(0),
        on("Flaw").with("_").then(1),
    ];
    assert_eq!(matching(plain), Err(SourceCheckError::Type));
}

#[test]
fn a_whole_payload_arm_beside_nested_arms_is_refused() {
    let whole = on("Flaw").with("other").then(2);
    assert!(matching([value(), flaw("OutOfMemory").then(1), whole]).is_err());
}

#[test]
fn a_guarded_nested_arm_needs_an_unguarded_one() {
    // A guarded nested arm does not cover its inner variant.
    let always = int(1).equals(1);
    assert_eq!(
        matching([
            value(),
            flaw("OutOfMemory").and(always).then(1),
            flaw("Fragmented").then(2),
        ]),
        Err(SourceCheckError::Type)
    );
    let fallback = |guarded: E| {
        let arms = [
            value(),
            flaw("OutOfMemory").and(name("n").greater(4)).then(guarded),
            flaw("OutOfMemory").then(3),
            flaw("Fragmented").then(2),
        ];
        answer(&outcome().with(f(arms).param("n", within(0, 9))))
    };
    assert_eq!(fallback(1.into()), Ok(()));
    // The guard is checked: a false claim in the guarded arm's body is still found.
    assert!(fallback(name("missing")).is_err());
}

fn token_and_held() -> Source {
    outcome()
        .with(record("Token").field("n", within(0, 3)))
        .with(union("Held").case("Some", ["Token"]).case("None", []))
        .with(wrapped())
}

fn wrapped() -> Union {
    union("Wrapped")
        .case("Inside", ["Held"])
        .case("Outside", [])
}

/// `token is Token(n)` and `return n`
fn consumed(pattern: Pattern) -> Arm {
    pattern.run([take("token", "Token", ["n"]), ret("n")])
}

fn inside(held: Pattern) -> Pattern {
    on("Inside").with(held)
}

fn some_token() -> Pattern {
    on("Some").with("token")
}

/// `take(w Wrapped) in 0 to 3`, whose arm for a held token is `held`
fn taking(held: Arm) -> Result<(), SourceCheckError> {
    let arms = [on("Outside").then(0), held, inside(on("None")).then(1)];
    answer(
        &token_and_held().with(
            function("take")
                .param("w", "Wrapped")
                .gives(within(0, 3))
                .body([ret(when_is("w", arms))]),
        ),
    )
}

#[test]
fn the_nested_arms_see_the_inner_payload() {
    assert_eq!(taking(consumed(inside(some_token()))), Ok(()));
    // A linear payload bound by a nested pattern must still be consumed.
    assert_eq!(
        taking(inside(some_token()).run([ret(2)])),
        Err(SourceCheckError::Unconsumed)
    );
}

#[test]
fn a_nested_match_works_across_modules() {
    let library_text = format!(
        "{TYPES}classify(code in 0 to 9) Outcome: return when code < 5 then .Value(code as Code) else .Flaw(.OutOfMemory)\n"
    );
    let library_file = parser::parse_strict(&library_text).unwrap();
    let library: CheckedSourceModule =
        check_module("lib.outcome", &library_file, &[], Limits::default())
            .unwrap_or_else(|e| panic!("{e:?}"));
    let client = "lib.outcome use Outcome, classify\n\nrank(n in 0 to 9) in 0 to 3: return when classify(n) is\n    .Value(_) then 0\n    .Flaw(.OutOfMemory) then 1\n    .Flaw(.Fragmented) then 2\n";
    let file = parser::parse_strict(client).unwrap();
    check_module("app.client", &file, &[&library], Limits::default())
        .unwrap_or_else(|e| panic!("{e:?}"));
    let missing = client.replace("    .Flaw(.Fragmented) then 2\n", "");
    let file = parser::parse_strict(&missing).unwrap();
    assert_eq!(
        check_module("app.client", &file, &[&library], Limits::default()).unwrap_err(),
        SourceCheckError::Type
    );
}

#[test]
fn a_subject_fixed_by_construction_still_checks_every_arm() {
    let fixed = |memory: E| {
        let arms = [
            value(),
            flaw("OutOfMemory").then(memory),
            flaw("Fragmented").then(2),
        ];
        answer(&outcome().with(function("f").gives(within(0, 3)).body([
            bind_as("r", "Outcome", case("Flaw").call([case("Fragmented")])),
            ret(when_is("r", arms)),
        ])))
    };
    assert_eq!(fixed(1.into()), Ok(()));
    // An arm no world selects is still checked: its body is wrong.
    assert!(fixed(name("missing")).is_err());
}

#[test]
fn a_generic_union_nests_too() {
    let source = "\
#unrestricted
Step(element) is .Yield(element) or .Done

#unrestricted
Pair(element) is .First(Step(element)) or .Second

g(p Pair(Code)) in 0 to 2: return when p is
    .Second then 0
    .First(.Yield(_)) then 1
    .First(.Done) then 2
";
    assert_eq!(run(source), Ok(()));
}

#[test]
fn a_linear_payload_bound_by_a_nested_pattern_is_consumed_exactly_once() {
    let twice = inside(some_token()).run([
        take("token", "Token", ["n"]),
        take("token", "Token", ["m"]),
        ret("n"),
    ]);
    assert_eq!(taking(twice), Err(SourceCheckError::UseAfterMove));
}

#[test]
fn a_labeled_nested_pattern_takes_the_field_it_names() {
    let types = "\
#unrestricted
AllocError is .OutOfMemory or .Fragmented

#unrestricted
Code is in 0 to 9

Outcome is .Value(Code) or .Flaw(code Code, error AllocError)

";
    let check = |tail: &str| {
        let text = format!("{types}{tail}");
        let file = parser::parse_strict(&text).map_err(|_| SourceCheckError::Malformed)?;
        check_file_diagnostic(&file, Limits::default())
            .map(|_| ())
            .map_err(|failure| failure.error)
    };
    let arms = |flaw: &str, frag: &str| {
        format!(
            "f(r Outcome) in 0 to 9: return when r is\n    .Value(_) then 0\n    {flaw} then 1\n    {frag} then c\n"
        )
    };
    assert_eq!(
        check(&arms(
            ".Flaw(_: code, .OutOfMemory: error)",
            ".Flaw(c: code, .Fragmented: error)"
        )),
        Ok(())
    );
    // Either order of the labels.
    assert_eq!(
        check(&arms(
            ".Flaw(.OutOfMemory: error, _: code)",
            ".Flaw(.Fragmented: error, c: code)"
        )),
        Ok(())
    );
    // Negative controls: an unknown field label, a field named twice, a missing inner variant.
    assert_eq!(
        check(&arms(
            ".Flaw(_: code, .OutOfMemory: missing)",
            ".Flaw(c: code, .Fragmented: error)"
        )),
        Err(SourceCheckError::Type)
    );
    assert_eq!(
        check(&arms(
            ".Flaw(_: error, .OutOfMemory: error)",
            ".Flaw(c: code, .Fragmented: error)"
        )),
        Err(SourceCheckError::Duplicate)
    );
    assert_eq!(
        check(
            "f(r Outcome) in 0 to 9: return when r is\n    .Value(_) then 0\n    .Flaw(_: code, .OutOfMemory: error) then 1\n"
        ),
        Err(SourceCheckError::Type)
    );
    // The field-first spelling is not the label direction and stays a parse error.
    assert_eq!(
        check(&arms(
            ".Flaw(code: _, error: .OutOfMemory)",
            ".Flaw(c: code, .Fragmented: error)"
        )),
        Err(SourceCheckError::Malformed)
    );
}

const SLOTS: &str = "\
#unrestricted
Count is in 0 to 9

#unrestricted
Slot is .Empty or .Full(Count)

#unrestricted
Step is .Done(tag Count, value Slot) or .Pending

";

fn slots(tail: &str) -> Result<(), SourceCheckError> {
    let text = format!("{SLOTS}{tail}");
    let file = parser::parse_strict(&text).map_err(|_| SourceCheckError::Malformed)?;
    check_file_diagnostic(&file, Limits::default())
        .map(|_| ())
        .map_err(|failure| failure.error)
}

#[test]
fn field_first_is_a_construction_and_pattern_first_is_a_pattern() {
    // Construction: `value: Full(v)` sets the field `value`, `v` already in scope.
    assert_eq!(
        slots("make(v Count) Step: return .Done(tag: v, value: .Full(v))\n"),
        Ok(())
    );
    assert_eq!(
        slots("make(v Count) Step: return Step.Done(tag: v, value: Slot.Full(v))\n"),
        Ok(())
    );
    // In a pattern the pattern comes first.
    let arms = "read(s Step) in 0 to 9: return when s is\n    .Pending then 0\n    .Done(.Empty: value, _: tag) then 1\n    .Done(.Full(v): value, _: tag) then v\n";
    assert_eq!(slots(arms), Ok(()));
    let text = format!(
        "{SLOTS}{}",
        arms.replace(
            ".Done(.Full(v): value, _: tag)",
            ".Done(value: .Full(v), _: tag)"
        )
    );
    let message = format!("{:?}", parser::parse_strict(&text).unwrap_err());
    assert!(
        message.contains("in a pattern the pattern comes first"),
        "{message}"
    );
}

#[test]
fn a_typed_parameter_default_is_not_supported_yet_even_for_a_nested_construction() {
    // Records have no field defaults; a parameter default with a type is refused by the parser,
    // whatever its value (`3`, `Pending`, `Done(tag: .., value: Full(..))`).
    for default in [
        "s Step: .Pending",
        "s Step: .Done(tag: 1 as Count, value: .Full(2 as Count))",
    ] {
        let text = format!("{SLOTS}make({default}) in 0 to 9: return 0\n");
        let message = format!("{:?}", parser::parse_strict(&text).unwrap_err());
        assert!(
            message.contains("typed parameter defaults are not supported"),
            "{message}"
        );
    }
}

/// `.Done(slot)` over a `Slot` that holds an `Inner` that holds a `Code`.
fn deep(arms: impl Into<Vec<Arm>>) -> Result<(), SourceCheckError> {
    answer(
        &source()
            .with(numbers("Code", 0, 9).unrestricted())
            .with(
                union("Inner")
                    .case("Low", [])
                    .case("High", ["Code"])
                    .unrestricted(),
            )
            .with(
                union("Slot")
                    .case("Empty", [])
                    .case("Full", ["Inner"])
                    .unrestricted(),
            )
            .with(
                union("Step")
                    .case("Done", ["Slot"])
                    .case("Pending", [])
                    .unrestricted(),
            )
            .with(
                function("f")
                    .param("s", "Step")
                    .gives(within(0, 9))
                    .body([ret(when_is("s", arms))]),
            ),
    )
}

fn pending() -> Arm {
    on("Pending").then(0)
}

fn empty() -> Arm {
    on("Done").with(on("Empty")).then(1)
}

fn full(inner: impl Into<Taken>) -> Pattern {
    on("Done").with(on("Full").with(inner))
}

fn low() -> Arm {
    full(on("Low")).then(2)
}

fn high() -> Arm {
    full(on("High").with("n")).then("n")
}

#[test]
fn a_pattern_two_levels_deep_is_covered_as_a_tree() {
    assert_eq!(deep([pending(), empty(), low(), high()]), Ok(()));
    // Arms in another order, and one level stopping where the other goes deeper.
    assert_eq!(deep([high(), pending(), low(), empty()]), Ok(()));
}

#[test]
fn two_levels_deep_negative_controls() {
    // A missing leaf.
    assert_eq!(
        deep([pending(), empty(), high()]),
        Err(SourceCheckError::Type)
    );
    // The same leaf twice.
    let again = full(on("Low")).then(3);
    assert_eq!(
        deep([pending(), empty(), low(), again, high()]),
        Err(SourceCheckError::Duplicate)
    );
    // A whole payload beside a pattern inside it.
    let whole = full("x").then(3);
    assert_eq!(
        deep([pending(), empty(), low(), whole, high()]),
        Err(SourceCheckError::Duplicate)
    );
    // A wrong name at the second level.
    let nowhere = full(on("Nowhere")).then(2);
    assert!(deep([pending(), empty(), nowhere, high()]).is_err());
    // A pattern inside a variant that holds no union.
    let in_code = full(on("High").with(on("Low"))).then(3);
    assert_eq!(
        deep([pending(), empty(), low(), in_code]),
        Err(SourceCheckError::Type)
    );
}

#[test]
fn a_linear_payload_two_levels_deep_is_consumed() {
    let boxed = |wrapped: Pattern| on("Boxed").with(wrapped);
    let taking = |held: Arm| {
        let arms = [
            on("Bare").then(0),
            boxed(on("Outside")).then(1),
            boxed(inside(on("None"))).then(2),
            held,
        ];
        answer(
            &token_and_held()
                .with(union("Outer").case("Boxed", ["Wrapped"]).case("Bare", []))
                .with(
                    function("take")
                        .param("o", "Outer")
                        .gives(within(0, 3))
                        .body([ret(when_is("o", arms))]),
                ),
        )
    };
    let held = || boxed(inside(some_token()));
    assert_eq!(taking(consumed(held())), Ok(()));
    assert_eq!(
        taking(held().run([ret(3)])),
        Err(SourceCheckError::Unconsumed)
    );
}
