//! Pre-refactor characterization of schema staging, error precedence and quotas.
use ast::{Item, SourceFile, TypeBody, TypeMember};
use typecheck::{CheckedSourceModule, Limits, SourceCheckError, check_module};

const SCHEMAS: &str = "\
Slot(element) is .Empty or .Full(element)
Box(element) has value element
Marker has
Bounds has
    #private
    lower in 0 to 16
    -- Constraints resolve sibling names, groups, and signed constants.
    upper in 0 to 16 where >= (lower) and >= (-1)
Container(element) has
    metadata Bounds
    pair (Box(element), [Marker; 1])
    slots [Slot(element); 2]
make(lower in 0 to 16, upper in 0 to 16 where >= lower) Bounds:
    return Bounds(lower: lower, upper: upper)
read_upper(bounds Bounds) in 0 to 16:
    bounds is Bounds(lower, upper)
    return upper
";

const CLIENT: &str = "\
case.schema use Bounds, make, read_upper
observe(lower in 0 to 16, upper in 0 to 16 where >= lower) in 0 to 16 and = upper:
    return read_upper(make(lower, upper))
";

const BAD_CONSTRAINT: &str = "Early has value in 0 to 16 where >= missing\n";

fn run(
    source: &SourceFile,
    dependencies: &[&CheckedSourceModule],
    limits: Limits,
) -> Result<CheckedSourceModule, SourceCheckError> {
    let before = source.clone();
    let result = check_module("case.client", source, dependencies, limits);
    assert_eq!(source, &before);
    result
}

fn parse(text: &str) -> SourceFile {
    parser::parse_strict(text).expect("strict schema fixture")
}

fn library() -> CheckedSourceModule {
    let source = parse(SCHEMAS);
    check_module("case.schema", &source, &[], Limits::default()).unwrap()
}

fn rejects(source: &SourceFile, expected: SourceCheckError) {
    assert_eq!(
        run(source, &[], Limits::default()).unwrap_err(),
        expected,
        "{}",
        source.text
    );
}

#[test]
fn all_schema_types_are_resolved_before_any_schema_constraints() {
    for (later, expected) in [
        ("Late has value Missing\n", SourceCheckError::Unsupported),
        (
            "Box(element) has value element\nLate has value Box()\n",
            SourceCheckError::Type,
        ),
        (
            "Late has value in 0 to 16, value in 0 to 16\n",
            SourceCheckError::Duplicate,
        ),
        (
            "Late has\n    method(a in 0 to 1, self): return 0\n",
            SourceCheckError::MethodReceiver,
        ),
    ] {
        let source = parse(&format!("{BAD_CONSTRAINT}{later}"));
        rejects(&source, expected);
    }
    rejects(&parse(BAD_CONSTRAINT), SourceCheckError::UnknownName);
}

#[test]
fn malformed_later_field_syntax_precedes_earlier_constraint_resolution() {
    let text = format!("{BAD_CONSTRAINT}Late has\n    #private\n    value in 0 to 16\n");
    let mut source = parse(&text);
    let Item::Type(declaration) = &mut source.items[1].value else {
        unreachable!()
    };
    let TypeBody::Has(members) = &mut declaration.body.value else {
        unreachable!()
    };
    let TypeMember::Binding(field) = &mut members[0].value else {
        unreachable!()
    };
    field.attributes.clear();
    rejects(&source, SourceCheckError::Malformed);
}

#[test]
fn layout_consistency_and_cycles_remain_after_constraint_compilation() {
    for declaration in [
        "Recursive has next Recursive\n",
        "Bad(element) has payload element, upper in 0 to 16 where >= payload\n",
    ] {
        rejects(&parse(declaration), SourceCheckError::Type);
        let source = parse(&format!("{declaration}{BAD_CONSTRAINT}"));
        rejects(&source, SourceCheckError::UnknownName);
    }
}

#[test]
fn same_schema_shape_validation_precedes_field_type_resolution() {
    let source = parse("Bad has first Missing, second\n");
    rejects(&source, SourceCheckError::Unsupported);

    let source =
        parse("Bad has\n    first Missing\n    #private\n    #private\n    second in 0 to 16\n");
    rejects(&source, SourceCheckError::Duplicate);
}

