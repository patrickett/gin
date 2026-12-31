//! Texts are worked out while compiling: a `when` over a text parameter, `=` between texts, a
//! loop over a text, and `#target`, the target the program is
//! compiled for. A constant whose value they decide is a number an importer can bound a type
//! by, and a text an importer's `when` takes one arm for.
#[path = "support/said.rs"]
mod said;
use said::words;
use typecheck::{
    CheckedSourceBodyKind, CheckedSourceModule, Limits, SourceCheckError, check_module,
    check_module_diagnostic, constant_numbers,
};

const FIND: &str = "\
#unrestricted
Byte is in 0 to 255
after(n in 0 to 64, text ref [Byte; n], mark in 0 to 255) in 0 to 64:
    found in 0 to 64: 0
    for at in 1 to n - 1 do
        when text.[at - 1] = mark
            found :: at
    found

width(n in 0 to 255, name ref [Byte; n]) in 0 to 64:
    when name is
        'wide' then 64
        'narrow' then 32
        else 16
";

fn module(
    name: &str,
    text: &str,
    dependencies: &[&CheckedSourceModule],
    target: &str,
) -> Result<CheckedSourceModule, SourceCheckError> {
    let source = parser::parse_strict(text).expect("valid syntax");
    let limits = Limits {
        target: target.to_owned(),
        ..Limits::default()
    };
    check_module(name, &source, dependencies, limits)
}

/// Whether `Small is in 0 to bits` admits `value`, `bits` worked out by `library`.
fn admits(library: &str, target: &str, value: u32) -> bool {
    let library = module("case.library", library, &[], target).expect("library checks");
    let client = format!(
        "case.library use bits\n#unrestricted\nSmall is in 0 to bits\nf() Small: {value}\n"
    );
    module("case.client", &client, &[&library], "").is_ok()
}

/// The largest value `Small is in 0 to bits` admits.
fn bound(library: &str, target: &str) -> u32 {
    let top = (0..=64).rev().find(|value| admits(library, target, *value));
    let top = top.expect("some value fits");
    assert!(!admits(library, target, top + 1));
    top
}

#[test]
fn a_when_over_a_text_parameter_folds_where_the_text_is_known() {
    let library = format!("{FIND}bits := width('narrow')\n");
    assert_eq!(bound(&library, ""), 32);
    let other = format!("{FIND}bits := width('else')\n");
    assert_eq!(bound(&other, ""), 16);
}

#[test]
fn a_loop_over_a_text_finds_what_follows_a_mark() {
    let found = format!("{FIND}bits := after('size=wide', 61)\n");
    assert_eq!(bound(&found, ""), 5);
    // The mark is the last character: nothing follows it.
    let last = format!("{FIND}bits := after('size=', 61)\n");
    assert_eq!(bound(&last, ""), 0);
}

#[test]
fn a_loop_left_on_either_of_two_tests_folds() {
    let starts = "\
#unrestricted
Byte is in 0 to 255
starts(n in 1 to 255, text ref [Byte; n], m in 1 to 255, prefix ref [Byte; m]) in 0 to 1:
    when m > n
        return 0
    for k in 0 to m - 1 do
        have: text.[k]
        want: prefix.[k]
        when have < want or have > want
            return 0
    1
";
    let bits = |prefix: &str| format!("{starts}bits := 32 * starts(#target, '{prefix}') + 8\n");
    assert_eq!(bound(&bits("aarch64-"), "aarch64-apple-darwin"), 40);
    assert_eq!(bound(&bits("x86_64-"), "aarch64-apple-darwin"), 8);
}

#[test]
fn an_array_lent_to_a_mut_parameter_keeps_what_the_callee_wrote() {
    let bump = "\
#unrestricted
Count is in 0 to 64
bump(values mut [Count; 2]):
    values.[1] :: 31

lent() in 0 to 64:
    values: [2 as Count, 30 as Count]
    bump(values)
    values.[1]
";
    assert_eq!(bound(&format!("{bump}bits := lent()\n"), ""), 31);
}

