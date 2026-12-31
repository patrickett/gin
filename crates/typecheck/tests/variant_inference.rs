//! A bare variant where the expected type is only inferred (a generic record's field), and the
//! qualified form on a generic union.
use ast_build::{
    E, Function, Source, bind, case, function, int, name, numbers, record, ret, ret_nothing,
    source, union, within,
};
use typecheck::{Limits, SourceCheckError, SourceCheckFailure, check_file_diagnostic};

fn run(source: &Source) -> Result<(), SourceCheckFailure> {
    check_file_diagnostic(&source.tree(), Limits::default()).map(|_| ())
}

fn slots() -> Source {
    let slot = || name("Slot").call([name("element")]);
    source()
        .with(numbers("Scalar", 0, 9).unrestricted())
        .with(
            union("Slot")
                .over("element")
                .case("Empty", [])
                .case("Full", ["element"]),
        )
        .with(
            record("Buffer")
                .over("element")
                .field("target", slot())
                .field("rest", slot()),
        )
}

/// `make(n Scalar)`
fn make() -> Function {
    function("make").param("n", "Scalar")
}

fn make_of_scalar(generic: &str) -> Function {
    make().gives(name(generic).call([name("Scalar")]))
}

fn accepts(function: Function) {
    let source = slots().with(function);
    if let Err(failure) = run(&source) {
        panic!("{}\n{failure:?}", source.written().text);
    }
}

#[test]
fn a_bare_variant_in_a_generic_record_constructor_infers_the_type_argument() {
    let buffer = || {
        name("Buffer").call_named([
            ("target", case("Full").call([name("n")])),
            ("rest", case("Empty")),
        ])
    };
    accepts(make_of_scalar("Buffer").body([ret(buffer())]));
    accepts(make_of_scalar("Buffer").body([bind("b", buffer()), ret("b")]));
}

#[test]
fn a_qualified_variant_of_a_generic_union_infers_or_explains() {
    let full = |payload: E| name("Slot").dot("Full").call([payload]);
    accepts(make_of_scalar("Slot").body([ret(full(name("n")))]));
    accepts(make_of_scalar("Slot").body([ret(name("Slot").dot("Empty"))]));
    // Negative control: the payload of the wrong type is a `Type` error with a reason.
    let other = name("Other").call_named([("v", int(1))]);
    let failure = run(&slots()
        .with(record("Other").field("v", within(0, 1)))
        .with(make_of_scalar("Slot").body([ret(full(other))])))
    .unwrap_err();
    assert_eq!(failure.error, SourceCheckError::Type);
    // With no expected type there is nothing to read the instance from: said in words.
    let failure =
        run(&slots().with(make().body([bind("s", full(name("n"))), ret_nothing()]))).unwrap_err();
    assert!(failure.explanation.is_some(), "{failure:?}");
}

#[test]
fn a_bare_variant_with_nothing_to_infer_it_from_is_explained() {
    let unexpected = function("make").body([bind("s", "Empty"), ret_nothing()]);
    let failure = run(&slots().with(unexpected)).unwrap_err();
    assert!(failure.explanation.is_some(), "{failure:?}");
}
