//! A built tree is the one the parser reads from the text written beside it.
use ast::{BinaryOperator, Convention};
use ast_build::{
    Source, alias, array, array_of, assign, binary, bind, bind_as, borrowed, borrowed_mut, case,
    constant, domain_of, fix, fix_as, for_each, for_range, function, given, holds, inline, int,
    leaves, name, not, numbers, on, otherwise, outline, pick, providing, record, ret, ret_nothing,
    source, take, take_as, tuple, union, unit, update, when, when_else, when_is, while_true,
    within,
};

fn same(source: &Source) {
    let built = source.written();
    let parsed = parser::parse_strict(&built.text)
        .unwrap_or_else(|flaws| panic!("{}\n{flaws:?}", built.text));
    assert!(
        outline(&built) == outline(&parsed) && built.tokens == parsed.tokens,
        "{}\nbuilt {}\nparsed {}",
        built.text,
        outline(&built),
        outline(&parsed)
    );
}

#[test]
fn declarations() {
    same(
        &source()
            .with(numbers("Small", -4, 9))
            .with(constant("limit", int(3) * 4))
            .with(
                record("Point")
                    .field("x", within(0, "limit"))
                    .field("y", "Small")
                    .method(function("keep").bare("self"))
                    .method(
                        function("sum")
                            .passed("self", Convention::Ref)
                            .param("k", within(0, 1))
                            .gives(within(0, 19))
                            .body([ret(name("self").dot("x") + "k")]),
                    )
                    .unrestricted(),
            )
            .with(record("Box").over("element").field("item", "element"))
            .with(function("set").passed_as("p", Convention::Mut, "Point")),
    );
}

#[test]
fn statements() {
    same(&source().with(function("f").param("p", "Point").body([
        bind("a", 1),
        bind_as("b", within(0, 9), 2),
        fix_as("lent", borrowed("Byte"), "b"),
        fix(
            "c",
            name("Point").call_named([("x", int(1)), ("y", int(2))]),
        ),
        assign("b", 3),
        update(name("p").dot("x"), BinaryOperator::Add, 1),
        take("c", "Point", ["x", "y"]),
        when(name("a").less(2), [assign("b", 1), ret_nothing()]),
        when_else(name("a").equals(1), [assign("b", 1)], [assign("b", 2)]),
        while_true(name("b").less(9)).run([
            while_true(name("a").greater(0)).run([assign("a", 0)]),
            update("b", BinaryOperator::Add, 1),
        ]),
        name("g").call([]).into(),
        unit().into(),
    ])));
}

#[test]
fn traits_and_unions() {
    same(
        &source()
            .with(
                record("Adds")
                    .method(
                        function("add")
                            .infix("+")
                            .bare("self")
                            .param("rhs", "Self")
                            .body([
                                bind_as("a", domain_of("Self"), "self"),
                                ret(name("a") + "rhs"),
                            ]),
                    )
                    .method(function("close").bare("self").required()),
            )
            .with(record("One").provides("Adds"))
            .with(
                record("Two")
                    .provides("Adds")
                    .provides("Other")
                    .method(function("close").bare("self")),
            )
            .with(numbers("Code", 0, 9).unrestricted())
            .with(union("Single").case("Only", ["Code"]))
            .with(
                union("Outcome")
                    .case("Done", [])
                    .case("Failure", ["Code", "Code"])
                    .case("Lost", [])
                    .unrestricted(),
            ),
    );
}

#[test]
fn conditions_and_promises() {
    let n = || name("self").dot("n");
    same(
        &source()
            .with(
                record("Buffer")
                    .field("n", within(0, 9).given(name("n").at_least(1)))
                    .method(
                        function("add")
                            .passed_as("self", Convention::Mut, given(n().less(9)))
                            .leaves(n(), n() + 1)
                            .leaves("other", 0),
                    ),
            )
            .with(
                function("f")
                    .passed_as(
                        "b",
                        Convention::Mut,
                        name("Buffer")
                            .given(name("b").dot("n").equals(0))
                            .given(name("k").less(5).or(name("k").greater(7))),
                    )
                    .param(
                        "k",
                        within(0, 9)
                            .given(name("k").at_most(8))
                            .given(name("k").greater(1)),
                    )
                    .leaves("b", pick(name("k").less(3), name("k") + 1, "k")),
            ),
    );
}

#[test]
fn cases_and_loops() {
    let arms = || {
        [
            on("Done").then(1),
            on("Failure").with("c").with("d").ret("c"),
            on("Lost").ret_nothing(),
            otherwise().then(3),
        ]
    };
    same(
        &source()
            .with(function("inline").value(when_is("o", arms())))
            .with(
                function("f").body([
                    when_is("o", arms()).into(),
                    bind("chosen", when_is("o", arms())),
                    bind("sum", int(1) + pick(name("a").less(1), 2, 3)),
                    for_each("value", "values").run([name("g").call([name("value")]).into()]),
                    for_range("i", 0, name("k") - 1)
                        .holding(name("b").equals("i"))
                        .run([while_true(name("i").less(9))
                            .holding(name("b").equals("i").and(name("i").at_most("k")))
                            .run([update("i", BinaryOperator::Add, 1)])]),
                    function("local")
                        .passed_as("x", Convention::Mut, within(0, 9))
                        .leaves("x", 0)
                        .body([assign("x", 0)])
                        .into(),
                ]),
            ),
    );
}

