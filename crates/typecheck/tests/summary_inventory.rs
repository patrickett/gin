//! Public, source-only characterization of summary inventory capture and replay.
use typecheck::{CheckedSourceModule, Limits, SourceCheckError, check_module};

const LIBRARY: &str = "\
Slot(element) is .Empty or .Full(element)
Box(element) has value element
identity(element Type, value element) element: return value
pack(element Type, value element) Box(element): return Box(value: value)
unpack(element Type, boxed Box(element)) element:
    boxed is Box(value)
    return value
swap(element Type, values [element; 2]) [element; 2]:
    first: values.[0]
    second: values.[1]
    return [second, first]
rebuild(element Type, slot Slot(element)) Slot(element):
    return when slot is
        .Empty then .Empty
        .Full(value) then .Full(value)
";

const ORIGIN_CLIENT: &str = "\
inventory.library use identity, pack, unpack, swap
Number has value in 0 to 16
observe(first in 0 to 16, second in 0 to 16) in 0 to 16 and = second:
    values: swap(Number, [Number(value: first), Number(value: second)])
    boxed: pack(Number, values.[0])
    remaining: values.[1]
    identity(Number, unpack(Number, boxed)) is Number(selected)
    remaining is Number(other)
    return selected
";

const GUARDS: &str = "\
inventory.library use Slot, rebuild
Index has value in 0 to 1
Packet(element) has first Slot(element), second Slot(element)
conditional(element Type, first Index, second Index, slot Slot(element)) Slot(element):
    first is Index(left)
    second is Index(right)
    return when left is
        0
            return when right is
                0 then slot
                1 then rebuild(element, slot)
        1
            return when right is
                0 then rebuild(element, slot)
                1 then slot
";

const GUARD_CLIENT: &str = "\
inventory.guards use Index, Packet, conditional
forward(element Type, flag in 0 to 1, packet Packet(element)) Packet(element):
    packet is Packet(first, second)
    return Packet(
        first: conditional(element, Index(value: flag), Index(value: flag), first),
        second: conditional(element, Index(value: flag), Index(value: flag), second)
    )
";

const FRESH: &str = "\
Marker has
Choice is .Empty or .Full(Marker)
Fresh has choice Choice
Number has value in 0 to 16
#unrestricted
Address is in 0 to 18446744073709551615
#unchecked
load(address Address) Fresh:
    region: address as mut [Fresh; 1]
    return deref region.[0]
#unchecked
read(address Address) Number:
    region: address as mut [Number; 1]
    return deref region.[0]
finish(value Marker):
    value is Marker()
    return
";

const FRESH_CLIENT: &str = "\
inventory.fresh use Fresh, Address, load, finish
drain(pointer Address):
    load(pointer) is Fresh(choice)
    when choice is
        .Empty then ()
        .Full(value) then finish(value)
    return
";

const COVERAGE: &str = "\
Big is .A or .B or .C
Flag is Seen
identity(element Type, value element) element: return value
make() (Big,): return (.A,)
";

const COVERAGE_CLIENT: &str = "\
inventory.coverage use Big, Flag, identity, make
observe() Flag:
    values: identity((Big,), make())
    value: values.0
    return when value is
        .A then .Seen
        .B then .Seen
        .C then .Seen
";

fn module(
    name: &str,
    text: &str,
    dependencies: &[&CheckedSourceModule],
    limits: Limits,
) -> Result<CheckedSourceModule, SourceCheckError> {
    let source = parser::parse_strict(text).expect("strict summary fixture");
    let before = source.clone();
    let result = check_module(name, &source, dependencies, limits);
    assert_eq!(source, before);
    result
}

fn accepts(name: &str, text: &str, dependencies: &[&CheckedSourceModule]) -> CheckedSourceModule {
    module(name, text, dependencies, Limits::default())
        .unwrap_or_else(|error| panic!("{error:?}\n{text}"))
}

fn rejects(text: &str, dependency: &CheckedSourceModule, expected: SourceCheckError) {
    assert_eq!(
        module("case.client", text, &[dependency], Limits::default()).unwrap_err(),
        expected,
        "{text}"
    );
}

#[test]
fn generic_wrappers_and_array_reordering_preserve_original_scalar_identity() {
    let library = accepts("inventory.library", LIBRARY, &[]);
    accepts("case.client", ORIGIN_CLIENT, &[&library]);
    rejects(
        &ORIGIN_CLIENT.replace("return selected", "return other"),
        &library,
        SourceCheckError::Unproved,
    );
}

#[test]
fn capture_and_replay_do_not_duplicate_or_forget_original_children() {
    let library = accepts("inventory.library", LIBRARY, &[]);
    rejects(
        &ORIGIN_CLIENT.replace("remaining: values.[1]", "remaining: values.[0]"),
        &library,
        SourceCheckError::UseAfterMove,
    );
    rejects(
        &ORIGIN_CLIENT.replace("    remaining is Number(other)\n", ""),
        &library,
        SourceCheckError::Unconsumed,
    );
}

