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
