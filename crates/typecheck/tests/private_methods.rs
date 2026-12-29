//! A method whose name starts with `_`: callable only inside the module that declares its type.
//!
//! A private method is not exported with the type, so an importer cannot resolve it; the module
//! itself calls it as any method.
use typecheck::{CheckedSourceModule, Limits, SourceCheckError, check_module};

fn check(
    name: &str,
    text: &str,
    dependencies: &[&CheckedSourceModule],
) -> Result<CheckedSourceModule, SourceCheckError> {
    let source = parser::parse_strict(text).expect("valid syntax");
    check_module(name, &source, dependencies, Limits::default())
}

const LIBRARY: &str = "\
#unrestricted
Counter has
    value in 0 to 9

    _bumped(self) in 0 to 9: return 5

    public(self) in 0 to 9: return self._bumped
";

fn library() -> CheckedSourceModule {
    check("case.counters", LIBRARY, &[]).expect("the library checks")
}

#[test]
fn a_private_method_is_callable_inside_its_module() {
    let checked = check(
        "case.inside",
        &format!("{LIBRARY}\nuse_it(c Counter) in 0 to 9: return c._bumped\n"),
        &[],
    );
    assert!(checked.is_ok(), "{:?}", checked.err());
}

#[test]
fn a_public_method_is_callable_from_an_importer() {
    let client = "case.counters use Counter\nread(c Counter) in 0 to 9: return c.public\n";
    let checked = check("case.client", client, &[&library()]);
    assert!(checked.is_ok(), "{:?}", checked.err());
}

#[test]
fn a_private_method_is_not_callable_from_an_importer() {
    for call in ["c._bumped", "c._bumped()", "Counter._bumped(c)"] {
        let client =
            format!("case.counters use Counter\nread(c Counter) in 0 to 9: return {call}\n");
        assert!(
            check("case.client", &client, &[&library()]).is_err(),
            "{call}"
        );
    }
}

/// The private method is hidden from the signature list an importer sees, too.
#[test]
fn a_private_method_is_marked_in_the_published_signature() {
    let module = library();
    let functions = &module.checked().functions;
    let find = |name: &str| functions.iter().find(|f| f.name == name).expect(name);
    assert!(find("Counter._bumped").private);
    assert!(!find("Counter.public").private);
}

const SECRET: &str = "_secret() in 0 to 9: 3\nshown() in 0 to 9: _secret()\n";

#[test]
fn a_private_function_is_not_callable_from_an_importer() {
    let library = check("case.lib", SECRET, &[]).expect("the library checks");
    for client in [
        "case.lib use _secret\nread() in 0 to 9: _secret()\n",
        "read() in 0 to 9: case.lib._secret()\n",
    ] {
        assert!(
            check("case.client", client, &[&library]).is_err(),
            "{client}"
        );
    }
    let client = "case.lib use shown\nread() in 0 to 9: shown()\n";
    assert!(check("case.client", client, &[&library]).is_ok());
}