#[test]
fn jointly_aliased_guards_keep_forwarded_sum_children_opaque() {
    let library = accepts("inventory.library", LIBRARY, &[]);
    let guards = accepts("inventory.guards", GUARDS, &[&library]);
    drop(library);
    accepts("case.client", GUARD_CLIENT, &[&guards]);
}

#[test]
fn fresh_outputs_keep_unmaterialized_record_and_sum_layouts() {
    let library = accepts("inventory.fresh", FRESH, &[]);
    accepts("case.client", FRESH_CLIENT, &[&library]);
    rejects(
        &FRESH_CLIENT.replace("Full(value) then finish(value)", "Full(value) then ()"),
        &library,
        SourceCheckError::Unconsumed,
    );
}

#[test]
fn fresh_scalar_outputs_do_not_acquire_unrelated_input_facts() {
    let library = accepts("inventory.fresh", FRESH, &[]);
    let valid = "\
inventory.fresh use Number, Address, read
observe(pointer Address, other in 0 to 16) in 0 to 16:
    read(pointer) is Number(value)
    return value
";
    accepts("case.client", valid, &[&library]);
    rejects(
        &valid.replace(") in 0 to 16:", ") in 0 to 16 and = other:"),
        &library,
        SourceCheckError::Unproved,
    );
}

#[test]
fn declared_coverage_is_preserved_separately_from_actual_output_origins() {
    let library = accepts("inventory.coverage", COVERAGE, &[]);
    accepts("case.client", COVERAGE_CLIENT, &[&library]);
    rejects(
        &COVERAGE_CLIENT.replace("        .C then .Seen\n", ""),
        &library,
        SourceCheckError::Type,
    );
}

fn budget(flow: bool, amount: u32) -> Limits {
    if flow {
        Limits {
            flow_work_max: amount,
            ..Limits::default()
        }
    } else {
        Limits {
            work_max: amount,
            ..Limits::default()
        }
    }
}

fn minimum(text: &str, dependency: &CheckedSourceModule, flow: bool) -> u32 {
    let mut low = 0;
    let mut high = if flow {
        Limits::default().flow_work_max
    } else {
        Limits::default().work_max
    };
    accepts("case.client", text, &[dependency]);
    for _ in 0..32 {
        if low == high {
            break;
        }
        let midpoint = low + (high - low) / 2;
        match module("case.client", text, &[dependency], budget(flow, midpoint)) {
            Ok(_) => high = midpoint,
            Err(SourceCheckError::Budget) => low = midpoint + 1,
            Err(error) => panic!("unexpected measurement error: {error:?}"),
        }
    }
    assert_eq!(low, high);
    assert!(low > 0);
    low
}

