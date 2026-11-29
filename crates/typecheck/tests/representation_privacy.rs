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
        "use demo.representation Public\n{ADDRESS}{}",
        read("read", "Public")
    );
    accepts("app.public", &client, &[&library]);
}

#[test]
fn an_accepted_read_makes_a_value_of_a_type_with_private_fields() {
    let library = library();
    for target in ["Region", "Account"] {
        let client = format!(
            "use demo.representation {target}\n{ADDRESS}{}",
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
        "use demo.representation Address, Region\n\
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
        "use demo.representation Region\n{ADDRESS}\
         Phantom(element) has stamp in 0 to 16\n{}",
        read("read", "Phantom(Region)")
    );
    accepts("app.phantom", &client, &[&library]);
}

#[test]
fn already_owned_private_children_still_move_exactly_once() {
    let library = library();
    let declarations = "use demo.representation Region\n\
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
        "use other.library Address, Parcel\n\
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
        "use demo.representation Region\n\
         Left has child Region\n\
         forward(region Region) Region: return region\n",
        &[&library],
    );
    let right = accepts(
        "graph.right",
        "use demo.representation Region\n\
         Right has child Region\n\
         forward(region Region) Region: return region\n",
        &[&library],
    );
    drop(library);
    accepts(
        "graph.valid",
        "use graph.left Left, forward
use graph.right Right
roundtrip(left Left) Right:
    Left(child) := left
    return Right(child: forward(child))
",
        &[&left, &right],
    );
}

#[test]
fn manual_source_erasure_cannot_publish_a_public_replacement_layout() {
    let text = "Secret has
    #private
    key in 0 to 16
    stamp in 0 to 16
";
    for mutation in 0..6 {
        let mut source = parser::parse_strict(text).unwrap();
        let body_start = text.find("has").unwrap();
        let shortened_body = source
            .span_table
            .insert(ast::Span::new(body_start, body_start + 3));
        let shortened_item = source.span_table.insert(ast::Span::new(0, body_start + 3));
        let ast::Item::Type(declaration) = &mut source.items[0].value else {
            unreachable!()
        };
        let ast::TypeBody::Has(members) = &mut declaration.body.value else {
            unreachable!()
        };
        match mutation {
            0 => {
                let ast::TypeMember::Binding(field) = &mut members[0].value else {
                    unreachable!()
                };
                field.attributes.clear();
            }
            1 => {
                members.remove(0);
            }
            2 => members.clear(),
            3 => members.reverse(),
            4 | 5 => {
                members.clear();
                declaration.body.span_id = shortened_body;
            }
            _ => unreachable!(),
        }
        if mutation == 5 {
            source.items[0].span_id = shortened_item;
        }
        assert_eq!(
            check_module("lib", &source, &[], Limits::default()).unwrap_err(),
            SourceCheckError::Malformed,
            "mutation {mutation}"
        );
    }
}

fn widen_span(source: &mut ast::SourceFile, id: ast::SpanId, end: usize) -> ast::SpanId {
    let start = source.span_table.get(id).start();
    source.span_table.insert(ast::Span::new(start, end))
}

fn hide_last_field_in_annotation(source: &mut ast::SourceFile, depth: u8) {
    let item = source.items.last().unwrap();
    let ast::Item::Type(declaration) = &item.value else {
        unreachable!()
    };
    let ast::TypeBody::Has(members) = &declaration.body.value else {
        unreachable!()
    };
    let ast::TypeMember::Binding(field) = &members[0].value else {
        unreachable!()
    };
    let mut annotation = field.annotation.clone().unwrap();
    let end = source.span_table.get(declaration.body.span_id).end();
    let member = members[0].span_id;
    let member = widen_span(source, member, end);
    annotation.span_id = widen_span(source, annotation.span_id, end);
    match &mut annotation.value {
        ast::Annotation::Domain { domain, .. } => {
            if depth >= 1 {
                domain.span_id = widen_span(source, domain.span_id, end);
            }
            if depth >= 2 {
                domain.base.span_id = widen_span(source, domain.base.span_id, end);
            }
        }
        ast::Annotation::Expression(expression) => {
            if depth >= 1 {
                expression.span_id = widen_span(source, expression.span_id, end);
            }
            if depth >= 2 {
                let ast::Expr::Call { arguments, .. } = &mut expression.value else {
                    unreachable!()
                };
                arguments.span_id = widen_span(source, arguments.span_id, end);
            }
        }
        _ => unreachable!(),
    }
    let ast::Item::Type(declaration) = &mut source.items.last_mut().unwrap().value else {
        unreachable!()
    };
    let ast::TypeBody::Has(members) = &mut declaration.body.value else {
        unreachable!()
    };
    members.truncate(1);
    members[0].span_id = member;
    let ast::TypeMember::Binding(field) = &mut members[0].value else {
        unreachable!()
    };
    field.annotation = Some(annotation);
}

#[test]
fn widened_annotation_wrappers_cannot_swallow_a_private_field() {
    for text in [
        "Secret has
    stamp in 0 to 16
    #private
    key in 0 to 16
",
        "Marker has
Box(element) has value element
Secret has
    stamp Box(Marker)
    #private
    key in 0 to 16
",
    ] {
        for depth in 0..3 {
            let mut source = parser::parse_strict(text).unwrap();
            hide_last_field_in_annotation(&mut source, depth);
            assert_eq!(
                check_module("lib", &source, &[], Limits::default()).unwrap_err(),
                SourceCheckError::Malformed,
                "depth {depth}: {text}"
            );
        }
    }
}

#[test]
fn field_fidelity_preserves_comments_without_erasing_private_boundaries() {
    let library = accepts(
        "commented",
        "Secret has
    -- field prefix
    #private
    -- literal punctuation: #private, has, as
    key in 0 to 16
    -- between fields
    stamp in 0 to 16
    -- trailing comment
make(key in 0 to 16) Secret: return Secret(key: key, stamp: 0)
-- EOF comment without a newline: #private",
        &[],
    );
    rejects(
        "app.comment",
        "use commented Secret\nforge() Secret: return Secret(key: 0, stamp: 0)\n",
        &[&library],
        SourceCheckError::Privacy,
    );
}

#[test]
fn a_read_out_of_memory_needs_the_acceptance() {
    let library = library();
    let client = format!(
        "use demo.representation Public\n{ADDRESS}\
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
