//! Methods: `has` members whose first parameter is `self` are functions `Type.name`.
mod support;

use ast::Convention;
use ast_build::{
    Declaration, E, Function, Record, Source, Ty, bind, function, name, record, ret, source, take,
    within,
};
use i256::I256;
use support::check;
use typecheck::{
    BodyResolver, CheckedSourceBody, CheckedSourceCallee, CheckedSourceFile, Evaluated,
    SourceCheckError, SourceType,
};

fn digit() -> Ty {
    within(0, 9)
}

fn holder(name: &str) -> Record {
    record(name).field("x", digit())
}

fn keep(name: &str) -> Function {
    function(name).bare("self")
}

fn sum() -> Function {
    function("sum")
        .bare("self")
        .gives(within(0, 18))
        .body([take("self", "Point", ["x", "y"]), ret(name("x") + "y")])
}

fn point() -> Record {
    holder("Point").field("y", digit()).method(sum())
}

fn scaled() -> Record {
    holder("Point").method(
        function("scaled")
            .bare("self")
            .param("k", within(0, 2))
            .gives(within(0, 18))
            .body([take("self", "Point", ["x"]), ret(name("x") * "k")]),
    )
}

fn origin() -> Record {
    holder("Point")
        .method(function("origin").gives(within(0, 0)).body([ret(0)]))
        .method(
            function("add")
                .param("a", within(0, 5))
                .param("b", within(0, 5))
                .gives(within(0, 10))
                .body([ret(name("a") + "b")]),
        )
}

/// `point` beside a function `go(p Point) in 0 to 18` that returns `value`.
fn returning(point: impl Into<Declaration>, value: E) -> Source {
    source().with(point).with(go(18).body([ret(value)]))
}

fn go(upper: i32) -> Function {
    function("go").param("p", "Point").gives(within(0, upper))
}

fn twice(point: impl Into<Declaration>, first: E, second: E) -> Source {
    source().with(point).with(go(36).body([
        bind("a", first),
        bind("b", second),
        ret(name("a") + "b"),
    ]))
}

fn p(member: &str) -> E {
    name("p").dot(member)
}

fn on_type(member: &str) -> E {
    name("Point").dot(member)
}

#[test]
fn a_method_is_a_qualified_function_and_not_a_field() {
    let checked = check(&source().with(point())).unwrap();
    assert_eq!(checked.aggregates[0].fields.len(), 2);
    assert_eq!(checked.functions.len(), 1);
    assert_eq!(checked.functions[0].name, "Point.sum");
    assert!(matches!(
        checked.functions[0].parameters[..],
        [SourceType::Aggregate { .. }]
    ));
}

#[test]
fn methods_and_fields_may_interleave() {
    let interleaved = holder("Point").method(keep("keep")).field("y", digit());
    let checked = check(&source().with(interleaved.unrestricted())).unwrap();
    let fields: Vec<_> = checked.aggregates[0]
        .fields
        .iter()
        .map(|f| f.name.as_str())
        .collect();
    assert_eq!(fields, ["x", "y"]);
    assert_eq!(checked.functions[0].name, "Point.keep");
}

#[test]
fn bare_self_is_a_by_value_receiver_that_must_be_consumed() {
    let leaky = holder("Point").method(keep("keep"));
    assert_eq!(
        check(&source().with(leaky.clone())),
        Err(SourceCheckError::Unconsumed)
    );
    assert!(check(&source().with(leaky.unrestricted())).is_ok());
}

#[test]
fn a_receiver_is_owned_unless_it_borrows_or_ends() {
    let passed = |convention| {
        check(&source().with(holder("Point").method(function("m").passed("self", convention))))
    };
    for convention in [Convention::Ref, Convention::Mut] {
        assert!(passed(convention).is_ok(), "{convention:?}");
    }
    // `end` is an owner that must also end the value, so a body that drops it is refused.
    assert_eq!(passed(Convention::End), Err(SourceCheckError::Unconsumed));
    // The legacy `own` transfer marker has no meaning here.
    assert_eq!(passed(Convention::Own), Err(SourceCheckError::Unsupported));
}

#[test]
fn every_parameterised_member_is_a_method_but_self_must_come_first() {
    let bit = || within(0, 1);
    for helper in [function("helper").param("a", bit()), function("helper")] {
        let checked = check(&source().with(holder("Point").method(helper))).unwrap();
        assert_eq!(checked.functions[0].name, "Point.helper");
        assert_eq!(checked.aggregates[0].fields.len(), 1);
    }
    let late = function("helper").param("a", bit()).bare("self");
    assert_eq!(
        check(&source().with(holder("Point").method(late))),
        Err(SourceCheckError::MethodReceiver)
    );
}