#[test]
fn an_element_lent_to_a_mut_parameter_keeps_what_the_callee_wrote() {
    let set = "\
#unrestricted
Count is in 0 to 64
set(cell mut Count):
    cell :: 31

lent(at in 0 to 1) in 0 to 64:
    values: [2 as Count, 30 as Count]
    set(values.[at])
    values.[1]
";
    assert_eq!(bound(&format!("{set}bits := lent(1)\n"), ""), 31);
    assert_eq!(bound(&format!("{set}bits := lent(0)\n"), ""), 30);
}

#[test]
fn the_target_is_the_text_the_compiler_is_given() {
    let library = format!("{FIND}bits := width(#target)\n");
    assert_eq!(bound(&library, "wide"), 64);
    assert_eq!(bound(&library, "narrow"), 32);
    assert_eq!(bound(&library, "other"), 16);
    assert_eq!(bound(&library, ""), 16);
}

#[test]
fn texts_are_compared_for_sameness_only() {
    let ordered = "#unrestricted\nByte is in 0 to 255\nearlier(a ref [Byte; 1], b ref [Byte; 1]) in 0 to 1: when a < b then 1 else 0\n";
    assert!(module("case.ordered", ordered, &[], "").is_err());
    let same = "#unrestricted\nByte is in 0 to 255\nsame(a ref [Byte; 1], b ref [Byte; 1]) in 0 to 1: when not a = b then 0 else 1\nbits := same('a', 'a')\n";
    assert_eq!(bound(same, ""), 1);
}

const UNFINISHED: &str = "\
#unrestricted
Byte is in 0 to 255
bits_of(n in 0 to 255, name ref [Byte; n]) in 0 to 64:
    when name is
        'known' then 64
        else #todo
bits := bits_of('unknown')
";

const TYPES: &str = "\
#unrestricted
Byte is in 0 to 255
#unrestricted
Length is in 0 to 1000
#unrestricted
Buffer(element, capacity Length) has
    len in 0 to 1000
Holder(range) has
    left in 0 to 9
";

/// Why `client` is refused, and the text it is refused at.
fn refusal<'a>(client: &'a str, dependencies: &[&CheckedSourceModule]) -> (String, &'a str) {
    let source = parser::parse_strict(client).expect("valid syntax");
    let failure = check_module_diagnostic("case.client", &source, dependencies, Limits::default())
        .expect_err(client);
    let at = failure.culprit.expect("a refusal points at an expression");
    let detail = words(&failure);
    (detail, &client[at.start()..at.end()])
}

#[test]
fn a_constant_that_reaches_a_todo_has_no_number() {
    let library = module("case.library", UNFINISHED, &[], "").expect("library checks");
    for use_as_number in [
        "f(n in 0 to bits) in 0 to 9: 1\n",
        "f() in 0 to bits: 1\n",
        "f(n in 0 to 99 where <= bits) in 0 to 99: n\n",
        "f(a ref [Byte; bits]) in 0 to 9: 1\n",
        "f(a ref [Byte; bits * 2]) in 0 to 9: 1\n",
        "f(b Buffer(Byte, bits)) Buffer(Byte, bits): b\n",
        "f(h Holder(0 to bits)) Holder(0 to bits): h\n",
        "f() in 0 to 9:\n    a: [0; bits]\n    1\n",
        "f() in 0 to 99:\n    x in 0 to bits: 3\n    x\n",
        "#unrestricted\nSmall is in 0 to bits - 1\n",
        "#unrestricted\nPair has\n    left in 0 to bits\n",
        "top := bits - 1\n",
    ] {
        let client = format!("case.library use bits\n{TYPES}{use_as_number}");
        let (detail, at) = refusal(&client, &[&library]);
        assert_eq!(
            detail, "`bits` has no number while compiling: `bits_of('unknown')` reached a `#todo`",
            "{use_as_number}"
        );
        assert_eq!(at, "bits", "{use_as_number}");
    }
    // A hole fails where it is reached, so reading the constant is still a program.
    let read = "case.library use bits\nf() in 0 to 64: bits\n";
    assert!(module("case.client", read, &[&library], "").is_ok());
}

