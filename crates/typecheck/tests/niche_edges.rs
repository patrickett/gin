//! The edges of the niche rule: which value each other member takes, what a nested union can
//! still use, signed ranges, and pointers.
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
MaybeByte is .Found(at @Byte) or .Missing
MaybePlayer is .Found(at @Player) or .Missing
#unrestricted
Wide is in 0 to 18446744073709551615
EightMore is .Found(at @Wide) or .A or .B or .C or .D or .E or .F or .G or .H
NineMore is .Found(at @Wide) or .A or .B or .C or .D or .E or .F or .G or .H or .I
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
    // `Five` fills its byte to 255, so `.X` goes below, from the bottom: 0. A pointer's
    // `.Missing` is 0 the same way: C's `NULL`.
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
fn a_pointer_is_never_null_so_missing_is_null() {
    // A pointer holds an address of at least its pointee's alignment: `.Missing` takes 0.
    for ty in ["MaybeByte", "MaybePlayer"] {
        size_is(ty, 8);
        assert_eq!(niche_values(ty), [I256::from(0)], "{ty}");
    }
    size_is("Slot(@Byte)", 8);
}

#[test]
fn a_pointer_spares_every_address_below_its_alignment() {
    // `@Wide` is 8-aligned: the eight values 0 to 7 are never an address.
    size_is("EightMore", 8);
    assert_eq!(
        niche_values("EightMore"),
        (0..8).map(I256::from).collect::<Vec<_>>()
    );
    size_is("NineMore", 16);
}

#[test]
fn a_union_over_a_pointer_to_a_type_parameter_has_a_size_once_made() {
    // Inside the generic function the pointee's alignment is not known yet.
    assert_eq!(
        file("width(e element) in 1 to 64: #size(Slot(@element))").err(),
        Some(SourceCheckError::Unsupported)
    );
    file("made() in 8 to 8: #size(Slot(@Byte))").unwrap();
}

#[test]
fn a_number_becomes_a_pointer_only_where_it_is_an_address() {
    let cast = |parameter: &str, pointee: &str| {
        file(&format!(
            "to_pointer(n {parameter}) @{pointee}: #unchecked(n as @{pointee})"
        ))
        .map(|_| ())
    };
    assert_eq!(cast("in 0 to 100", "Byte"), Err(SourceCheckError::Type));
    cast("in 1 to 100", "Byte").unwrap();
    // `@Wide` is 8-aligned: 1 to 7 are not addresses of it either.
    assert_eq!(cast("in 1 to 100", "Wide"), Err(SourceCheckError::Type));
    cast("in 8 to 100", "Wide").unwrap();
    // A guard shows it.
    file("to_pointer(n in 0 to 100) @Byte:\n    when n is in 1 to 100 then return #unchecked(n as @Byte)\n    return #unchecked(1 as @Byte)").unwrap();
    // A type parameter's alignment is not known where the cast is checked.
    assert_eq!(
        file("to_pointer(item element, n in 8 to 100) @element: #unchecked(n as @element)")
            .map(|_| ()),
        Err(SourceCheckError::Unsupported)
    );
}

#[test]
fn a_generic_union_made_with_arguments_has_a_layout_in_the_file() {
    // `Slot(@Byte)` lists `Slot`'s members written with `element`; a file whose code makes
    // them with `@Byte` holds those, and lays them out.
    let file = file(
        "make(n in 0 to 9) Slot(@Byte):\n    when n is in 1 to 9 then return .Full(#unchecked(n as @Byte))\n    .Vacant",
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