#[test]
fn self_in_a_body_requires_a_self_parameter() {
    let helper = function("helper")
        .param("a", within(0, 1))
        .body([take("self", "Point", ["x"]), ast_build::ret_nothing()]);
    assert_eq!(
        check(&source().with(holder("Point").method(helper))),
        Err(SourceCheckError::UnknownName)
    );
}

#[test]
fn a_field_and_a_method_cannot_share_a_name() {
    let clash = holder("Point").method(keep("x")).unrestricted();
    assert_eq!(
        check(&source().with(clash)),
        Err(SourceCheckError::Duplicate)
    );
}

#[test]
fn duplicate_method_names_collide_but_other_types_may_reuse_them() {
    let with_m = |name| holder(name).method(keep("m"));
    assert_eq!(
        check(&source().with(with_m("Point").method(keep("m")))),
        Err(SourceCheckError::Duplicate)
    );
    let checked = check(
        &source()
            .with(with_m("A").unrestricted())
            .with(with_m("B").unrestricted()),
    )
    .unwrap();
    let names: Vec<_> = checked.functions.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["A.m", "B.m"]);
}

#[test]
fn a_method_does_not_collide_with_a_free_function_of_the_same_name() {
    let both = source()
        .with(holder("Point").method(keep("m")).unrestricted())
        .with(function("m").param("v", within(0, 1)));
    assert!(check(&both).is_ok());
}

#[test]
fn a_generic_record_has_static_methods_over_its_own_parameters_or_ones_of_their_own() {
    let generic = record("Box").over("element").field("item", "element");
    // A method with no receiver uses the type's parameters by name ...
    assert!(check(&source().with(generic.clone().method(function("m")))).is_ok());
    // ... or writes type parameters of its own (`Allocation.reclaim_storage(x, ...)`).
    assert!(check(&source().with(generic.method(function("m").bare("other")))).is_ok());
}

#[test]
fn a_method_call_passes_the_receiver_first_and_has_the_declared_result() {
    let checked = check(&returning(point(), p("sum").call([]))).unwrap();
    let go = checked.functions.iter().find(|f| f.name == "go").unwrap();
    assert_eq!(
        go.result,
        SourceType::Integer {
            lower: 0.into(),
            upper: 18.into()
        }
    );
}

#[test]
fn a_method_call_consumes_a_linear_receiver() {
    let sum = p("sum").call([]);
    assert_eq!(
        check(&twice(point(), sum.clone(), sum)),
        Err(SourceCheckError::UseAfterMove)
    );
}

#[test]
fn an_unrestricted_receiver_may_be_called_repeatedly() {
    let sum = p("sum").call([]);
    assert!(check(&twice(point().unrestricted(), sum.clone(), sum)).is_ok());
}

#[test]
fn method_arguments_follow_the_receiver() {
    let call = |arguments: Vec<E>| check(&returning(scaled(), p("scaled").call(arguments)));
    assert!(call(vec![2.into()]).is_ok());
    assert_eq!(call(vec![2.into(), 2.into()]), Err(SourceCheckError::Type));
    assert!(call(vec![3.into()]).is_err());
}

#[test]
fn the_receiver_type_selects_between_same_named_methods() {
    let tagged = |name: &str, tag: i32| {
        holder(name).method(
            function("tag")
                .bare("self")
                .gives(within(tag, tag))
                .body([take("self", name, ["x"]), ret(tag)]),
        )
    };
    let reads = |ty: &str, tag: i32| {
        function(&format!("from_{ty}"))
            .param("v", ty)
            .gives(within(tag, tag))
            .body([ret(name("v").dot("tag").call([]))])
    };
    let types = source().with(tagged("A", 1)).with(tagged("B", 2));
    assert!(check(&types.clone().with(reads("A", 1)).with(reads("B", 2))).is_ok());
    assert!(check(&types.with(reads("A", 2)).with(reads("B", 2))).is_err());
}

#[test]
fn unknown_methods_are_rejected_and_call_receivers_are_not() {
    let through_h = |member| name("h").call([name("p")]).dot(member).call([]);
    assert!(check(&returning(point(), p("missing").call([]))).is_err());
    let h = function("h")
        .param("p", "Point")
        .gives("Point")
        .body([ret("p")]);
    assert!(check(&returning(point(), through_h("missing")).with(h.clone())).is_err());
    assert!(check(&returning(point(), through_h("sum")).with(h)).is_ok());
}

#[test]
fn a_method_with_only_self_may_be_called_without_parentheses() {
    let bare = check(&returning(point(), p("sum"))).unwrap();
    let called = check(&returning(point(), p("sum").call([]))).unwrap();
    assert_eq!(bare.functions, called.functions);
}

#[test]
fn a_bare_method_call_still_consumes_a_linear_receiver() {
    assert_eq!(
        check(&twice(point(), p("sum"), p("sum"))),
        Err(SourceCheckError::UseAfterMove)
    );
}