#[test]
fn resolved_layouts_retain_order_privacy_and_generic_structure() {
    let source = parse(SCHEMAS);
    let checked = run(&source, &[], Limits::default()).unwrap();
    let schemas = &checked.checked().aggregates;
    assert_eq!(
        schemas
            .iter()
            .map(|schema| schema.name.as_str())
            .collect::<Vec<_>>(),
        // The union's own variants (`Slot.Empty`, `Slot.Full`) are layouts of the union, after the
        // declared types; they are not types of the module.
        [
            "Slot",
            "Box",
            "Marker",
            "Bounds",
            "Container",
            "Slot.Empty",
            "Slot.Full"
        ]
    );
    let bounds = &schemas[3];
    assert_eq!(bounds.fields[0].name, "lower");
    assert!(bounds.fields[0].private);
    assert_eq!(bounds.fields[1].name, "upper");
    assert!(!bounds.fields[1].private);
    assert_eq!(schemas[4].parameters, ["element"]);
    assert_eq!(schemas[4].fields.len(), 3);
    let again = run(&source, &[], Limits::default()).unwrap();
    assert_eq!(checked.checked(), again.checked());
}

#[test]
fn imported_layouts_keep_constraints_and_use_site_privacy() {
    let library = library();
    run(&parse(CLIENT), &[&library], Limits::default()).unwrap();
    let invalid = CLIENT.replace("make(lower, upper)", "make(upper, lower)");
    assert_eq!(
        run(&parse(&invalid), &[&library], Limits::default()).unwrap_err(),
        SourceCheckError::Unproved
    );
    let private = parse(
        "case.schema use Bounds\n\
         construct() Bounds: return Bounds(lower: 0, upper: 0)\n",
    );
    assert_eq!(
        run(&private, &[&library], Limits::default()).unwrap_err(),
        SourceCheckError::Privacy
    );
}

fn budget(flow: bool, value: u32) -> Limits {
    if flow {
        Limits {
            flow_work_max: value,
            ..Limits::default()
        }
    } else {
        Limits {
            work_max: value,
            ..Limits::default()
        }
    }
}

fn minimum(
    source: &SourceFile,
    dependencies: &[&CheckedSourceModule],
    flow: bool,
    expected: Option<SourceCheckError>,
) -> u32 {
    let mut low = 0;
    let mut high = if flow {
        Limits::default().flow_work_max
    } else {
        Limits::default().work_max
    };
    assert_eq!(
        run(source, dependencies, budget(flow, high)).err(),
        expected
    );
    for _ in 0..32 {
        if low == high {
            break;
        }
        let midpoint = low + (high - low) / 2;
        let error = run(source, dependencies, budget(flow, midpoint)).err();
        if error == Some(SourceCheckError::Budget) {
            low = midpoint + 1;
        } else {
            assert_eq!(error, expected);
            high = midpoint;
        }
    }
    assert_eq!(low, high);
    assert!(low > 0);
    low
}

