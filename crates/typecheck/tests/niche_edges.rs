//! The edges of the niche rule: which value each other member takes, what a nested union can
//! still use, signed ranges, and addresses: an address is a number, so one that is never 0, or
//! never below an alignment, is a range like any other and leaves those values to a union.
use i256::I256;
use typecheck::{
    CheckedSourceFile, Limits, SourceCheckError, SourceType, SumEncoding, SumMemoryLayout,
    check_file, sum_layout_in_file,
};

const SOURCE: &str = "\
#unrestricted
Byte is in 0 to 255
#unrestricted
Five is in 5 to 255
#unrestricted
FiveOrX is Five or .X
#unrestricted
Outer is .Some(value FiveOrX) or .A or .B or .C or .D
#unrestricted
TooMany is .Some(value FiveOrX) or .A or .B or .C or .D or .E
#unrestricted
SignedTop is in -100 to 127
#unrestricted
SignedTopOrX is SignedTop or .X
#unrestricted
Signed is in -100 to 100
#unrestricted
SignedOrX is Signed or .X
#unrestricted
Player has ()
#unrestricted
Address is in 1 to 18446744073709551615
#unrestricted
WideAddress is in 8 to 18446744073709551615
#unrestricted
MaybeAddress is .Found(at Address) or .Missing
#unrestricted
EightMore is .Found(at WideAddress) or .A or .B or .C or .D or .E or .F or .G or .H
#unrestricted
NineMore is .Found(at WideAddress) or .A or .B or .C or .D or .E or .F or .G or .H or .I
Slot(element) is .Vacant or .Full(element)
";

fn file(tail: &str) -> Result<CheckedSourceFile, SourceCheckError> {
    let source = parser::parse_strict(&format!("{SOURCE}{tail}\n")).expect("strict source syntax");
    check_file(&source, Limits::default())
}

fn layout(ty: &str) -> SumMemoryLayout {
    let file = file(&format!("probe(value {ty}) {ty}: value")).unwrap();
    let probe = file.functions.iter().find(|f| f.name == "probe").unwrap();
    assert!(
        matches!(probe.result, SourceType::Sum { .. }),
        "{ty} is a sum"
    );
    sum_layout_in_file(&file, probe.result).unwrap()
}

/// The niche values of the members that do not carry the niche, in member order.
fn niche_values(ty: &str) -> Vec<I256> {
    let layout = layout(ty);
    assert!(
        matches!(layout.encoding, SumEncoding::Niche { .. }),
        "{ty}: {layout:?}"
    );
    (0..layout.members.len())
        .filter_map(|member| layout.niche_value(member))
        .collect()
}

fn size_is(ty: &str, size: u64) {
    file(&format!("s() in {size} to {size}: #size({ty})"))
        .unwrap_or_else(|error| panic!("#size({ty}) is not {size}: {error:?}"));
}

#[test]
fn values_below_the_range_are_taken_from_the_lowest_up() {
    // `Five` fills its byte to 255, so `.X` goes below, from the bottom: 0. An address that is
    // never 0 leaves `.Missing` 0 the same way: C's `NULL`.
    assert_eq!(niche_values("FiveOrX"), [I256::from(0)]);
}

#[test]
fn the_values_a_niche_leaves_free_stay_usable_by_an_enclosing_union() {
    // `FiveOrX` uses 0 and 5 to 255, and leaves 1 to 4: exactly the four `Outer` needs.
    size_is("FiveOrX", 1);
    size_is("Outer", 1);
    assert_eq!(niche_values("Outer"), [1, 2, 3, 4].map(I256::from));
    // A fifth has nowhere to go: a tag.
    size_is("TooMany", 2);
}

#[test]
fn a_signed_range_fills_above_first_then_below() {
    // 127 is the top of a signed byte: `.X` goes below, from the bottom of the byte: -128.
    assert_eq!(niche_values("SignedTopOrX"), [I256::from(-128)]);
    // Room above: `.X` is 101.
    assert_eq!(niche_values("SignedOrX"), [I256::from(101)]);
}

#[test]
fn an_address_that_is_never_null_leaves_null_to_missing() {
    size_is("MaybeAddress", 8);
    assert_eq!(niche_values("MaybeAddress"), [I256::from(0)]);
    size_is("Slot(Address)", 8);
}

#[test]
fn an_address_never_below_an_alignment_spares_every_value_below_it() {
    // `WideAddress` starts at 8: the eight values 0 to 7 are never one.
    size_is("EightMore", 8);
    assert_eq!(
        niche_values("EightMore"),
        (0..8).map(I256::from).collect::<Vec<_>>()
    );
    size_is("NineMore", 16);
}

#[test]
fn a_number_becomes_an_address_only_where_it_is_one() {
    let cast = |parameter: &str| {
        file(&format!("to_address(n {parameter}) Address: n as Address")).map(|_| ())
    };
    assert!(cast("in 0 to 100").is_err());
    cast("in 1 to 100").unwrap();
    // A guard shows it.
    file("to_address(n in 0 to 100) Address:\n    when n is in 1 to 100 then return n as Address\n    return 1 as Address").unwrap();
}

#[test]
fn a_generic_union_made_with_arguments_has_a_layout_in_the_file() {
    // `Slot(Address)` lists `Slot`'s members written with `element`; a file whose code makes
    // them with `Address` holds those, and lays them out.
    let file = file(
        "make(n in 0 to 9) Slot(Address):\n    when n is in 1 to 9 then return .Full(n as Address)\n    .Vacant",
    )
    .unwrap();
    let make = file.functions.iter().find(|f| f.name == "make").unwrap();
    let made = sum_layout_in_file(&file, make.result).expect("a layout");
    assert_eq!(made.size, 8);
    let values: Vec<I256> = (0..made.members.len())
        .filter_map(|member| made.niche_value(member))
        .collect();
    assert_eq!(values, [I256::from(0)]);
}
