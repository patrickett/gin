use super::*;

#[test]
fn repeated_hover_reuses_the_evaluated_inspection() {
    let text = "five() in 0 to 9: 5\n";
    let state = HoverState::new("cache.gin", text);
    let index = LineIndex::new(text);
    assert!(hover(&state, text, &index, 1).is_some());
    let first = state.inspect_named("five").unwrap();
    assert_eq!(first["value"]["display"], "5");
    assert!(hover(&state, text, &index, 2).is_some());
    assert!(std::ptr::eq(first, state.inspect_named("five").unwrap()));
}

#[test]
fn an_edited_document_gets_a_fresh_evaluation() {
    let before = HoverState::new("cache.gin", "five() in 0 to 9: 5\n");
    let after = HoverState::new("cache.gin", "five() in 0 to 9: 7\n");
    assert_eq!(
        before.inspect_named("five").unwrap()["value"]["display"],
        "5"
    );
    assert_eq!(
        after.inspect_named("five").unwrap()["value"]["display"],
        "7"
    );
    assert_eq!(
        before.inspect_named("five").unwrap()["value"]["display"],
        "5"
    );
}

#[test]
fn recovered_declarations_share_the_same_cache_lifetime() {
    let state = HoverState::new(
        "cache.gin",
        "five() in 0 to 9: 5\nbroken() in 0 to 9: missing\n",
    );
    assert!(!state.original.complete());
    let first = state.inspect_named("five").unwrap();
    assert_eq!(first["value"]["display"], "5");
    assert!(std::ptr::eq(first, state.inspect_named("five").unwrap()));
    assert_eq!(state.inspect_named("broken").unwrap()["found"], false);
}

#[test]
fn generated_case_types_remain_inspectable() {
    let state = HoverState::new("cache.gin", "#unrestricted\nChoice is .Full or .Empty\n");
    assert!(state.original.complete());
    let case = state.inspect_named("Choice.Empty").unwrap();
    assert_eq!(case["found"], true);
    assert_eq!(case["kind"], "type");
    assert!(std::ptr::eq(
        case,
        state.inspect_named("Choice.Empty").unwrap()
    ));
}

#[test]
fn parameter_and_local_hovers_omit_binding_origin() {
    let text = "f(x in 0 to 9) in 0 to 9:\n    y := x\n    return y\n";
    let state = HoverState::new("bindings.gin", text);
    assert_eq!(
        state.decls.len(),
        1,
        "expected the function declaration to parse"
    );
    assert_eq!(state.decls[0].params[0].name, "x");
    assert_eq!(state.decls[0].locals[0].1.name, "y");
    let index = LineIndex::new(text);

    let parameter_offset = text.find("x in").unwrap();
    let local_offset = text.rfind("y\n").unwrap();
    let parameter = hover(&state, text, &index, parameter_offset).unwrap();
    let local = hover(&state, text, &index, local_offset).unwrap();
    let parameter = match parameter.contents {
        HoverContents::Markup(markup) => markup.value,
        _ => panic!("expected markdown hover"),
    };
    let local = match local.contents {
        HoverContents::Markup(markup) => markup.value,
        _ => panic!("expected markdown hover"),
    };

    assert_eq!(parameter, "```gin\nx in 0 to 9\n```");
    assert_eq!(local, "```gin\ny\n```");
    assert!(!parameter.contains("parameter"));
    assert!(!local.contains("local"));
}

#[test]
fn trait_hovers_show_fields_or_required_method_signatures() {
    let text = concat!(
        "Record has\n",
        "    value in 0 to 9\n",
        "    required(self) Record\n",
        "\n",
        "Trait has\n",
        "    first(self) Self\n",
        "    provided(self):\n",
        "        return\n",
        "    second(self) Self\n",
        "    third(self) Self\n",
        "    fourth(self) Self\n",
        "    fifth(self) Self\n",
        "    sixth(self) Self\n",
    );
    let state = HoverState::new("traits.gin", text);
    let index = LineIndex::new(text);
    let record = hover(&state, text, &index, text.find("Record").unwrap()).unwrap();
    let trait_hover = hover(&state, text, &index, text.find("Trait").unwrap()).unwrap();
    let record = match record.contents {
        HoverContents::Markup(markup) => markup.value,
        _ => panic!("expected markdown hover"),
    };
    let trait_hover = match trait_hover.contents {
        HoverContents::Markup(markup) => markup.value,
        _ => panic!("expected markdown hover"),
    };

    assert!(
        record.contains("Record has\n    value in 0 to 9"),
        "{record}"
    );
    assert!(!record.contains("required("), "{record}");
    assert!(
        trait_hover.contains(
            "Trait has\n    first(self) Self\n    second(self) Self\n    third(self) Self\n    fourth(self) Self\n    fifth(self) Self"
        ),
        "{trait_hover}"
    );
    assert!(!trait_hover.contains("provided("), "{trait_hover}");
    assert!(!trait_hover.contains("sixth("), "{trait_hover}");
}

