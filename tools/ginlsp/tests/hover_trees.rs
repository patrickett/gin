//! What hovering each part of a tree says. The trees are built, so nothing here depends on how
//! Gin is parsed; hovering through files, packages and comments is in `lsp_annotations`.
use ast::SyntaxNodeKind;
use ast_build::{
    Function, Source, alias, array_of, bind, bind_as, constant, domain_of, function, name, not,
    numbers, on, pick, record, ret, source, union, when, when_is, within,
};
use ginlsp::hover::{HoverState, hover};
use ginlsp::position::LineIndex;
use lsp_types::HoverContents;

struct Hovering {
    state: HoverState,
    text: String,
    index: LineIndex,
}

/// Every place in a tree can be hovered: `hovering(&source).on("n")`.
fn hovering(source: &Source) -> Hovering {
    let tree = source.written();
    let text = tree.text.to_string();
    Hovering {
        index: LineIndex::new(&text),
        state: HoverState::of_tree("trees.gin", tree),
        text,
    }
}

/// [`hovering`] a source with nothing wrong in it.
fn hovering_clean(source: &Source) -> Hovering {
    let hovering = hovering(source);
    let wrong: Vec<_> = hovering.state.original.all().map(|f| &f.message).collect();
    assert!(wrong.is_empty(), "{}\n{wrong:?}", hovering.text);
    hovering
}

impl Hovering {
    /// Where `name` is first written.
    fn on(&self, name: &str) -> Card {
        self.on_use(0, name)
    }

    /// Where `name` is written after `earlier` other places.
    fn on_use(&self, earlier: usize, name: &str) -> Card {
        self.at(
            earlier,
            name,
            |kind| matches!(kind, SyntaxNodeKind::Name(n) if *n == name),
        )
    }

    fn on_when(&self, earlier: usize) -> Card {
        self.at(earlier, "when", |kind| {
            matches!(kind, SyntaxNodeKind::WhenKeyword)
        })
    }

    /// The one answer given from the node's first byte to its end, which covers just the node.
    fn at(&self, earlier: usize, what: &str, wanted: impl Fn(&SyntaxNodeKind) -> bool) -> Card {
        let tree = self.state.syntax.as_ref().expect("built from a tree");
        let mut places: Vec<_> = tree
            .syntax_nodes()
            .into_iter()
            .filter(|(node, _)| wanted(&node.kind))
            .map(|(node, _)| (node.span.start(), node.span.end()))
            .collect();
        places.sort_unstable();
        places.dedup();
        let (start, end) = *places
            .get(earlier)
            .unwrap_or_else(|| panic!("{} `{what}` in\n{}", places.len(), self.text));
        let ask = |offset| {
            hover(&self.state, &self.text, &self.index, offset).map(|found| {
                assert_eq!(
                    found.range,
                    Some(self.index.range(&self.text, start, end)),
                    "`{what}` at {offset} in\n{}",
                    self.text
                );
                match found.contents {
                    HoverContents::Markup(markup) => markup.value,
                    other => panic!("not markdown: {other:?}"),
                }
            })
        };
        let said = ask(start);
        for offset in start + 1..=end {
            assert_eq!(ask(offset), said, "`{what}` at {offset} in\n{}", self.text);
        }
        Card(said)
    }
}

struct Card(Option<String>);

impl Card {
    #[track_caller]
    fn says(self, part: &str) -> Self {
        let said = self.0.as_deref().unwrap_or("nothing");
        assert!(said.contains(part), "expected {part:?} in\n{said}");
        self
    }

    #[track_caller]
    fn never_says(self, part: &str) -> Self {
        let said = self.0.as_deref().unwrap_or("nothing");
        assert!(!said.contains(part), "expected no {part:?} in\n{said}");
        self
    }
}

fn digits() -> ast_build::Ty {
    within(0, 9)
}

/// `name(n in 0 to 9) in 0 to 9`
fn of_digit(name: &str) -> Function {
    function(name).param("n", digits()).gives(digits())
}

fn five() -> Function {
    function("five").gives(digits()).value(5)
}

fn point() -> ast_build::Declaration {
    record("Point")
        .field("x", digits())
        .field("y", within(0, 300))
        .unrestricted()
}

#[test]
fn a_domain_says_its_range_markers_and_size() {
    hovering_clean(&source().with(numbers("Byte", 0, 255).unrestricted()))
        .on("Byte")
        .says("Byte is in 0 to 255")
        .says("#unrestricted")
        .says("size = 1, align = 1, registers = 1 of 16");
}