/// The reason is the one the constant's own run stopped for, or none is given.
#[test]
fn a_constant_without_a_number_says_what_stopped_it() {
    let client = "case.library use bits\nf(n in 0 to bits) in 0 to 9: 1\n";
    let refused = |library: &str, dependencies: &[&CheckedSourceModule]| {
        let library = module("case.library", library, dependencies, "").expect("library checks");
        refusal(client, &[&library]).0
    };
    let long = "\
#unrestricted
Byte is in 0 to 255
count(n in 0 to 255, name ref [Byte; n]) in 0 to 9:
    found in 0 to 9: 0
    for at in 1 to 99999 do
        found :: when name = 'a' then 3 else 4
    found
bits := count('a')
";
    assert_eq!(
        refused(long, &[]),
        "`bits` has no number while compiling: it takes more than 10000 steps to work out"
    );
    let links = (0..40).map(|at| {
        format!(
            "f{at}(n in 0 to 255, name ref [Byte; n]) in 0 to 9: f{}(name)\n",
            at + 1
        )
    });
    let deep = "#unrestricted\nByte is in 0 to 255\n".to_owned()
        + &links.collect::<String>()
        + "f40(n in 0 to 255, name ref [Byte; n]) in 0 to 9: 4\nbits := f0('a')\n";
    assert_eq!(
        refused(&deep, &[]),
        "`bits` has no number while compiling: it takes more than 33 nested calls to work out"
    );
    assert_eq!(
        refused("bits() in 0 to 9: return #todo\n", &[]),
        "`bits` has no number while compiling: it reached a `#todo`"
    );
    let declined = "\
find(m in 1 to 9) in 0 to 9:
    for k in 0 to m - 1 do
        for j in 0 to m - 1 do
            when j > 300
                return 0
    9
bits := find(3)
";
    assert_eq!(
        refused(declined, &[]),
        "`bits` has no number while compiling: `find` uses a loop form, which the compiler cannot run yet"
    );
    // The client does not see the module its library works `bits` out with, so the library
    // says why.
    let base = module("case.base", UNFINISHED, &[], "").expect("base checks");
    assert_eq!(
        refused(
            "case.base use bits_of\nbits := bits_of('unknown')\n",
            &[&base]
        ),
        "`bits` has no number while compiling: `bits_of('unknown')` reached a `#todo`"
    );
    // Nor does the library see the module its own dependency works it out with.
    let middle = module(
        "case.middle",
        "case.base use bits_of\nhalf(n in 0 to 9) in 0 to 99: n + bits_of('unknown')\n",
        &[&base],
        "",
    )
    .expect("middle checks");
    assert_eq!(
        refused("case.middle use half\nbits := half(6)\n", &[&middle]),
        "`bits` has no number while compiling: its own module could not work it out"
    );
}

#[test]
fn a_name_that_is_no_number_says_what_it_is() {
    let library = format!("{FIND}mode := #target\nfour() in 0 to 9: 4\n");
    let library = module("case.library", &library, &[], "").expect("library checks");
    for (client, at, detail) in [
        (
            "double(n in 0 to 9) in 0 to 18: n * 2\nf(n in 0 to double) in 0 to 9: 1\n",
            "double",
            "`double` is a function, not a number: use a number or a constant",
        ),
        (
            "case.library use mode\nf(n in 0 to mode) in 0 to 9: 1\n",
            "mode",
            "`mode` is an array, not a number: use a number or a constant",
        ),
        (
            "f(n in 0 to 9) in 0 to 9:\n    a: [0; n]\n    1\n",
            "n",
            "`n` is not a constant: use a number or a constant: it must be known while compiling",
        ),
        (
            "one() in 0 to 9: 1\nf(n in 0 to one) in 0 to 9: 1\n",
            "one",
            "`one` is not a constant: use a number or a constant: it must be known while compiling",
        ),
        (
            "case.library use four\nf(n in 0 to four) in 0 to 9: 1\n",
            "four",
            "`four` is not a constant: use a number or a constant: it must be known while compiling",
        ),
    ] {
        assert_eq!(refusal(client, &[&library]), (detail.to_owned(), at));
    }
}