#[test]
fn successful_schema_and_import_budget_thresholds_are_frozen() {
    let library = library();
    for (name, source, dependencies, expected) in [
        // 5386 -> 5392: a parameter's own claims may now name the parameter (one more name to
        // search in each claim term).
        // 5392 -> 5403: a claim term tries the constant evaluator first (`cap - 4`), and a
        // bound check reads a local type's traits from its declaration; 5403 -> 5408: each type name asks the alias list first.
        // 5408 -> 5471: a claim term is first tried as arithmetic over parameters and queries
        // (`claim_arithmetic.rs`) before it is read as a constant.
        // 5471 -> 5488: a schema claim term may name an accessor (`linear.rs`, G4): the
        // accessor list is searched, and an arithmetic claim is related to its operands.
        // 5488 -> 4895 (flow 19 -> 16), 2026-11-04: `Slot(element) is Empty or Full(element)` declares
        // its own variants, so the two record declarations `Empty has` and `Full(element) has
        // value element` that the fixture used to need are gone: two fewer schemas to resolve.
        // 4895 -> 4883, 2026-11-05: `fact_edges` finds scalars through an index, not two scans per fact.
        // 4494 -> 4509, 2026-11-11: a case with no payload of a generic union is made per
        // argument (`Maybe(U8).None` is not `Maybe(U16).None`).
        // 4883 -> 4494, 2026-11-11: names are interned once per check (`symbols.rs`): each file's spellings are charged once, and a declaration is found through a symbol index instead of string comparisons.
        // 4528 -> 4530, 2026-11-15: a union may hold two instances of one case (`Maybe(Maybe(Point))`), so `when` arms and tests name a case by its instance (`sums.rs`, `body.rs`).
        // 4530 -> 4555, 2026-11-21: a kept instance of a generic union keeps its own cases too,
        // made if no body built them (`Slot(Small)` named only in a signature), so another module
        // can read its form (`modules.rs`, `compact_instances`).
        // 4555 -> 4575, 2026-11-22: a module keeps the instances only its own bodies name, after its
        // interface's, so a body-only domain lowers; importers still see only the interface.
        // 4530 -> 4618, 2026-11-21: the fixture's marker field is an array, `[Marker; 1]`.
        // 4618 -> 4628, 2026-11-22: a field's or parameter's claim begins with `where`, two
        // bytes longer than `and`.
        // 4628 + 45 -> 4673, 2026-11-28: the two lines above merged with the two before them.
        // (4673, 16) -> (4678, 16), 2026-11-28: a summary records the ranges of a record argument's numbers.
        // (4678, 16) -> (4601, 16), 2026-12-13: a number's interval and facts are found by its
        // identity, and a narrowing follows only the facts of what it changed (`scalars.rs`).
        // (4601, 16) -> (4581, 16), 2026-12-17: the call graph shares the names in scope instead
        // of copying them for each expression (`calls.rs`, `Scopes`).
        // (4581, 16) -> (4611, 16), 2026-12-17: locals are found by name through an index, not by searching
        // them all (`state.rs`, `Names`).
        // (4611, 16) -> (4614, 16), 2026-12-20: each statement is followed by a task that ends the
        // locals holding loans that nothing after it reads (`liveness.rs`), one unit of work each.
        ("schemas", parse(SCHEMAS), &[][..], (4614, 16)),
        // 2262 -> 2313: an importer copies the library's accessors (G4) and reads a plain
        // accessor of an imported type as its field.
        // 2313 -> 2264, 2026-11-04: the imported library has two fewer schemas (see "schemas").
        // 2264 -> 2242, 2026-11-05: `fact_edges` index (see "schemas").
        // 2260 -> 2284, 2026-11-11: payload-free cases of generic unions per argument (see "schemas").
        // 2242 -> 2260, 2026-11-11: interning (see "schemas"); this small client pays nearly as
        // much to intern its names as its few lookups save.
        // 2314 -> 2315, 2026-11-21: the library's generic union keeps its own cases (see "schemas").
        // 2315 -> 2327, 2026-11-22: the client keeps the instances its own bodies name (the
        // library's bodies still cost it nothing; see `source_modules.rs`).
        // 2314 -> 2320, 2026-11-21: the imported library's `[Marker; 1]` field (see "schemas").
        // 2327 + 10 -> 2337, 2026-11-28: the two lines above merged.
        // (2337, 7) -> (2342, 7), 2026-11-28: a summary records the ranges of a record argument's numbers.
        // (2342, 7) -> (2273, 7), 2026-12-13: intervals and facts by identity (see "schemas").
        // (2273, 7) -> (2254, 7), 2026-12-17: shared scopes in the call graph (see "schemas").
        // (2254, 7) -> (2285, 7), 2026-12-17: locals by name (see "schemas").
        // (2285, 7) -> (2268, 7), 2026-12-19: merged with `lib.ops use Add`, names taken from a module.
        // (2268, 7) -> (2269, 7), 2026-12-20: a task after each statement ends unread loans (see "schemas").
        ("client", parse(CLIENT), &[&library][..], (2269, 7)),
    ] {
        let work = minimum(&source, dependencies, false, None);
        let flow = minimum(&source, dependencies, true, None);
        assert_eq!((work, flow), expected, "{name}");
        for (is_flow, limit) in [(false, work), (true, flow)] {
            assert!(run(&source, dependencies, budget(is_flow, limit)).is_ok());
            assert_eq!(
                run(&source, dependencies, budget(is_flow, limit - 1)).unwrap_err(),
                SourceCheckError::Budget
            );
        }
    }
}

#[test]
fn schema_error_budget_thresholds_are_frozen() {
    // 332 -> 362, 506 -> 529, 380 -> 423, 2026-11-11: names are interned once per check (`symbols.rs`): each file's spellings are charged once, and a declaration is found through a symbol index instead of string comparisons; these small files pay to
    // intern every name before the error is found.
    for (name, text, expected, expected_work) in [
        (
            "constraint",
            BAD_CONSTRAINT.to_owned(),
            SourceCheckError::UnknownName,
            374,
        ),
        (
            "type_before_constraint",
            format!("{BAD_CONSTRAINT}Box(element) has value element\nLate has value Box()\n"),
            SourceCheckError::Type,
            533,
        ),
        (
            "duplicate_before_constraint",
            format!("{BAD_CONSTRAINT}Late has value in 0 to 16, value in 0 to 16\n"),
            SourceCheckError::Duplicate,
            435,
        ),
    ] {
        let source = parse(&text);
        let work = minimum(&source, &[], false, Some(expected));
        assert_eq!(work, expected_work, "{name}");
        assert_eq!(
            run(&source, &[], budget(false, work)).unwrap_err(),
            expected
        );
        assert_eq!(
            run(&source, &[], budget(false, work - 1)).unwrap_err(),
            SourceCheckError::Budget
        );
    }
}
