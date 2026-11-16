use typecheck::{CheckedSourceModule, Limits, SourceCheckError, check_module};

fn check(
    name: &str,
    text: &str,
    dependencies: &[&CheckedSourceModule],
) -> Result<CheckedSourceModule, SourceCheckError> {
    let source = parser::parse_strict(text).expect("valid syntax");
    check_module(name, &source, dependencies, Limits::default())
}

const COMPONENTS: &str = "\
Left has
    left(self) in 0 to 9: return 1
Right has
    right(self) in 0 to 9: return 2
Arithmetic has Left and Right
";

#[test]
fn local_composition_installs_default_methods_and_satisfies_component_bounds() {
    let source = format!(
        "{COMPONENTS}\
#unrestricted
Value is in 0 to 9
Value has Arithmetic
LeftBox(element has Left) has item element
RightBox(element has Right) has item element
Nested(element has Arithmetic) has item LeftBox(element)
left_bound(value Value) LeftBox(Value): LeftBox(item: value)
right_bound(value Value) RightBox(Value): RightBox(item: value)
"
    );
    let checked = check("local", &source, &[]).unwrap();
    let names: Vec<_> = checked
        .checked()
        .functions
        .iter()
        .map(|f| f.name.as_str())
        .collect();
    assert!(names.contains(&"Value.left"));
    assert!(names.contains(&"Value.right"));
}

#[test]
fn imported_composition_imports_its_component_closure() {
    let library = check("lib.ops", COMPONENTS, &[]).unwrap();
    let client = "\
use lib.ops Arithmetic
#unrestricted
Value is in 0 to 9
Value has Arithmetic
";
    let checked = check("app", client, &[&library]).unwrap();
    let names: Vec<_> = checked
        .checked()
        .functions
        .iter()
        .map(|f| f.name.as_str())
        .collect();
    assert!(names.contains(&"Value.left"));
    assert!(names.contains(&"Value.right"));
}

#[test]
fn diamond_composition_deduplicates_component_methods() {
    let source = "\
Base has
    base(self) in 0 to 9: return 1
Left has Base
Right has Base
Both has Left and Right
#unrestricted
Value is in 0 to 9
Value has Both and Base
";
    let checked = check("diamond", source, &[]).unwrap();
    assert_eq!(
        checked
            .checked()
            .functions
            .iter()
            .filter(|f| f.name == "Value.base")
            .count(),
        1
    );
}

#[test]
fn cycles_applied_compositions_missing_methods_and_ambiguous_defaults_fail() {
    for (source, error) in [
        ("A has B\nB has A\n", SourceCheckError::Type),
        ("A has B\nB has C\nC has B\n", SourceCheckError::Type),
        ("Composite has Missing\n", SourceCheckError::UnknownName),
        (
            "Base(item) has\n    get(self) item\nComposite has Base(0)\n",
            SourceCheckError::Unsupported,
        ),
        (
            "Base(item) has\n    get(self) item\nComposite has Base\n",
            SourceCheckError::Unsupported,
        ),
        (
            "Required has\n    required(self)\nComposite has Required\n#unrestricted\nValue is in 0 to 9\nValue has Composite\n",
            SourceCheckError::MissingBody,
        ),
        (
            "Left has\n    same(self) in 0 to 9: return 1\nRight has\n    same(self) in 0 to 9: return 2\nBoth has Left and Right\n#unrestricted\nValue is in 0 to 9\nValue has Both\n",
            SourceCheckError::Duplicate,
        ),
    ] {
        assert_eq!(check("invalid", source, &[]).err(), Some(error), "{source}");
    }
}

#[test]
fn a_concrete_provider_can_override_a_composed_default() {
    let source = format!(
        "{COMPONENTS}\
#unrestricted
Value is in 0 to 9
Value has Arithmetic
    left(self) in 0 to 9: 3
"
    );
    let checked = check("override", &source, &[]).unwrap();
    let left: Vec<_> = checked
        .checked()
        .functions
        .iter()
        .filter(|function| function.name == "Value.left")
        .collect();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].provided_by, None);
    assert_eq!(
        checked
            .checked()
            .functions
            .iter()
            .find(|f| f.name == "Value.right")
            .unwrap()
            .provided_by
            .as_deref(),
        Some("Right")
    );
}

#[test]
fn an_imported_provider_keeps_its_transitive_bounds_without_reimporting_the_composite() {
    let ops = check("lib.ops", COMPONENTS, &[]).unwrap();
    let provider = check(
        "lib.value",
        "use lib.ops Arithmetic\n#unrestricted\nValue is in 0 to 9\nValue has Arithmetic\n",
        &[&ops],
    )
    .unwrap();
    check(
        "app",
        "use lib.ops Left\nuse lib.value Value\nBox(element has Left) has item element\nhold(v Value) Box(Value): Box(item: v)\n",
        &[&ops, &provider],
    ).unwrap();
}
