//! Who may build a value of a type with private fields, and what an accepted read out of raw
//! memory may make: direct source checking, not execution.
use typecheck::{CheckedSourceModule, Limits, SourceCheckError, check_module};

const LIBRARY: &str = include_str!("../examples/representation-library.gin");
const CLIENT: &str = include_str!("../examples/representation-client.gin");

fn compile(
    name: &str,
    text: &str,
    dependencies: &[&CheckedSourceModule],
) -> Result<CheckedSourceModule, SourceCheckError> {
    let source = parser::parse_strict(text).expect("strict source syntax");
    let before = source.clone();
    let result = check_module(name, &source, dependencies, Limits::default());
    assert_eq!(
        source, before,
        "checking must not change the source snapshot"
    );
    result
}

fn accepts(name: &str, text: &str, dependencies: &[&CheckedSourceModule]) -> CheckedSourceModule {
    compile(name, text, dependencies).unwrap_or_else(|error| panic!("{error:?}\n{text}"))
}

fn rejects(
    name: &str,
    text: &str,
    dependencies: &[&CheckedSourceModule],
    expected: SourceCheckError,
) {
    assert_eq!(
        compile(name, text, dependencies).unwrap_err(),
        expected,
        "{text}"
    );
}

fn library() -> CheckedSourceModule {
    accepts("demo.representation", LIBRARY, &[])
}

const ADDRESS: &str = "#unrestricted\nAddress is in 0 to 18446744073709551615\n";

/// `name(address Address) target`: the value of type `target` read out of memory at `address`.
fn read(name: &str, target: &str) -> String {
    format!(
        "#unchecked\n{name}(address Address) {target}:\n    region: address as mut [{target}; 1]\n    return deref region.[0]\n"
    )
}

#[test]
fn defining_reconstruction_and_existing_owned_transfers_are_supported() {
    let library = library();
    let client = accepts("app.client", CLIENT, &[&library]);
    assert_eq!(library.checked().functions.len(), 5);
    assert_eq!(client.checked().functions.len(), 4);
}

#[test]
fn foreign_fully_public_reconstruction_is_supported() {
    let library = library();
    let client = format!(
        "demo.representation use Public\n{ADDRESS}{}",
        read("read", "Public")
    );
    accepts("app.public", &client, &[&library]);
}

#[test]
fn an_accepted_read_makes_a_value_of_a_type_with_private_fields() {
    let library = library();
    for target in ["Region", "Account"] {
        let client = format!(
            "demo.representation use {target}\n{ADDRESS}{}",
            read("forge", target)
        );
        accepts("app.forge", &client, &[&library]);
    }
}

#[test]
fn private_construction_still_rejects_while_existing_values_can_be_wrapped() {
    let library = library();
    rejects(
        "app.construct",
        "demo.representation use Address, Region\n\
         forge(address Address) Region: return Region(address: address)\n",
        &[&library],
        SourceCheckError::Privacy,
    );
    accepts("app.wrap", CLIENT, &[&library]);
}

#[test]
fn an_unused_type_argument_is_not_an_embedded_private_representation() {
    let library = library();
    let client = format!(
        "demo.representation use Region\n{ADDRESS}\
         Phantom(element) has stamp in 0 to 16\n{}",
        read("read", "Phantom(Region)")
    );
    accepts("app.phantom", &client, &[&library]);
}

#[test]
fn already_owned_private_children_still_move_exactly_once() {
    let library = library();
    let declarations = "demo.representation use Region\n\
                        Outer has inner Region\n";
    let duplicate = format!(
        "{declarations}bad(region Region) (Outer, Outer):
    first: Outer(inner: region)
    return (first, Outer(inner: region))
"
    );
    rejects(
        "app.duplicate",
        &duplicate,
        &[&library],
        SourceCheckError::UseAfterMove,
    );
    let dropped = format!("{declarations}bad(region Region): return\n");
    rejects(
        "app.drop",
        &dropped,
        &[&library],
        SourceCheckError::Unconsumed,
    );
}

#[test]
fn display_names_and_type_renaming_do_not_grant_authority() {
    let renamed = LIBRARY
        .replace("Region", "Parcel")
        .replace("Account", "Ledger");
    let library = accepts("other.library", &renamed, &[]);
    rejects(
        "app.renamed",
        "other.library use Address, Parcel\n\
         forge(address Address) Parcel: return Parcel(address: address)\n",
        &[&library],
        SourceCheckError::Privacy,
    );
    let client = CLIENT
        .replace("demo.representation", "other.library")
        .replace("Region", "Parcel");
    accepts("app.normal", &client, &[&library]);
}

#[test]
fn private_values_cross_source_drop_reexport_and_diamond_compaction() {
    let library = library();
    let left = accepts(
        "graph.left",
        "demo.representation use Region\n\
         Left has child Region\n\
         forward(region Region) Region: return region\n",
        &[&library],
    );
    let right = accepts(
        "graph.right",
        "demo.representation use Region\n\
         Right has child Region\n\
         forward(region Region) Region: return region\n",
        &[&library],
    );
    drop(library);
    accepts(
        "graph.valid",
        "graph.left use Left, forward
graph.right use Right
roundtrip(left Left) Right:
    left is Left(child)
    return Right(child: forward(child))
",
        &[&left, &right],
    );
}

#[test]
fn field_fidelity_preserves_comments_without_erasing_private_boundaries() {
    let library = accepts(
        "commented",
        "Secret has
    -- field prefix
    -- literal punctuation: _key, has, as
    _key in 0 to 16
    -- between fields
    stamp in 0 to 16
    -- trailing comment
make(key in 0 to 16) Secret: return Secret(_key: key, stamp: 0)
-- EOF comment without a newline: _key",
        &[],
    );
    rejects(
        "app.comment",
        "commented use Secret\nforge() Secret: return Secret(_key: 0, stamp: 0)\n",
        &[&library],
        SourceCheckError::Privacy,
    );
}

#[test]
fn a_read_out_of_memory_needs_the_acceptance() {
    let library = library();
    let client = format!(
        "demo.representation use Public\n{ADDRESS}\
         read(address Address) Public:\n    region: address as mut [Public; 1]\n    return deref region.[0]\n"
    );
    rejects(
        "app.unaccepted",
        &client,
        &[&library],
        SourceCheckError::MissingAcceptance,
    );
    let forge = client.replace("Public", "Region");
    rejects(
        "app.unaccepted",
        &forge,
        &[&library],
        SourceCheckError::MissingAcceptance,
    );
}
