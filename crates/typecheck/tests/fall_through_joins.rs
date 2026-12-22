//! `when c then <block>` whose branches fall through.
//!
//! The statement is joined once after its branches instead of being replayed once per branch,
//! so `k` of them in a row cost `k` joins, not `2^k` worlds. The join keeps what both branches
//! agree on, spans what they assigned, and drops what the comparison taught.
use typecheck::{CheckedSourceModule, Limits, SourceCheckError, check_module};

fn check(text: &str) -> Result<CheckedSourceModule, SourceCheckError> {
    let source = parser::parse_strict(text).expect("valid syntax");
    check_module("case.joins", &source, &[], Limits::default())
}

fn ok(text: &str) {
    let checked = check(text);
    assert!(checked.is_ok(), "{text}\n{:?}", checked.err());
}

fn refused(text: &str) {
    assert!(check(text).is_err(), "{text}");
}

#[test]
fn a_block_that_assigns_and_falls_through_checks() {
    ok(
        "f(n in 0 to 9) in 0 to 9:\n    m in 0 to 9: n\n    when n < 5\n        m :: 9\n    return m\n",
    );
}

/// The joined local spans both branches: `m` is 1 or 8 afterwards, no more and no less.
#[test]
fn the_joined_local_spans_exactly_the_branches() {
    let body = "    m in 0 to 9: 0\n    when n < 5\n        m :: 1\n    else\n        m :: 8\n    return m\n";
    ok(&format!("f(n in 0 to 9) in 1 to 8:\n{body}"));
    refused(&format!("f(n in 0 to 9) in 2 to 8:\n{body}"));
    refused(&format!("f(n in 0 to 9) in 1 to 7:\n{body}"));
}

/// With no `else`, the empty path keeps the value `m` had.
#[test]
fn a_missing_else_keeps_the_old_value() {
    let body = "    m in 0 to 9: 3\n    when n < 5\n        m :: 7\n    return m\n";
    ok(&format!("f(n in 0 to 9) in 3 to 7:\n{body}"));
    refused(&format!("f(n in 0 to 9) in 4 to 7:\n{body}"));
}

/// The comparison is not a fact after the statement: `n - 5` can still be negative.
#[test]
fn the_guard_does_not_survive_the_join() {
    refused(
        "f(n in 0 to 9) in 0 to 4:\n    m in 0 to 9: 0\n    when n < 5\n        m :: 1\n    return n - 5\n",
    );
}

/// When only one path is possible it keeps what it learned, as a sole surviving path does.
#[test]
fn a_decided_condition_keeps_its_branch() {
    ok(
        "f(n in 0 to 9) in 1 to 1:\n    m in 0 to 9: 0\n    when n < 10\n        m :: 1\n    return m\n",
    );
    ok(
        "f(n in 0 to 9) in 2 to 2:\n    m in 0 to 9: 0\n    when n > 20\n        m :: 1\n    else\n        m :: 2\n    return m\n",
    );
}

#[test]
fn a_local_bound_inside_a_branch_ends_with_it() {
    refused("f(n in 0 to 9) in 0 to 9:\n    when n < 5\n        t: 1\n    return t\n");
    ok(
        "f(n in 0 to 9) in 0 to 9:\n    m in 0 to 9: 0\n    when n < 5\n        t: 1\n        m :: t\n    return m\n",
    );
}

#[test]
fn a_branch_may_hold_another_conditional() {
    let source = "\
f(n in 0 to 9) in 0 to 3:
    m in 0 to 9: 0
    when n < 5
        m :: 1
        when n < 2
            m :: 3
    return m
";
    ok(source);
}

/// A block that ends in `return` is a guard, and valid. One that returns from inside a nested
/// guard and then falls through is not supported.
#[test]
fn a_branch_that_falls_through_may_not_return_early() {
    ok("f(n in 0 to 9) in 0 to 9:\n    m: 0\n    when n < 5\n        return 1\n    return m\n");
    refused(
        "f(n in 0 to 9) in 0 to 9:\n    m in 0 to 9: 0\n    when n < 5\n        when n < 2 return 1\n        m :: 2\n    return m\n",
    );
}

/// Regression: a literal has no identity, so a local reassigned from one literal to another
/// must still count as changed. Here `m` is 0 or 6, never within `0 to 5`.
#[test]
fn a_reassigned_literal_is_a_changed_local() {
    refused(
        "f(n in 0 to 9) in 0 to 5:\n    m in 0 to 9: 0\n    when n > 6\n        m :: 6\n    return m\n",
    );
    ok(
        "f(n in 0 to 9) in 0 to 6:\n    m in 0 to 9: 0\n    when n > 6\n        m :: 6\n    return m\n",
    );
}