#[test]
fn a_method_needing_arguments_cannot_drop_its_parentheses() {
    assert_eq!(
        check(&returning(scaled(), p("scaled"))),
        Err(SourceCheckError::Type)
    );
}

#[test]
fn a_field_read_is_not_mistaken_for_a_method_and_copies_an_unrestricted_field() {
    let checked = check(&returning(point().unrestricted(), p("x")));
    assert!(checked.is_ok(), "{checked:?}");
}

#[test]
fn a_method_without_self_is_called_on_the_type_with_or_without_parentheses() {
    for call in [on_type("origin").call([]), on_type("origin")] {
        let go = function("go").gives(within(0, 0)).body([ret(call)]);
        assert!(check(&source().with(origin()).with(go)).is_ok());
    }
    assert!(adding([1, 2].map(E::from)).is_ok());
}

/// `go` returns `Point.add` of `arguments`.
fn adding(arguments: impl Into<Vec<E>>) -> Result<CheckedSourceFile, SourceCheckError> {
    let go = function("go")
        .param("a", within(0, 5))
        .gives(within(0, 10))
        .body([ret(on_type("add").call(arguments))]);
    check(&source().with(origin()).with(go))
}

#[test]
fn type_path_calls_check_arity_and_domains() {
    assert_eq!(adding([1].map(E::from)), Err(SourceCheckError::Type));
    assert!(adding([9, 1].map(E::from)).is_err());
}

#[test]
fn a_method_with_self_may_also_be_called_through_the_type() {
    let through_type = on_type("sum").call([name("p")]);
    assert!(check(&returning(point(), through_type.clone())).is_ok());
    assert_eq!(
        check(&twice(point(), through_type, p("sum"))),
        Err(SourceCheckError::UseAfterMove)
    );
}

#[test]
fn a_receiver_cannot_call_a_method_that_lacks_self() {
    let go = go(0).body([
        bind("a", p("origin").call([])),
        take("p", "Point", ["x"]),
        ret("a"),
    ]);
    assert_eq!(
        check(&source().with(origin()).with(go)),
        Err(SourceCheckError::Type)
    );
}

struct Bodies<'a>(&'a [Option<CheckedSourceBody>]);

impl BodyResolver for Bodies<'_> {
    fn body(&self, callee: CheckedSourceCallee) -> Option<&CheckedSourceBody> {
        match callee {
            CheckedSourceCallee::Local { function } => self.0[function as usize].as_ref(),
            CheckedSourceCallee::Dependency { .. } => None,
        }
    }
}

fn int(value: i64) -> Evaluated {
    Evaluated::Integer(I256::from(value))
}

fn record_of(fields: &[i64]) -> Evaluated {
    Evaluated::Record {
        schema: 0,
        fields: fields.iter().copied().map(int).collect(),
    }
}

fn run(checked: &CheckedSourceFile, function: &str, arguments: &[Evaluated]) -> Option<Evaluated> {
    let index = checked.functions.iter().position(|f| f.name == function)?;
    let body = checked.bodies[index].as_ref()?;
    typecheck::evaluate_value(body, arguments, &Bodies(&checked.bodies), &mut 10_000)
}

#[test]
fn every_call_spelling_is_recorded_and_evaluates_through_the_method() {
    for call in [
        p("sum"),
        p("sum").call([]),
        on_type("sum").call([name("p")]),
    ] {
        let checked = check(&returning(point(), call)).unwrap();
        assert_eq!(run(&checked, "go", &[record_of(&[3, 4])]), Some(int(7)));
    }
}

#[test]
fn associated_functions_and_extra_arguments_are_recorded_and_evaluated() {
    let checked = adding([name("a"), 2.into()]).unwrap();
    assert_eq!(run(&checked, "go", &[int(4)]), Some(int(6)));
    let go = go(18)
        .param("k", within(0, 2))
        .body([ret(p("scaled").call([name("k")]))]);
    let checked = check(&source().with(scaled()).with(go)).unwrap();
    assert_eq!(
        run(&checked, "go", &[record_of(&[5]), int(2)]),
        Some(int(10))
    );
}

#[test]
fn a_call_with_a_known_receiver_is_folded_when_recorded() {
    let made = name("Point").call_named([("x", 3.into()), ("y", 4.into())]);
    let go = function("go")
        .gives(within(0, 18))
        .body([bind("p", made), ret(p("sum"))]);
    let checked = check(&source().with(point()).with(go)).unwrap();
    assert_eq!(run(&checked, "go", &[]), Some(int(7)));
}

#[test]
fn a_receiver_that_is_a_call_is_recorded_and_evaluated() {
    let id = function("id")
        .param("p", "Point")
        .gives("Point")
        .body([ret("p")]);
    let through_id = name("id").call([name("p")]).dot("sum");
    let checked = check(&returning(point(), through_id).with(id)).unwrap();
    assert_eq!(run(&checked, "go", &[record_of(&[3, 4])]), Some(int(7)));
}
