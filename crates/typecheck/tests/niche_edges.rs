//! The edges of the niche rule: which value each other member takes, what a nested union can
//! still use, and signed ranges.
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
