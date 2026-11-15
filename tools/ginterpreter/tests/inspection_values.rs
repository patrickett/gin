use ginterpreter::check::check_text;
use ginterpreter::inspect::value_of_function;

#[test]
fn values_use_the_successfully_checked_document() {
    let source: String = (0..1500)
        .map(|index| format!("f{index}() in 0 to 9: {}\n", index % 10))
        .collect();
    let checked = check_text("large.gin", &source);
    assert!(checked.complete());
    let value = value_of_function(&checked, "f1499").expect("the checked function has a value");
    assert_eq!(value["known"], true);
    assert_eq!(value["display"], "9");
}

#[test]
fn values_keep_nested_record_field_names() {
    let source = "Reading has value in 0 to 9\nEnvelope has reading Reading\n\
        read() Envelope: Envelope(reading: Reading(value: 5))\n";
    let checked = check_text("records.gin", source);
    assert!(checked.complete());
    let value = value_of_function(&checked, "read").unwrap();
    assert_eq!(value["known"], true);
    assert_eq!(value["display"], "Envelope(reading: Reading(value: 5))");
    assert_eq!(value["value"]["fields"][0]["name"], "reading");
    assert_eq!(
        value["value"]["fields"][0]["value"]["fields"][0]["name"],
        "value"
    );
}
