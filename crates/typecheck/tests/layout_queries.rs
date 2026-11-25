//! `#size(T)` and `#alignment(T)` are numbers known at check time: a domain takes the fewest whole
//! machine bytes its range needs, a record places its fields in order on their alignments.
use typecheck::{
    Limits, SourceCheckError, SourceType, SumEncoding, check_file, layout_in_file,
    sum_layout_in_file,
};

fn check(text: &str) -> Result<(), SourceCheckError> {
    let source = parser::parse_strict(text).expect("strict source syntax");
    check_file(&source, Limits::default()).map(|_| ())
}

const TYPES: &str = "\
#unrestricted
Byte is in 0 to 255
#unrestricted
Short is in 0 to 65535
#unrestricted
Word is in -2147483648 to 2147483647
#unrestricted
Wide is in 0 to 18446744073709551615
#unrestricted
Mixed has
    small Byte
    wide Wide
    short Short

";

fn with(tail: &str) -> String {
    format!("{TYPES}{tail}\n")
}

#[test]
fn a_domain_takes_the_bytes_its_range_needs() {
    check(&with("a() in 1 to 1: return #size(Byte)")).unwrap();
    check(&with("b() in 2 to 2: return #size(Short)")).unwrap();
    check(&with("c() in 4 to 4: return #size(Word)")).unwrap();
    check(&with("d() in 8 to 8: return #size(Wide)")).unwrap();
}

#[test]
fn a_domain_is_aligned_to_its_size() {
    check(&with("a() in 4 to 4: return #alignment(Word)")).unwrap();
    check(&with("b() in 1 to 1: return #alignment(Byte)")).unwrap();
}

#[test]
fn a_record_places_its_fields_largest_alignment_first_and_rounds_up() {
    // Wide at 0, Short at 8, Byte at 10, rounded up to a multiple of 8; in declared order the
    // byte first would pad 7 before Wide and take 24.
    check(&with("a() in 16 to 16: return #size(Mixed)")).unwrap();
    check(&with("b() in 8 to 8: return #alignment(Mixed)")).unwrap();
}

#[test]
fn the_number_is_exact() {
    assert_eq!(
        check(&with("a() in 2 to 2: return #size(Byte)")),
        Err(SourceCheckError::Type)
    );
}

#[test]
fn a_pointer_is_a_register() {
    check(&with("a() in 8 to 8: return #size(@Byte)")).unwrap();
}

#[test]
fn a_type_parameter_is_some_positive_number() {
    check(&with(
        "Cell(element) has\n    value element\n\n    width() in 1 to 4611686018427387904: return #size(element)\n",
    ))
    .unwrap();
    // ... and not one in particular.
    assert_eq!(
        check(&with(
            "Cell(element) has\n    value element\n\n    width() in 8 to 8: return #size(element)\n"
        )),
        Err(SourceCheckError::Type)
    );
}

// Sums: only the members a type admits take space. A member is told apart by a niche (values its
// one data-carrying member never holds), else by a tag numbering the members, stored first.

const SUMS: &str = "\
#unrestricted
Small is in 0 to 200
#unrestricted
Failure is .Overflow or .DivideByZero
#unrestricted
Detailed is .Overflow or .Report(first Wide, second Wide)
#unrestricted
ByteResult is Byte or Failure
#unrestricted
MaybeSmall is Small or .Unknown
#unrestricted
WideResult is Wide or Failure
#unrestricted
MixedOrEmpty is Mixed or .Empty
#unrestricted
Slot(element) is .Vacant or .Full(element)
#unrestricted
Exit is .Fine = 0 or .Bad = 1 or .Worse = 300
#unrestricted
Level is .Debug = 'debug' or .Info = 'info'
#unrestricted
Index is in 0 to 4000000000
#unrestricted
Located has
    position Index
    hash Wide
#unrestricted
Tail has
    hash Wide
    position Index
#unrestricted
LocatedResult is Located or .Failed(code Short)
#unrestricted
TailResult is Tail or .Failed(code Short)
#unrestricted
LocatedReport is Located or .Report(first Wide, second Wide)
#unrestricted
SmallOrData is Small or .Data(value Short)

";

fn with_sums(tail: &str) -> String {
    format!("{TYPES}{SUMS}{tail}\n")
}

fn size_is(ty: &str, size: u64, alignment: u64) {
    let source = with_sums(&format!(
        "s() in {size} to {size}: return #size({ty})\na() in {alignment} to {alignment}: return #alignment({ty})"
    ));
    check(&source)
        .unwrap_or_else(|error| panic!("#size({ty}) is not {size}/{alignment}: {error:?}"));
}

#[test]
fn a_sum_of_members_without_data_is_its_tag() {
    size_is("Failure", 1, 1);
}