/// A text of the module being checked is not known while its types are made, so the number it
/// chooses is not either, and no arm stands in for it. A number worked out from numbers is.
#[test]
fn a_type_takes_no_number_a_text_has_yet_to_choose() {
    let chosen = format!(
        "{FIND}{}size := width('narrow')\nf(b Buffer(Byte, size)) Buffer(Byte, 64): b\n",
        TYPES.replace("#unrestricted\nByte is in 0 to 255\n", "")
    );
    assert_eq!(
        refusal(&chosen, &[]),
        (
            "`size` is worked out after its own module is checked, so any number it gives is only \
             for modules that import it: write the number here, or use it from another module"
                .to_owned(),
            "size"
        )
    );
    let counted = format!(
        "{TYPES}\
pick(n in 0 to 9) in 0 to 99:
    when n < 5 then 72 else 36
size := pick(9)
f(n in 0 to 9) in 0 to 1:
    b Buffer(Byte, size): Buffer(len: 3)
    when n < 5 then 0 else 1
"
    );
    assert!(module("case.counted", &counted, &[], "").is_ok());
}

/// A library whose `mode` is the target, and a client that picks by it.
fn picked(pick: &str, target: &str) -> Result<CheckedSourceModule, SourceCheckError> {
    let library = format!("{FIND}mode := #target\n");
    let library = module("case.library", &library, &[], target).expect("library checks");
    let client = format!("case.library use mode\n#unrestricted\nSmall is in 0 to 10\n{pick}");
    module("case.client", &client, &[&library], "")
}

/// The number `function` was recorded as, when its body is one.
fn number(module: &CheckedSourceModule, function: &str) -> Option<i32> {
    let file = module.checked();
    let index = file.functions.iter().position(|f| f.name == function)?;
    let body = file.bodies[index].as_ref()?;
    let value = body.expressions.iter().find_map(|e| match e.kind {
        CheckedSourceBodyKind::Return { value } => Some(value),
        _ => None,
    })?;
    let mut numbers = Vec::new();
    constant_numbers(&body.expressions, value, &mut numbers)?;
    (0..1000).find(|n| numbers == [(*n).into()])
}

const PICK: &str = "\
pick() in 0 to 999:
    when mode is
        'fast' then 4
        'small' then 1
        else 0
";

#[test]
fn a_case_over_a_text_another_module_worked_out_takes_its_arm() {
    for (target, expected) in [("fast", 4), ("small", 1), ("other", 0), ("", 0)] {
        let module = picked(PICK, target).expect("checks");
        assert_eq!(number(&module, "pick"), Some(expected), "{target}");
    }
}

/// Code written for another build is not held to this one: 99 is no `Small`, and that is a
/// flaw only where `else` is the arm that runs.
#[test]
fn an_arm_another_build_takes_need_not_check_in_this_one() {
    let pick = "pick() Small:\n    when mode is\n        'fast' then 5\n        else 99\n";
    assert!(picked(pick, "fast").is_ok());
    assert_eq!(picked(pick, "slow").err(), Some(SourceCheckError::Type));
    assert_eq!(picked(pick, "").err(), Some(SourceCheckError::Type));
    // A name the arm does not know is a flaw whichever arm runs.
    let unknown = pick.replace("else 99", "else nowhere");
    assert!(picked(&unknown, "fast").is_err());
}

#[test]
fn a_when_over_the_target_checks_only_the_targets_arm() {
    let pick = "\
#unrestricted
Small is in 0 to 10
pick() Small:
    when #target is
        'x86_64-unknown-linux-gnu' then 99
        else 1
";
    assert!(module("case.target", pick, &[], "aarch64-apple-darwin").is_ok());
    assert_eq!(
        module("case.target", pick, &[], "x86_64-unknown-linux-gnu").err(),
        Some(SourceCheckError::Type)
    );
}

/// A text of the module being checked is not known while its bodies are checked, and neither is
/// a parameter: every arm is held to this build.
#[test]
fn a_case_over_a_text_not_yet_known_checks_every_arm() {
    let own = "\
mode := 'fast'
#unrestricted
Small is in 0 to 10
pick() Small:
    when mode is
        'fast' then 5
        else 99
";
    assert_eq!(
        module("case.own", own, &[], "").err(),
        Some(SourceCheckError::Type)
    );
    let parameter = "\
#unrestricted
Small is in 0 to 10
#unrestricted
Byte is in 0 to 255
pick(n in 0 to 255, mode ref [Byte; n]) Small:
    when mode is
        'fast' then 5
        else 99
";
    assert_eq!(
        module("case.parameter", parameter, &[], "").err(),
        Some(SourceCheckError::Type)
    );
}