#[test]
fn nested_patterns_and_results_of_several_cases() {
    let n = || name("c").dot("n");
    let arms = [
        on("Value").passing_the_rest().then(0),
        on("Flaw")
            .with_field("c", "code")
            .with_field(on("Deep").with(on("Low")), "error")
            .and(name("n").greater(4))
            .then("c"),
        on("Flaw")
            .with(on("High").with("token"))
            .run([take("token", "Token", ["n"]), ret("n")]),
        on("Other").and(name("n").less(4)).ret_nothing(),
    ];
    same(
        &source()
            .with(numbers("Level", 0, 9).wrap().unrestricted())
            .with(
                union("Outcome")
                    .case_named("Flaw", [("code", "Code"), ("error", "Level")])
                    .case("Value", ["Code"]),
            )
            .with(
                function("bump")
                    .param("kind", providing("Stepper"))
                    .param("pair", tuple([name("Level"), name("Level")]))
                    .param("one", tuple([name("Level")]))
                    .passed_as("c", Convention::Mut, name("Counter").given(n().less(9)))
                    .gives_case(case("Grown"), [leaves(n(), n() + 1)])
                    .gives_case(
                        case("Kept").call([name("Code")]),
                        [holds(n().at_least(5)), leaves(n(), n())],
                    )
                    .gives_case(case("Bare"), [])
                    .body([
                        update("n", BinaryOperator::Multiply, 2),
                        when_is("r", arms).into(),
                        ret(case("Kept").call([int(1)])),
                    ]),
            ),
    );
}

#[test]
fn documentation_aliases_and_tests() {
    same(
        &source()
            .with(
                numbers("Byte", 0, 255)
                    .unrestricted()
                    .documented("Eight bits."),
            )
            .with(union("Shape").case_within("Rect", [("w", 0, 9), ("h", -1, 9)]))
            .with(alias("Bytes", array_of("Byte", 4)))
            .with(
                record("Pair").field("a", "Byte").method(
                    function("sum")
                        .bare("self")
                        .infix("+")
                        .documented("Adds.\nTwice."),
                ),
            )
            .with(function("f").documented("Of `n`.").body([
                when(not(name("n").is(3)), [ret(1)]),
                when(not("a").and(not(name("a").or("b"))), [ret(2)]),
                bind("c", pick((name("n") + 1).is(-2), 1, 2)),
            ])),
    );
}

#[test]
fn borrows_elements_and_generic_types() {
    let element = || name("self").dot("data").at(0);
    same(
        &source()
            .with(
                union("Step")
                    .over("element")
                    .case("Yield", ["element"])
                    .case("Done", []),
            )
            .with(record("Empty"))
            .with(
                record("Window")
                    .over("size")
                    .over_type("element", providing("Release"))
                    .field("data", borrowed(array_of("element", "len")))
                    .method(
                        function("peek")
                            .passed("self", Convention::Ref)
                            .gives(borrowed("element"))
                            .body([assign(element(), 1), element().into()]),
                    ),
            )
            .with(
                function("f").body([
                    take_as("p", on("Pair").with_field("b", "right").with("left")),
                    bind("n", inline("m", within(0, 9), name("a") + 1) + 1),
                    bind_as(
                        "y",
                        within(0, 255)
                            .that_is(BinaryOperator::Greater, name("a") + 1)
                            .also_within(100, 200),
                        155,
                    ),
                    bind_as(
                        "z",
                        within(0, 255).also_within(1, 2).given(name("z").less(3)),
                        2,
                    ),
                ]),
            ),
    );
}

#[test]
fn memory_viewed_in_a_marked_function() {
    same(
        &source().with(
            function("f")
                .param("at", "Address")
                .gives("Byte")
                .body([
                    bind("place", name("at").cast(borrowed_mut(array_of("Byte", 1)))),
                    ret(name("place").at(0)),
                ])
                .unchecked(),
        ),
    );
}

#[test]
fn arrays_and_their_parts() {
    same(&source().with(function("f").body([
        bind("all", array([int(1), name("a") + 2, array([])])),
        fix_as("one", borrowed("Item"), name("all").at(0)),
        fix_as(
            "some",
            borrowed(array_of("Item", 2)),
            name("all").part(name("a") + 1, 2),
        ),
    ])));
}

const OPERATORS: [BinaryOperator; 17] = [
    BinaryOperator::Add,
    BinaryOperator::Subtract,
    BinaryOperator::Multiply,
    BinaryOperator::Divide,
    BinaryOperator::Remainder,
    BinaryOperator::Equal,
    BinaryOperator::Less,
    BinaryOperator::LessOrEqual,
    BinaryOperator::Greater,
    BinaryOperator::GreaterOrEqual,
    BinaryOperator::BitAnd,
    BinaryOperator::BitOr,
    BinaryOperator::BitXor,
    BinaryOperator::ShiftLeft,
    BinaryOperator::ShiftRight,
    BinaryOperator::And,
    BinaryOperator::Or,
];

#[test]
fn every_pair_of_operators_nested_on_either_side() {
    for outer in OPERATORS {
        for inner in OPERATORS {
            let nested = || binary(name("a"), inner, int(-1));
            let value = [
                binary(nested(), outer, name("c")),
                binary(name("c"), outer, nested()),
            ];
            for value in value {
                same(&source().with(function("f").body([ret(value)])));
            }
        }
    }
}