#[test]
fn integer_discriminants_are_the_stored_tag() {
    // 0 to 300 needs two bytes; the values are the layout, so they are what is stored.
    size_is("Exit", 2, 2);
    // Text values are not stored: the members are numbered.
    size_is("Level", 1, 1);
}

#[test]
fn a_tag_comes_first_and_each_member_sits_on_its_own_alignment() {
    // Byte uses all 256 values: tag at 0, Byte at 1.
    size_is("ByteResult", 2, 1);
    // Tag at 0, Wide at 8.
    size_is("WideResult", 16, 8);
    // Tag at 0, the 16-byte record at 8.
    size_is("MixedOrEmpty", 24, 8);
}

#[test]
fn only_admitted_members_take_space() {
    // `Detailed.Report` carries 16 bytes; a union admitting only `Detailed.Overflow` does not
    // reserve them.
    size_is("Detailed", 24, 8);
    // A result list can name one case of a union; only that case takes space. `#size` cannot
    // name such a list, so the layout is read from the checked function's result.
    let source = parser::parse_strict(&with_sums(
        "narrow(n Byte) Byte or Detailed.Overflow: return n",
    ))
    .expect("strict source syntax");
    let file = check_file(&source, Limits::default()).unwrap();
    let narrow = file.functions.iter().find(|f| f.name == "narrow").unwrap();
    assert!(matches!(narrow.result, SourceType::Sum { .. }));
    assert_eq!(layout_in_file(&file, narrow.result), Some((2, 1)));
}

#[test]
fn a_niche_tells_members_apart_without_a_tag() {
    // `Small` never holds 201 to 255, so `.Unknown` is one of those values.
    size_is("MaybeSmall", 1, 1);
    // ... and so for a generic member made with it.
    size_is("Slot(Small)", 1, 1);
    // `Byte` has no value to spare: a tag.
    size_is("Slot(Byte)", 2, 1);
}

#[test]
fn a_sum_inside_a_member_spares_the_values_its_tag_or_niche_leaves() {
    // The inner niche holds `.Vacant` as 201; 202 to 255 remain for the outer `.Vacant`.
    size_is("Slot(Slot(Small))", 1, 1);
    // The inner tag uses 0 and 1 of its byte.
    size_is("Slot(Slot(Byte))", 2, 1);
    size_is("Slot(ByteResult)", 2, 1);
}

#[test]
fn other_members_carry_data_beside_the_niche() {
    // `.Failed` sits after the niche in `position`, inside the 16-byte record.
    size_is("LocatedResult", 16, 8);
    // ... or before it, when the niche comes later.
    size_is("TailResult", 16, 8);
    // 16 bytes cannot avoid the niche: a tag.
    size_is("LocatedReport", 24, 8);
}

#[test]
fn a_niche_no_smaller_than_a_tag_gives_way_to_the_tag() {
    // `.Data` beside the niche in `Small` sits at 2 and ends at 4, as it does after a 1-byte tag.
    size_is("SmallOrData", 4, 2);
    let source = parser::parse_strict(&with_sums(
        "probe(value SmallOrData) SmallOrData: return value",
    ))
    .expect("strict source syntax");
    let file = check_file(&source, Limits::default()).unwrap();
    let probe = file.functions.iter().find(|f| f.name == "probe").unwrap();
    let layout = sum_layout_in_file(&file, probe.result).unwrap();
    assert!(matches!(
        layout.encoding,
        SumEncoding::Tagged {
            bytes: 1,
            values: false
        }
    ));
}

#[test]
fn a_pointer_takes_a_register_of_the_target() {
    let limits = Limits {
        target: typecheck::Target {
            triple: "test-32",
            register_bits: 32,
        },
        ..Limits::default()
    };
    let source = parser::parse_strict(&with(
        "s() in 4 to 4: #size(@Byte)\nprobe(p @Byte) @Byte: p",
    ))
    .expect("strict source syntax");
    let file = check_file(&source, limits).unwrap();
    let probe = file.functions.iter().find(|f| f.name == "probe").unwrap();
    assert_eq!(layout_in_file(&file, probe.result), Some((4, 4)));
}

#[test]
fn a_type_with_no_members_takes_no_bytes() {
    let marker = "#unrestricted\nPlayer has ()\n#unrestricted\nOther has ()\n";
    check(&format!(
        "{marker}s() in 0 to 0: #size(Player)\na() in 1 to 1: #alignment(Player)\n"
    ))
    .unwrap();
    check(&format!("{marker}make() Player: Player\n")).unwrap();
    // A type of its own, unlike `Player is ()`, which names `()`.
    assert_eq!(
        check(&format!("{marker}swap(p Player) Other: p\n")),
        Err(SourceCheckError::Type)
    );
    // It takes no room inside a record.
    check(&with(&format!("{marker}#unrestricted\nTagged has\n    marker Player\n    value Byte\ns() in 1 to 1: #size(Tagged)"))).unwrap();
}