#[test]
fn an_alias_of_an_array_has_no_size() {
    hovering_clean(
        &source()
            .with(numbers("Byte", 0, 255).unrestricted())
            .with(alias("Bytes", array_of("Byte", 4))),
    )
    .on("Bytes")
    .says("Bytes is [Byte; 4]")
    .says("size unavailable");
}

#[test]
fn a_constant_says_its_type_where_it_is_declared_and_read() {
    let hovering = hovering_clean(
        &source()
            .with(constant("limit", 4))
            .with(function("run").gives(digits()).value("limit")),
    );
    hovering.on("limit").says("type = 4 to 4");
    hovering.on_use(1, "limit").says("type = 4 to 4");
}

#[test]
fn a_function_says_its_header_and_the_value_it_always_gives() {
    let hovering = hovering_clean(&source().with(five()).with(of_digit("bump").value("n")));
    hovering
        .on("five")
        .says("five() in 0 to 9")
        .says("value = 5");
    hovering.on("bump").says("bump(n in 0 to 9) in 0 to 9");
}

#[test]
fn a_parameter_says_its_type_where_it_is_declared_and_read() {
    let hovering = hovering_clean(&source().with(of_digit("bump").value("n")));
    hovering.on("n").says("n in 0 to 9");
    hovering.on_use(1, "n").says("n in 0 to 9");
}

#[test]
fn a_parameter_without_a_type_says_its_name() {
    hovering(&source().with(function("inc").bare("m").gives(digits()).value(0)))
        .on("m")
        .says("m");
}

#[test]
fn a_parameter_hides_a_constant_of_the_same_name() {
    let hovering = hovering(
        &source()
            .with(constant("n", 4))
            .with(of_digit("bump").value("n")),
    );
    for earlier in [1, 2] {
        hovering
            .on_use(earlier, "n")
            .says("n in 0 to 9")
            .never_says("constant");
    }
}

#[test]
fn a_local_says_what_it_is_where_it_is_read() {
    let hovering = hovering_clean(
        &source()
            .with(
                function("run")
                    .gives(digits())
                    .body([ast_build::fix("total", 3), name("total").into()]),
            )
            .with(
                function("check")
                    .gives(digits())
                    .body([bind_as("count", digits(), 2), name("count").into()]),
            )
            .with(of_digit("bump").body([bind("m", "n"), name("m").into()])),
    );
    hovering.on_use(1, "total").says("total");
    hovering.on_use(1, "count").says("count in 0 to 9");
    hovering.on_use(1, "m").says("m");
}

#[test]
#[should_panic = "expected \"local\" in"]
fn known_gap_a_local_says_it_is_one_where_it_is_declared() {
    hovering(&source().with(of_digit("bump").body([bind("m", "n"), name("m").into()])))
        .on("m")
        .says("local");
}

#[test]
fn a_field_read_is_not_the_local_of_the_same_name() {
    hovering(
        &source().with(point()).with(
            function("get")
                .param("p", "Point")
                .gives(digits())
                .body([bind_as("x", digits(), name("p").dot("x")), ret(0)]),
        ),
    )
    .on_use(2, "x")
    .never_says("local");
}

#[test]
fn a_record_says_where_each_field_stands() {
    let hovering = hovering_clean(
        &source().with(point()).with(
            function("show")
                .param("p", "Point")
                .gives(digits())
                .value(0),
        ),
    );
    hovering
        .on("Point")
        .says("Point has")
        .says("size = 4, align = 2, registers = 2 of 16")
        .says("x in 0 to 9    -- size = 1, align = 1, offset = 2")
        .says("y in 0 to 300  -- size = 2, align = 2, offset = 0");
    hovering.on_use(1, "Point").says("Point has");
}

#[test]
fn a_union_says_its_cases_and_size() {
    let hovering = hovering_clean(
        &source()
            .with(union("Pick").case("A", []).case("B", []).case("C", []))
            .with(
                function("pick")
                    .param("p", "Pick")
                    .gives(digits())
                    .value(when_is(
                        "p",
                        [on("A").then(0), on("B").then(1), on("C").then(2)],
                    )),
            ),
    );
    hovering
        .on("Pick")
        .says("Pick is .A")
        .says("or .B")
        .says("or .C")
        .says("size = 1, align = 1");
    hovering.on_use(1, "Pick").says("Pick is .A");
    hovering.on("B").says("B");
}