#[test]
fn multiplication_trait_hover_shows_its_signature() {
    let text = "Mul(result) has\n    multiply(self, rhs Self) result\n";
    let state = HoverState::new("arithmetic.gin", text);
    let index = LineIndex::new(text);
    let hover = hover(&state, text, &index, text.find("Mul").unwrap()).unwrap();
    let hover = match hover.contents {
        HoverContents::Markup(markup) => markup.value,
        _ => panic!("expected markdown hover"),
    };

    assert!(
        hover.contains("```gin\nMul(result) has\n    multiply(self, rhs Self) result\n```"),
        "{hover}"
    );
}

fn shown(text: &str, offset: usize) -> Option<String> {
    let state = HoverState::new("main.gin", text);
    let index = LineIndex::new(text);
    match hover(&state, text, &index, offset)?.contents {
        HoverContents::Markup(markup) => Some(markup.value),
        _ => None,
    }
}

#[test]
fn a_method_is_found_at_its_name_and_not_inside_its_marker() {
    let text = concat!(
        "#unrestricted\nPoint has\n    x in 0 to 9\n",
        "    --- The x of the line.\n    #inline\n    line(self) in 0 to 9: self.x\n",
        "line() in 0 to 9: 1\n",
    );
    let card = shown(text, text.find("line(self)").unwrap()).unwrap();
    assert!(card.contains("main.Point"), "{card}");
    assert!(card.contains("The x of the line."), "{card}");
    let marker = shown(text, text.find("inline").unwrap()).unwrap();
    assert!(marker.starts_with("```gin\n#inline\n```"), "{marker}");
}

#[test]
fn a_marker_shows_the_argument_it_is_written_with() {
    let text = concat!(
        "#unrestricted\nPoint has\n    x in 0 to 9\n",
        "    #infix( '+' )\n    plus(self, other Self) Self: self\n",
    );
    for at in ["#infix", "infix"] {
        let card = shown(text, text.find(at).unwrap()).unwrap();
        assert!(card.starts_with("```gin\n#infix( '+' )\n```"), "{card}");
    }
}

#[test]
fn a_case_of_a_generic_instance_hovers_as_that_case() {
    let text = concat!(
        "#unrestricted\nMaybe(x) is .Some(value x) or .None\n",
        "#unrestricted\nOther is .None or .All\n",
        "f(m Maybe(Other)) in 0 to 1:\n    when m is\n",
        "        Maybe(Other).None then 0\n        else 1\n",
        "g() Other: Other\n    .None\n",
    );
    let card = shown(text, text.find("None then").unwrap()).unwrap();
    assert!(card.contains("Maybe\n"), "{card}");
    let card = shown(text, text.rfind("None").unwrap()).unwrap();
    assert!(card.contains("Other\n"), "{card}");
}

#[test]
fn a_flawed_type_and_constant_are_shown_without_their_comments() {
    let text = concat!(
        "Shape has -- of two\n    sides Missing\n",
        "--- How many.\n---- a rule\n--- Not over.\nlimit in 0 to 9: missing -- why\n",
        "f(): Shape\n",
    );
    let card = shown(text, text.rfind("Shape").unwrap()).unwrap();
    assert!(
        card.contains("```gin\nShape has\n    sides Missing\n```"),
        "{card}"
    );
    let card = shown(text, text.find("limit").unwrap()).unwrap();
    assert!(card.contains("limit in 0 to 9: missing\n```"), "{card}");
    assert!(card.ends_with("Not over."), "{card}");
    assert!(!card.contains("How many"), "{card}");
}