/// The point of the join: thirty statements in a row stay linear. Enumerating them would be
/// a billion worlds.
#[test]
fn thirty_sequential_conditionals_stay_linear() {
    let mut source = String::from("f(n in 0 to 99) in 0 to 99:\n    m in 0 to 99: 0\n");
    for k in 0..30 {
        source.push_str(&format!("    when n = {k}\n        m :: {k}\n"));
    }
    source.push_str("    return m\n");
    ok(&source);
}

/// Each statement that reassigns the same local joins with the one before it.
#[test]
fn a_chain_of_conditionals_accumulates_the_span() {
    let source = "\
f(n in 0 to 9) in 0 to 6:
    m in 0 to 9: 0
    when n < 3
        m :: 2
    when n > 6
        m :: 6
    return m
";
    ok(source);
    let tight = source.replace("in 0 to 6:", "in 0 to 5:");
    refused(&tight);
}

/// A guard that returns still works beside a fall-through conditional.
#[test]
fn guards_and_joins_mix() {
    let source = "\
f(n in 0 to 9) in 0 to 9:
    when n = 0 return 9
    m in 0 to 9: n
    when n > 5
        m :: 5
    return m
";
    ok(source);
}

/// A number field a branch writes spans the two ends' values after the join, as a number local
/// does: the old value or the new when one branch writes it, one of the two written when both do,
/// at any depth of the records a local holds, and in a record that may be copied.
#[test]
fn a_record_field_written_in_a_branch_spans_both_values() {
    let record =
        "Counter has n in 0 to 9\nread(c Counter) in 0 to 9:\n    c is Counter(n)\n    n\n";
    let one = "    c: Counter(n: 3)\n    when n = 0\n        c.n :: 5\n    read(c)\n";
    ok(&format!("{record}f(n in 0 to 1) in 3 to 5:\n{one}"));
    for range in ["3 to 3", "3 to 4", "4 to 5"] {
        refused(&format!("{record}f(n in 0 to 1) in {range}:\n{one}"));
    }
    let both = "    c: Counter(n: 3)\n    when n = 0\n        c.n :: 5\n    else\n        c.n :: 7\n    read(c)\n";
    ok(&format!("{record}f(n in 0 to 1) in 5 to 7:\n{both}"));
    for range in ["5 to 6", "6 to 7"] {
        refused(&format!("{record}f(n in 0 to 1) in {range}:\n{both}"));
    }
    let outer = "Outer has\n    inner Counter\n    k in 0 to 9\n";
    let deep = "    o: Outer(inner: Counter(n: 2), k: 1)\n    when n = 0\n        o.inner.n :: 6\n    o is Outer(inner, k)\n    read(inner) + k\n";
    ok(&format!("{record}{outer}f(n in 0 to 1) in 3 to 7:\n{deep}"));
    for range in ["3 to 6", "4 to 7"] {
        refused(&format!(
            "{record}{outer}f(n in 0 to 1) in {range}:\n{deep}"
        ));
    }
    let copied =
        "#unrestricted\nQ has\n    u in 0 to 9\n#unrestricted\nO has\n    q Q\n    v in 0 to 9\n";
    let deep = "    o: O(q: Q(u: 1), v: 0)\n    when n = 0\n        o.q.u :: 4\n    o.q.u + o.v\n";
    ok(&format!("{copied}f(n in 0 to 1) in 1 to 4:\n{deep}"));
    for range in ["1 to 3", "2 to 4"] {
        refused(&format!("{copied}f(n in 0 to 1) in {range}:\n{deep}"));
    }
}

/// An array element a branch writes is joined as a field is: it spans the two ends' values where
/// both ends know it, and is any value of its type where one end never read or wrote it.
#[test]
fn an_array_element_written_in_a_branch_is_joined() {
    let byte = "#unrestricted\nByte is in 0 to 255\n";
    let listed = "    a: [1 as Byte, 2 as Byte, 3 as Byte]\n    when n = 0\n        a.[1] :: 5 as Byte\n    k := a.[1]\n    j := a.[2]\n    k + j\n";
    ok(&format!("{byte}f(n in 0 to 1) in 5 to 8:\n{listed}"));
    for range in ["5 to 7", "6 to 8"] {
        refused(&format!("{byte}f(n in 0 to 1) in {range}:\n{listed}"));
    }
    let both = "    a: [1 as Byte; 3]\n    when n = 0\n        a.[1] :: 5 as Byte\n    else\n        a.[1] :: 7 as Byte\n    a.[1]\n";
    ok(&format!("{byte}f(n in 0 to 1) in 5 to 7:\n{both}"));
    for range in ["5 to 6", "6 to 7"] {
        refused(&format!("{byte}f(n in 0 to 1) in {range}:\n{both}"));
    }
    let one = "    a: [1 as Byte; 3]\n    when n = 0\n        a.[n + 1] :: 5 as Byte\n    a.[1]\n";
    ok(&format!("{byte}f(n in 0 to 1) Byte:\n{one}"));
}