#[test]
fn summary_inventory_costs_and_inspection_data_match_the_baseline() {
    // 2026-11-11: a case with no payload of a generic union is made per argument, and
    // a value meeting a union asks for its number case, and a `when` notes the
    // local it reads (`sums.rs`). Before that, work moved when names are interned once per check (`symbols.rs`): each file's spellings are charged once, and a declaration is found through a symbol index instead of string comparisons.
    // 2026-11-15: origins 4130 -> 4138, guards 7184 -> 7188, sparse 1685 -> 1687, fresh 2434 -> 2458,
    // coverage 2144 -> 2164: a union may hold two instances of one case (`Maybe(Maybe(Point))`), so `when` arms and tests name a case by its instance (`sums.rs`, `body.rs`).
    let library = accepts("inventory.library", LIBRARY, &[]);
    let guards = accepts("inventory.guards", GUARDS, &[&library]);
    let fresh = accepts("inventory.fresh", FRESH, &[]);
    let coverage = accepts("inventory.coverage", COVERAGE, &[]);
    // 2026-11-22: sparse 1687 -> 1701, fresh 2458 -> 2480, guards 7189 -> 7223: a module keeps the
    // instances only its own bodies name.
    for (name, text, dependency, expected_cost) in [
        // 4521 -> 4525: every type name looked up first asks the (empty) alias list.
        // re-pinned 2026-11-04 ((4539, 30) -> (4484, 30)): the fixtures declare unions' own variants, no `Empty`/`Full` records.
        // 2026-11-21: origins 4138 -> 4139: the library's generic union keeps its own cases.
        // (4139, 30) -> (4146, 30), 2026-11-28: a summary records the ranges of a record argument's numbers.
        // (4146, 30) -> (4267, 30), 2026-12-04: its `[Number(..), Number(..)]` is recorded.
        // (4267, 30) -> (4052, 30), 2026-12-13: a number's interval and facts are found by its
        // identity, and a narrowing follows only the facts of what it changed (`scalars.rs`).
        // (4052, 30) -> (3907, 30), 2026-12-17: the call graph shares the names in scope instead of copying them
        // for each expression (`calls.rs`, `Scopes`).
        // (3907, 30) -> (3759, 30), 2026-12-17: locals are found by name through an index, not by searching
        // them all (`state.rs`, `Names`).
        // (3759, 30) -> (3736, 30), 2026-12-19: merged with `lib.ops use Add`, names taken from a module.
        // (3736, 30) -> (3732, 30), 2026-12-19: an index is worked out by the evaluator that works out
        // every other value, not by the one for claims.
        // (3732, 30) -> (3738, 30), 2026-12-20: each statement is followed by a task that ends the
        // locals holding loans that nothing after it reads (`liveness.rs`), one unit of work each.
        // (3738, 30) -> (3728, 30), 2026-12-22: gaps and keywords are read as tokens, so no bytes are charged for them.
        // (3728, 30) -> (3732, 30): patterns take fields by name (`sums.rs`, `field_order`).
        ("origins", ORIGIN_CLIENT, &library, (3732, 30)),
        // re-pinned 2026-11-04 ((7755, 58) -> (7765, 58)): the fixtures declare unions' own variants, no `Empty`/`Full` records.
        // 2026-11-21: guards 7188 -> 7189: the library's generic union keeps its own cases.
        // (7223, 58) -> (7327, 58), 2026-11-28: a summary records the ranges of a record argument's numbers.
        // (7327, 58) -> (6838, 58), 2026-12-13: intervals and facts by identity (see "origins").
        // (6838, 58) -> (6674, 58), 2026-12-17: shared scopes in the call graph (see "origins").
        // (6674, 58) -> (6603, 58), 2026-12-17: locals by name (see "origins").
        // (6603, 58) -> (6581, 58), 2026-12-19: merged with `lib.ops use Add`, names taken from a module.
        // (6581, 58) -> (6585, 58), 2026-12-20: a task after each statement ends unread loans (see "origins").
        // (6585, 58) -> (6581, 58), 2026-12-22: gaps and keywords are read as tokens, so no bytes are charged for them.
        // (6581, 58) -> (6593, 58): patterns take fields by name (`sums.rs`, `field_order`).
        ("guards", GUARD_CLIENT, &guards, (6593, 58)),
        // re-pinned 2026-11-04 ((2667, 27) -> (2408, 27)): the fixtures declare unions' own variants, no `Empty`/`Full` records.
        // re-pinned 2026-11-21 ((2458, 27) -> (2585, 35)): the fixture reads its values out of an
        // address view (`address as ref [T; 1]`), the only way to reach memory from a number.
        // 2026-11-28: fresh 2585 -> 2607: merged with the 2026-11-22 kept instances (+22).
        // (2607, 35) -> (2609, 35), 2026-11-28: a summary records the ranges of a record argument's numbers.
        // (2609, 35) -> (2545, 35), 2026-12-13: intervals and facts by identity (see "origins").
        // (2545, 35) -> (2518, 35), 2026-12-17: shared scopes in the call graph (see "origins").
        // (2518, 35) -> (2579, 35), 2026-12-17: locals by name (see "origins").
        // (2579, 35) -> (2558, 35), 2026-12-19: merged with `lib.ops use Add`, names taken from a module.
        // (2558, 35) -> (2632, 35), 2026-12-20: a view of memory takes a loan of its own beside the
        // read of the place its address is in (`extents.rs`, `view_handle`).
        // (2632, 35) -> (2638, 35), 2026-12-20: a task after each statement ends unread loans (see "origins").
        // (2638, 35) -> (2634, 35), 2026-12-22: gaps and keywords are read as tokens, so no bytes are charged for them.
        // (2634, 35) -> (2640, 35): patterns take fields by name (`sums.rs`, `field_order`).
        ("fresh", FRESH_CLIENT, &fresh, (2640, 35)),
        // re-pinned 2026-11-04 ((2686, 26) -> (2198, 23)): the fixtures declare unions' own variants, no `Empty`/`Full` records.
        // (2164, 23) -> (2165, 23), 2026-11-28: a summary records the ranges of a record argument's numbers.
        // (2165, 23) -> (1997, 23), 2026-12-13: intervals and facts by identity (see "origins").
        // (1997, 23) -> (1978, 23), 2026-12-17: shared scopes in the call graph (see "origins").
        // (1978, 23) -> (2017, 23), 2026-12-17: locals by name (see "origins").
        // (2017, 23) -> (1993, 23), 2026-12-19: merged with `lib.ops use Add`, names taken from a module.
        // (1993, 23) -> (1996, 23), 2026-12-20: a task after each statement ends unread loans (see "origins").
        // (1996, 23) -> (1994, 23), 2026-12-22: gaps and keywords are read as tokens, so no bytes are charged for them.
        ("coverage", COVERAGE_CLIENT, &coverage, (1994, 23)),
    ] {
        let work = minimum(text, dependency, false);
        let flow = minimum(text, dependency, true);
        assert_eq!((work, flow), expected_cost, "{name}");
        let expected = accepts("case.client", text, &[dependency]);
        let repeated = accepts("case.client", text, &[dependency]);
        assert_eq!(expected.checked(), repeated.checked());
        for (is_flow, limit) in [(false, work), (true, flow)] {
            let checked =
                module("case.client", text, &[dependency], budget(is_flow, limit)).unwrap();
            assert_eq!(checked.checked(), expected.checked());
            assert_eq!(
                module(
                    "case.client",
                    text,
                    &[dependency],
                    budget(is_flow, limit - 1)
                )
                .unwrap_err(),
                SourceCheckError::Budget
            );
        }
    }
}