#[test]
fn a_case_says_what_it_carries_where_it_is_declared_and_matched() {
    let event = union("Event")
        .case("Up", [])
        .case("ByteKey", ["Byte"])
        .case_within("Rect", [("w", 0, 9), ("h", 0, 9)]);
    let hovering = hovering_clean(
        &source()
            .with(numbers("Byte", 0, 255).unrestricted())
            .with(ast_build::Declaration::from(event).documented("What a key press decodes to."))
            .with(
                function("key")
                    .param("e", "Event")
                    .gives(digits())
                    .value(when_is(
                        "e",
                        [
                            on("Up").then(0),
                            on("ByteKey").with("b").then(1),
                            on("Rect").with("w").with("h").then(2),
                        ],
                    )),
            ),
    );
    hovering
        .on("Event")
        .says("Event is .Up")
        .says("or .ByteKey(Byte)")
        .says("What a key press decodes to.");
    hovering
        .on("ByteKey")
        .says("ByteKey(Byte)")
        .says("payload registers = 1, padding = 0, tag registers = 0, niche = 11 in register 0");
    hovering.on("Rect").says("Rect(w in 0 to 9, h in 0 to 9)");
    hovering.on_use(1, "Up").says("Up").never_says("Event is");
    hovering.on_use(1, "ByteKey").says("ByteKey(Byte)");
}

#[test]
fn a_method_says_its_header_and_documentation_where_it_is_declared_and_called() {
    let hovering = hovering(
        &source()
            .with(numbers("Small", 0, 9).unrestricted())
            .with(
                record("Small").method(
                    function("twice")
                        .bare("self")
                        .param("rhs", "Self")
                        .documented("Doubles it.")
                        .body([bind_as("a", domain_of("Self"), "self"), name("a").into()]),
                ),
            )
            .with(
                function("use_it")
                    .param("s", "Small")
                    .gives(digits())
                    .value(name("s").dot("twice").call([name("s")])),
            ),
    );
    hovering
        .on("twice")
        .says("twice(self, rhs Self)")
        .says("Doubles it.");
    hovering
        .on("self")
        .says("self Small")
        .never_says("inferred");
    hovering.on_use(1, "self").says("self Small");
    hovering.on("Self").says("Small is in 0 to 9");
    hovering.on_use(1, "Self").says("Small is in 0 to 9");
    hovering.on_use(1, "twice").says("twice(self, rhs Self)");
}

#[test]
fn a_when_says_how_often_it_is_taken() {
    let hovering = hovering_clean(
        &source()
            .with(
                function("rare")
                    .param("n", within(0, 99))
                    .gives(within(0, 100))
                    .body([when(name("n").less(3), [ret(0)]), (name("n") + 1).into()]),
            )
            .with(of_digit("pick").body([
                when(not(name("n").is(3)), [ret(1)]),
                ast_build::int(0).into(),
            ]))
            .with(
                function("wide")
                    .param("n", within(0, 1_000_000))
                    .gives(within(0, 1_000_001))
                    .body([when(name("n").less(3), [ret(0)]), (name("n") + 1).into()]),
            )
            .with(of_digit("both").param("m", within(0, 4)).body([
                when(name("n").less(5), [ret("n")]),
                pick(name("m").is(2), 1, 2).into(),
            ])),
    );
    hovering.on("rare").says("1 branch as compiled");
    hovering
        .on_when(0)
        .says("**branch**: each arm runs only when it is taken")
        .says("Taken for 3% of the values in range");
    hovering
        .on_when(1)
        .says("Taken for 90% of the values in range");
    hovering.on_when(2).says("**").never_says("Taken for");
    hovering.on("both").says("2 branches as compiled");
    hovering
        .on_when(4)
        .says("Taken for 20% of the values in range");
}

#[test]
fn a_flawed_function_still_says_its_header() {
    let hovering = hovering(
        &source()
            .with(of_digit("bad").value(name("n") - 3))
            .with(five()),
    );
    let flaws = &hovering.state.original.flaws;
    assert_eq!(flaws.len(), 1);
    assert!(
        flaws[0]
            .message
            .contains("a number in 0 to 9 is expected here, but this is a number in"),
        "{}",
        flaws[0].message
    );
    hovering
        .on("bad")
        .says("bad(n in 0 to 9) in 0 to 9")
        .never_says("no detail");
    hovering.on("n").says("n in 0 to 9");
    hovering.on_use(1, "n").says("n in 0 to 9");
    hovering.on("five").says("value = 5");
}