/// A record local given a new value in a branch holds, after the join, a record whose fields
/// span what the two ends hold; a copy taken before the branch keeps what it held.
#[test]
fn a_record_local_given_a_new_value_in_a_branch_is_joined() {
    let record = "#unrestricted\nQ has\n    u in 0 to 9\n";
    for change in ["q :: Q(u: 4)", "q.u :: 4"] {
        let body = format!("    q: Q(u: 1)\n    when n = 0\n        {change}\n    q.u\n");
        ok(&format!("{record}f(n in 0 to 1) in 1 to 4:\n{body}"));
        for range in ["1 to 3", "2 to 4"] {
            refused(&format!("{record}f(n in 0 to 1) in {range}:\n{body}"));
        }
        let copy = format!("    q: Q(u: 1)\n    r: q\n    when n = 0\n        {change}\n    r.u\n");
        ok(&format!("{record}f(n in 0 to 1) in 1 to 1:\n{copy}"));
    }
}

fn recorded(text: &str, function: &str) -> Option<Vec<typecheck::CheckedSourceBodyKind>> {
    let module = check(text).expect("checks");
    let file = module.checked();
    let index = file.functions.iter().position(|f| f.name == function)?;
    let body = file.bodies[index].as_ref()?;
    Some(body.expressions.iter().map(|e| e.kind.clone()).collect())
}

/// Each local the branches changed is a `Select` of its two values in the recorded body.
#[test]
fn a_joined_local_is_recorded_as_a_select() {
    let kinds = recorded(
        "f(n in 0 to 9) in 0 to 9:\n    m in 0 to 9: 0\n    when n < 5\n        m :: 7\n    return m\n",
        "f",
    )
    .expect("recorded");
    let selects = kinds
        .iter()
        .filter(|kind| matches!(kind, typecheck::CheckedSourceBodyKind::Select { .. }))
        .count();
    assert_eq!(selects, 1, "{kinds:?}");
}

/// A known call folds through the join.
#[test]
fn a_known_call_folds_through_a_join() {
    let text = "f(n in 0 to 9) in 0 to 9:\n    m in 0 to 9: 0\n    when n < 5\n        m :: 7\n    return m\n\ng() in 0 to 9: return f(1)\n\nh() in 0 to 9: return f(8)\n";
    let module = check(text).expect("checks");
    let file = module.checked();
    for (name, expected) in [("g", 7), ("h", 0)] {
        let index = file.functions.iter().position(|f| f.name == name).unwrap();
        let body = file.bodies[index].as_ref().expect("recorded");
        assert!(
            body.expressions
                .iter()
                .all(|e| !matches!(e.kind, typecheck::CheckedSourceBodyKind::Call { .. })),
            "{name}: {:?}",
            body.expressions
        );
        assert!(
            body.expressions.iter().any(|e| matches!(
                &e.kind,
                typecheck::CheckedSourceBodyKind::Integer(value) if *value == expected.into()
            )),
            "{name}: {:?}",
            body.expressions
        );
    }
}

/// A call in a branch is recorded in that branch's arm of the choice: it must not run when its
/// branch is not taken.
#[test]
fn a_call_inside_a_branch_runs_only_when_its_branch_is_taken() {
    let text = "same(x in 0 to 9) in 0 to 9: return x\n\nf(n in 0 to 9) in 0 to 9:\n    m in 0 to 9: 0\n    when n < 5\n        m :: same(n)\n    return m\n";
    let kinds = recorded(text, "f").expect("recorded");
    let call = kinds
        .iter()
        .position(|kind| matches!(kind, typecheck::CheckedSourceBodyKind::Call { .. }))
        .expect("the call");
    let in_its_arm = kinds.iter().any(|kind| {
        matches!(
            kind,
            typecheck::CheckedSourceBodyKind::Select { region: Some(region), .. }
                if region.exclusive
                    && (region.then_start as usize..region.else_start as usize).contains(&call)
        )
    });
    assert!(in_its_arm, "{kinds:?}");
    // A call that folds to a constant leaves nothing to run.
    let folded = "five() in 0 to 9: return 5\n\nf(n in 0 to 9) in 0 to 9:\n    m in 0 to 9: 0\n    when n < 5\n        m :: five()\n    return m\n";
    assert!(recorded(folded, "f").is_some());
}
