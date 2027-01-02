//! `pair.[0].n`, `pair.[0].size`: a field or a `ref` method of an element is read where the
//! element lives, so the array still owes it. A method that changes or uses up its receiver is
//! given an element as any other call is.
mod support;

use ast::{BinaryOperator, Convention};
use ast_build::{
    Declaration, E, Function, S, Source, array, array_of, assign, binary, bind, bind_as, borrowed,
    fix, fix_as, function, group, int, name, numbers, record, ret_nothing, source, take, within,
};
use support::check;
use typecheck::SourceCheckError;

fn call<const N: usize>(function: &str, arguments: [E; N]) -> E {
    name(function).call(arguments)
}

fn see(item: E) -> E {
    call("see", [item])
}

fn spend(item: E) -> E {
    call("spend", [item])
}

fn reset(item: E) -> E {
    call("reset", [item])
}

fn pair(index: impl Into<E>) -> E {
    name("pair").at(index)
}

fn all(index: impl Into<E>) -> E {
    name("all").at(index)
}

fn grid(row: impl Into<E>, index: impl Into<E>) -> E {
    name("grid").at(row).at(index)
}

fn two(element: impl Into<E>) -> E {
    array_of(element, 2)
}

fn rows() -> E {
    two(two("Item"))
}

fn finish(pair: E) -> S {
    call("finish_items", [pair]).into()
}

/// `size(self ref) in 0 to 9: self.n`
fn size() -> Function {
    function("size")
        .passed("self", Convention::Ref)
        .gives(within(0, 9))
        .value(name("self").dot("n"))
}

fn items() -> Source {
    let plus = function("plus")
        .passed("self", Convention::Ref)
        .param("by", within(0, 9))
        .gives(within(0, 18))
        .value(name("self").dot("n") + "by");
    let set = function("set")
        .passed("self", Convention::Mut)
        .param("n", within(0, 9))
        .gives(within(0, 9))
        .body([assign(name("self").dot("n"), "n"), int(1).into()]);
    let end = function("end")
        .bare("self")
        .body([take("self", "Item", ["n"]), ret_nothing()]);
    source()
        .with(
            record("Item")
                .field("n", within(0, 9))
                .method(size())
                .method(plus)
                .method(set)
                .method(end),
        )
        .with(record("Holder").field("pair", two("Item")))
        .with(
            record("Outer")
                .field("inner", "Item")
                .field("k", within(0, 9)),
        )
        .with(
            function("spend")
                .param("item", "Item")
                .gives(within(0, 9))
                .body([take("item", "Item", ["n"]), name("n").into()]),
        )
        .with(function("finish_items").param("pair", two("Item")).body([
            take(pair(0), "Item", ["a"]),
            take(pair(1), "Item", ["b"]),
            ret_nothing(),
        ]))
        .with(
            function("reset")
                .passed_as("item", Convention::Mut, "Item")
                .gives(within(0, 9))
                .body([assign(name("item").dot("n"), 5), int(1).into()]),
        )
        .with(
            function("see")
                .passed_as("item", Convention::Ref, "Item")
                .gives(within(0, 9))
                .value(name("item").dot("n")),
        )
        .with(
            function("open")
                .param("outer", "Outer")
                .gives(within(0, 9))
                .body([
                    take("outer", "Outer", ["inner", "k"]),
                    fix("done", spend(name("inner"))),
                    name("k").into(),
                ]),
        )
        .with(
            function("change")
                .passed_as("outer", Convention::Mut, "Outer")
                .gives(within(0, 9))
                .value(reset(name("outer").dot("inner"))),
        )
        .with(
            function("back")
                .passed_as("item", Convention::Ref, "Item")
                .gives(borrowed("Item"))
                .value("item"),
        )
        .with(
            function("exchange")
                .passed_as("a", Convention::Mut, "Item")
                .passed_as("b", Convention::Mut, "Item")
                .body([fix("held", "a"), assign("a", "b"), assign("b", "held")]),
        )
}

/// `g(array convention ty, i in 0 to 1) in 0 to 27`
fn given(array: &str, convention: Option<Convention>, ty: impl Into<E>) -> Function {
    let ty = ty.into();
    let g = function("g").gives(within(0, 27));
    match convention {
        Some(convention) => g.passed_as(array, convention, ty),
        None => g.param(array, ty),
    }
    .param("i", within(0, 1))
}

fn lent(array: &str, ty: impl Into<E>) -> Function {
    given(array, Some(Convention::Ref), ty)
}

fn lent_mut(array: &str, ty: impl Into<E>) -> Function {
    given(array, Some(Convention::Mut), ty)
}

fn owned(array: &str, ty: impl Into<E>) -> Function {
    given(array, None, ty)
}

fn checked(source: Source, function: Function) -> Result<(), SourceCheckError> {
    check(&source.with(function)).map(|_| ())
}

#[track_caller]
fn accepted<const N: usize>(functions: [Function; N]) {
    for (at, function) in functions.into_iter().enumerate() {
        assert_eq!(checked(items(), function), Ok(()), "function {at}");
    }
}

#[track_caller]
fn refused<const N: usize>(error: SourceCheckError, functions: [Function; N]) {
    for (at, function) in functions.into_iter().enumerate() {
        assert_eq!(checked(items(), function), Err(error), "function {at}");
    }
}

#[test]
fn a_field_or_ref_method_of_an_element_is_read_in_place() {
    let held = |index: E| name("h").dot("pair").at(index);
    let counted = function("g")
        .param("count", within(1, 9))
        .passed_as("all", Convention::Ref, array_of("Item", "count"))
        .gives(within(0, 9));
    accepted([
        lent("pair", two("Item")).value(pair(0).dot("n")),
        lent("pair", two("Item")).value(pair(0).dot("size")),
        lent("pair", two("Item")).value(pair(0).dot("plus").call([int(3)])),
        lent("pair", two("Item")).value(pair("i").dot("n") + pair("i").dot("size")),
        lent_mut("pair", two("Item")).value(pair(0).dot("n") + pair("i").dot("size")),
        lent("h", "Holder").value(held(int(0)).dot("n") + held(name("i")).dot("size")),
        counted.value(all(0).dot("n")),
        lent("all", two("Outer")).value(
            all(0).dot("inner").dot("n") + all("i").dot("inner").dot("size") + all("i").dot("k"),
        ),
        lent("all", two("Outer")).value(see(all("i").dot("inner"))),
    ]);
}

#[test]
fn an_element_of_a_generic_or_copied_type_is_read_in_place() {
    let kay = function("kay")
        .passed("self", Convention::Ref)
        .gives(within(0, 9))
        .value(name("self").dot("k"));
    let boxes = items().with(
        record("Box")
            .over("a")
            .field("held", "a")
            .field("k", within(0, 9))
            .method(kay),
    );
    let read = lent("all", two(call("Box", [name("Item")])))
        .value(all(1).dot("kay") + all(1).dot("held").dot("size"));
    assert_eq!(checked(boxes, read), Ok(()));
    let flat = record("Flat").field("n", within(0, 9)).method(size());
    assert_eq!(
        checked(
            items().with(flat.unrestricted()),
            owned("all", two("Flat")).value(all(0).dot("size") + all(0).dot("size")),
        ),
        Ok(())
    );
}

#[test]
fn reading_an_element_takes_nothing() {
    let reading = |index: &str, last: S| {
        owned("pair", two("Item")).body([
            fix("seen", pair(index).dot("n") + pair(index).dot("size")),
            last,
            name("seen").into(),
        ])
    };
    accepted([
        reading("i", finish(name("pair"))),
        owned("pair", two("Item")).body([
            fix("first", spend(pair(0))),
            fix("seen", pair(1).dot("n")),
            (name("first") + spend(pair(1))).into(),
        ]),
    ]);
    refused(
        SourceCheckError::Unconsumed,
        [
            owned("pair", two("Item")).value(pair(0).dot("n")),
            owned("pair", two("Item")).body([fix("seen", pair(0).dot("n")), spend(pair(1)).into()]),
            owned("pair", two("Item"))
                .body([fix("seen", pair(0).dot("size")), spend(pair(1)).into()]),
        ],
    );
}

#[test]
fn an_element_that_is_gone_is_not_read() {
    refused(
        SourceCheckError::UseAfterMove,
        [pair(0).dot("n"), pair(0).dot("size"), pair("i").dot("n")].map(|read| {
            owned("pair", two("Item")).body([
                fix("first", spend(pair(0))),
                fix("seen", read),
                (name("first") + spend(pair(1))).into(),
            ])
        }),
    );
}

#[test]
fn a_linear_field_is_not_moved_out_of_a_borrowed_element() {
    refused(
        SourceCheckError::MoveOutOfBorrow,
        [
            function("g")
                .passed_as("all", Convention::Ref, two("Outer"))
                .gives("Item")
                .value(all(0).dot("inner")),
            lent_mut("all", two("Outer")).value(spend(all("i").dot("inner"))),
        ],
    );
}

#[test]
fn the_index_of_an_element_read_is_proved() {
    let past = || lent("pair", two("Item")).param("far", within(0, 2));
    let counted = function("g")
        .param("count", within(1, 9))
        .passed_as("all", Convention::Ref, array_of("Item", "count"))
        .gives(within(0, 9));
    refused(
        SourceCheckError::Unproved,
        [
            past().value(pair("far").dot("n")),
            past().value(pair("far").dot("size")),
            counted.value(all(1).dot("n")),
        ],
    );
    refused(
        SourceCheckError::Type,
        [lent("pair", two("Item")).value(pair(2).dot("n"))],
    );
}

#[test]
fn a_later_argument_leaves_the_element_a_method_was_lent() {
    let plus = |item: E, by: E| item.dot("plus").call([by]);
    let open = |outer: E| call("open", [outer]);
    let twice = |of: &str, element: &str, first: E, left: E| {
        owned(of, two(element)).body([fix("seen", first), (name("seen") + left).into()])
    };
    let inner = |index: i32| all(index).dot("inner");
    accepted([
        twice(
            "pair",
            "Item",
            plus(pair(0), spend(pair(1))),
            spend(pair(0)),
        ),
        lent_mut("pair", two("Item")).value(plus(pair(0), reset(pair(1)))),
        lent("pair", two("Item")).value(plus(pair(0), pair(0).dot("n"))),
        twice("all", "Outer", plus(inner(0), open(all(1))), open(all(0))),
    ]);
    refused(
        SourceCheckError::UseAfterMove,
        [
            twice(
                "pair",
                "Item",
                plus(pair(0), spend(pair(0))),
                spend(pair(1)),
            ),
            twice("all", "Outer", plus(inner(0), open(all(0))), open(all(1))),
        ],
    );
    refused(
        SourceCheckError::BorrowConflict,
        [
            lent_mut("pair", two("Item")).value(plus(pair(0), reset(pair(0)))),
            lent_mut("pair", two("Item")).value(plus(pair("i"), reset(pair(0)))),
            lent_mut("all", two("Outer")).value(plus(inner(0), call("change", [all("i")]))),
        ],
    );
}

/// A field read again after its element may have changed is not known to be what it was.
#[test]
fn a_field_of_a_changed_element_is_forgotten() {
    let after = |between: E| {
        let item = |n: i128| name("Item").call_named([("n", int(n))]);
        let one = function("one")
            .param("n", within(1, 1))
            .gives(within(0, 9))
            .value(1);
        checked(
            items().with(one),
            function("g")
                .param("i", within(0, 1))
                .gives(within(0, 9))
                .body([
                    bind("pair", array([item(1), item(2)])),
                    fix("done", between),
                    fix("seen", call("one", [pair(0).dot("n")])),
                    finish(name("pair")),
                    name("seen").into(),
                ]),
        )
    };
    assert_eq!(after(int(1)), Ok(()));
    assert_eq!(after(reset(pair(1))), Ok(()));
    assert!(after(reset(pair(0))).is_err());
    assert!(after(reset(pair("i"))).is_err());
    assert_eq!(after(pair(1).dot("set").call([int(5)])), Ok(()));
    assert!(after(pair(0).dot("set").call([int(5)])).is_err());
    assert!(after(pair("i").dot("set").call([int(5)])).is_err());
}

#[test]
fn a_method_that_uses_an_element_up_is_called_where_it_can_be_moved_out() {
    let end = |index: E| S::from(pair(index).dot("end"));
    let owning = |ends: Vec<S>| function("g").param("pair", two("Item")).body(ends);
    assert_eq!(
        checked(items(), owning(vec![end(int(0)), end(int(1))])),
        Ok(())
    );
    assert_eq!(
        checked(items(), owning(vec![end(int(0))])),
        Err(SourceCheckError::Unconsumed)
    );
    assert_eq!(
        checked(items(), owning(vec![end(int(0)), end(int(0))])),
        Err(SourceCheckError::UseAfterMove)
    );
    refused(
        SourceCheckError::MoveOutOfBorrow,
        [
            lent("pair", two("Item")).body([end(int(0)), int(0).into()]),
            lent_mut("pair", two("Item")).body([end(int(0)), int(0).into()]),
            owned("pair", two("Item")).body([end(name("i")), int(0).into()]),
        ],
    );
}

#[test]
fn a_method_that_changes_an_element_is_lent_it_mut() {
    let set = |element: E, n: E| element.dot("set").call([n]);
    accepted([
        lent_mut("pair", two("Item")).value(set(pair("i"), pair(0).dot("n"))),
        lent_mut("pair", two("Item")).value(set(pair(0), set(pair(1), int(3)))),
        lent_mut("h", "Holder").value(set(name("h").dot("pair").at("i"), int(3))),
        lent_mut("grid", rows()).value(set(grid("i", 1), int(3))),
    ]);
    refused(
        SourceCheckError::BorrowConflict,
        [
            lent_mut("pair", two("Item")).value(set(pair(0), set(pair("i"), int(3)))),
            lent_mut("pair", two("Item")).value(pair(0).dot("plus").call([set(pair(0), int(3))])),
        ],
    );
    assert!(
        checked(
            items(),
            lent("pair", two("Item")).value(set(pair(0), int(3)))
        )
        .is_err()
    );
}

#[test]
fn an_element_of_a_row_is_lent_and_read_in_place() {
    let plus = |row: &str| {
        lent_mut("grid", rows()).value(grid(0, 1).dot("plus").call([reset(grid(row, 1))]))
    };
    let row = |index: i32| finish(name("grid").at(index));
    let seen = || fix("seen", grid(0, 1).dot("n"));
    accepted([
        lent("grid", rows())
            .value(grid(0, 1).dot("n") + grid("i", 0).dot("size") + see(grid(1, "i"))),
        lent_mut("grid", rows()).value(grid(0, 1).dot("plus").call([reset(grid(1, 0))])),
        owned("grid", rows()).body([seen(), row(0), row(1), name("seen").into()]),
    ]);
    let shelf = record("Shelf").field("grid", rows());
    let on_shelf = lent("s", "Shelf").value(name("s").dot("grid").at("i").at(0).dot("n"));
    assert_eq!(checked(items().with(shelf), on_shelf), Ok(()));
    refused(
        SourceCheckError::Unconsumed,
        [owned("grid", rows()).body([seen(), row(0), name("seen").into()])],
    );
    refused(
        SourceCheckError::UseAfterMove,
        [owned("grid", rows()).body([row(0), seen(), row(1), name("seen").into()])],
    );
    refused(
        SourceCheckError::MoveOutOfBorrow,
        [function("g")
            .passed_as("grid", Convention::Ref, rows())
            .gives("Item")
            .value(grid(0, 1))],
    );
    let past = || lent("grid", rows()).param("far", within(0, 2));
    refused(
        SourceCheckError::Unproved,
        [
            past().value(grid("far", 1).dot("n")),
            past().value(grid(0, "far").dot("n")),
        ],
    );
    refused(
        SourceCheckError::BorrowConflict,
        [
            lent_mut("grid", rows()).value(grid(0, 1).dot("plus").call([reset(grid(0, 1))])),
            plus("i"),
        ],
    );
}

/// A place in brackets is the place: read as it is, and in the way of what it overlaps.
#[test]
fn brackets_do_not_hide_a_place() {
    let outer = || name("outer").dot("inner");
    let grouped_outer = || group(name("outer")).dot("inner");
    accepted([
        lent("pair", two("Item"))
            .value(group(pair(0)).dot("n") + group(pair(1)).dot("size") + see(group(pair(0)))),
        lent("grid", rows()).value(group(name("grid").at(0)).at(1).dot("n")),
        lent("item", "Item").value(see(group(name("item")))),
    ]);
    let grouped = || group(name("pair")).at(0);
    refused(
        SourceCheckError::BorrowConflict,
        [
            [grouped(), pair(0)],
            [grouped(), grouped()],
            [grouped_outer(), outer()],
            [group(name("grid").at(0)).at(1), grid(0, 1)],
        ]
        .map(|places| {
            function("g")
                .passed_as("pair", Convention::Mut, two("Item"))
                .passed_as("outer", Convention::Mut, "Outer")
                .passed_as("grid", Convention::Mut, rows())
                .body([call("exchange", places).into()])
        }),
    );
    refused(
        SourceCheckError::BorrowConflict,
        [
            lent_mut("pair", two("Item")).value(group(pair(0)).dot("plus").call([reset(pair(0))])),
            lent_mut("outer", "Outer").value(grouped_outer().dot("plus").call([reset(outer())])),
        ],
    );
}

/// An index below a field below an index: the first one says which part of the array is lent.
#[test]
fn a_place_inside_an_element_overlaps_that_element() {
    let inside = |element: E| element.dot("pair").at(1);
    refused(
        SourceCheckError::BorrowConflict,
        [all(0), group(all(0))].map(|first| {
            function("g")
                .passed_as("all", Convention::Mut, two("Holder"))
                .body([call("exchange", [inside(first), inside(all(0))]).into()])
        }),
    );
}

#[test]
fn a_borrow_of_a_field_of_an_element_holds_the_element() {
    let kept = || {
        fix_as(
            "kept",
            borrowed("Item"),
            call("back", [all(0).dot("inner")]),
        )
    };
    let read = || name("kept").dot("n");
    accepted([lent_mut("all", two("Outer")).body([kept(), read().into()])]);
    refused(
        SourceCheckError::BorrowConflict,
        [lent_mut("all", two("Outer")).body([
            kept(),
            fix("done", call("change", [all(0)])),
            (read() + "done").into(),
        ])],
    );
}

/// `p ref Item := place`, then what is read of it.
fn keeping(place: E) -> [S; 2] {
    [
        fix_as("p", borrowed("Item"), place),
        name("p").dot("n").into(),
    ]
}

/// Every place an index is written takes any integer operator, and proves what it gives.
#[test]
fn an_index_is_worked_out_wherever_it_is_written() {
    let wide = |function: Function| function.param("n", within(0, 9)).param("m", within(0, 9));
    let (n, m) = (|| name("n"), || name("m"));
    let on_rows = || wide(lent("grid", rows()));
    let on_pair = || wide(lent("pair", two("Item")));
    accepted([
        on_rows().value(grid((n() + m()) % 2, 0).dot("n")),
        on_rows().value(grid(n() / 5, m() % 2).dot("n")),
        on_rows().value(see(grid(
            binary(n(), BinaryOperator::BitAnd, int(1)),
            binary(m(), BinaryOperator::ShiftRight, int(3)),
        ))),
        on_rows().value(see(group(name("grid").at(n() % 2)).at(1))),
        on_rows().body(keeping(grid(n() % 2, n() / 5))),
        on_pair().body(keeping(pair(n() % 2))),
        on_pair().body(keeping(call("back", [pair(n() % 2)]))),
    ]);
    refused(
        SourceCheckError::Unproved,
        [
            on_rows().value(grid(n() % 3, 0).dot("n")),
            on_rows()
                .param("below", within(-9, 9))
                .value(grid(name("below") % 2, 0).dot("n")),
            on_rows()
                .param("by", within(0, 2))
                .value(grid(n() / "by", 0).dot("n")),
            on_pair().body(keeping(pair(n() % 3))),
        ],
    );
    refused(
        SourceCheckError::BorrowConflict,
        [wide(lent_mut("grid", rows()))
            .value(grid(n() % 2, 0).dot("plus").call([reset(grid(0, 0))]))],
    );
}

fn digit() -> Declaration {
    numbers("Digit", 0, 9).unrestricted()
}

/// `p ref [Digit; length] := all.[start; length]`, then its first element.
fn part_of(start: impl Into<E>, length: impl Into<E>, known: i32) -> [S; 2] {
    [
        fix_as(
            "p",
            borrowed(array_of("Digit", known)),
            name("all").part(start, length),
        ),
        name("p").at(0).into(),
    ]
}

/// `s + t` calls what `Step` defines, which gives 50: it is not the sum of two numbers.
#[test]
fn an_operator_a_type_defines_is_called_in_an_index() {
    let steps = || {
        let add = function("add")
            .bare("self")
            .param("rhs", "Self")
            .gives(within(0, 99))
            .value(50);
        items()
            .with(record("Odd").method(add.infix("+")))
            .with(numbers("Step", 0, 9).unrestricted())
            .with(record("Step").provides("Odd"))
            .with(digit())
    };
    let using = |element: E, count: i32, index: E, then: [S; 2]| {
        let [first, second] = then;
        checked(
            steps(),
            lent("all", array_of(element, count))
                .param("s", "Step")
                .param("t", "Step")
                .body([fix("at", index), first, second]),
        )
    };
    let sum = || name("s") + "t";
    for (at, (element, then)) in [
        (two("Item"), first_of_row as fn(E) -> [S; 2]),
        (name("Item"), |index| keeping(all(index))),
        (name("Digit"), |index| part_of(index, 1, 1)),
        (name("Digit"), |index| part_of(0, index, 50)),
    ]
    .into_iter()
    .enumerate()
    {
        let named = using(element.clone(), 100, sum(), then(name("at")));
        assert_eq!(named, Ok(()), "function {at}");
        let written = using(element.clone(), 100, sum(), then(sum()));
        assert_eq!(written, Ok(()), "function {at}");
        // Within 18, as the sum of two digits is, but not within what the operator gives.
        let summed = using(element, 19, sum(), then(sum()));
        assert_eq!(summed, Err(SourceCheckError::Unproved), "function {at}");
    }
}

fn first_of_row(index: E) -> [S; 2] {
    [fix("seen", all(index).at(0).dot("n")), name("seen").into()]
}

/// A linear domain keeps its number to its own methods, so indexing with one does not end it.
#[test]
fn a_linear_number_is_not_used_up_as_an_index() {
    let using = |slot: Declaration, function: Function| {
        let end = ast_build::function("end")
            .bare("self")
            .body([ret_nothing()]);
        checked(
            items()
                .with(slot)
                .with(record("Slot").method(end))
                .with(digit()),
            function.param("s", "Slot"),
        )
    };
    for (at, function) in [
        lent("pair", two("Item")).body(keeping(pair("s"))),
        lent("grid", rows()).value(grid("s", 0).dot("n")),
        lent("pair", two("Item")).value(see(pair("s"))),
        lent("all", two("Digit")).body(part_of("s", 1, 1)),
    ]
    .into_iter()
    .enumerate()
    {
        let slot = || numbers("Slot", 0, 1);
        assert_eq!(
            using(slot(), function.clone()),
            Err(SourceCheckError::Type),
            "function {at}"
        );
        assert_eq!(
            using(slot().unrestricted(), function),
            Ok(()),
            "function {at}"
        );
    }
}

/// An index may call something: it is run once, however often the place is gone through.
#[test]
fn an_index_that_calls_is_worked_out_once() {
    let using = |body: Vec<S>| {
        lent("grid", rows())
            .param("item", "Item")
            .param("other", "Item")
            .body(body)
    };
    let at = |item: &str| spend(name(item)) % 2;
    let both = || grid(at("item"), at("other"));
    let kept = |place: E| Vec::from(keeping(place));
    accepted([
        using(vec![both().dot("n").into()]),
        using(vec![both().dot("size").into()]),
        using(vec![see(both()).into()]),
        using(kept(both())),
        using(kept(call("back", [both()]))),
    ]);
    refused(
        SourceCheckError::UseAfterMove,
        [
            using(vec![grid(at("item"), at("item")).dot("n").into()]),
            using(vec![
                fix("seen", see(both())),
                (spend(name("item")) + "seen").into(),
            ]),
        ],
    );
    refused(
        SourceCheckError::Unproved,
        [using(kept(grid(spend(name("item")) % 3, at("other"))))],
    );
    refused(
        SourceCheckError::BorrowConflict,
        [lent_mut("grid", rows()).body([
            fix_as("p", borrowed("Item"), grid(0, 0)),
            fix("seen", grid(reset(grid(0, 0)) % 2, 0).dot("n")),
            (name("p").dot("n") + "seen").into(),
        ])],
    );
}

/// An element of an array held here is lent for as long as its borrow is read, and the array is
/// whole until then.
#[test]
fn a_borrow_of_an_element_held_here_keeps_the_array_whole() {
    let places = || {
        [
            pair(0),
            pair("i"),
            call("back", [pair(0)]),
            call("back", [pair("i")]),
        ]
    };
    let kept = |place: E, then: Vec<S>| {
        let mut body: Vec<S> = vec![bind("pair", "given"), fix_as("p", borrowed("Item"), place)];
        body.extend(then);
        owned("given", two("Item")).body(body)
    };
    let read = |to: &str| fix(to, name("p").dot("n"));
    accepted(places().map(|place| {
        kept(
            place,
            vec![read("seen"), finish(name("pair")), name("seen").into()],
        )
    }));
    let after = |between: fn() -> Vec<S>| {
        places().map(|place| {
            let mut then = between();
            then.push(name("p").dot("n").into());
            kept(place, then)
        })
    };
    refused(
        SourceCheckError::BorrowConflict,
        after(|| vec![finish(name("pair"))]),
    );
    refused(
        SourceCheckError::BorrowConflict,
        after(|| vec![fix("done", spend(pair(1)))]),
    );
    refused(
        SourceCheckError::BorrowConflict,
        after(|| vec![fix("done", reset(pair(1)))]),
    );
    refused(SourceCheckError::Unconsumed, after(Vec::new));
    refused(
        SourceCheckError::UseAfterMove,
        places().map(|place| {
            owned("pair", two("Item")).body([
                fix("done", spend(pair(0))),
                fix_as("p", borrowed("Item"), place),
                name("p").dot("n").into(),
            ])
        }),
    );
}

/// A field lent to a call that hands back a borrow of it is still owed by its record alone.
#[test]
fn a_borrowed_field_is_owed_by_its_record() {
    let kept = |then: Vec<S>| {
        let mut body: Vec<S> = vec![
            fix_as(
                "p",
                borrowed("Item"),
                call("back", [name("outer").dot("inner")]),
            ),
            fix("seen", name("p").dot("n")),
        ];
        body.extend(then);
        owned("outer", "Outer").body(body)
    };
    accepted([kept(vec![(call("open", [name("outer")]) + "seen").into()])]);
    refused(
        SourceCheckError::Unconsumed,
        [kept(vec![name("seen").into()])],
    );
}

/// Each index is what it was when it was reached, whatever a later one changes.
#[test]
fn a_later_index_does_not_change_an_earlier_one() {
    let zero = || {
        function("zero")
            .passed_as("k", Convention::Mut, within(0, 9))
            .gives(within(0, 1))
            .leaves("k", 0)
            .body([assign("k", 0), int(1).into()])
    };
    let using = |place: E, read: fn(E) -> E| {
        checked(
            items().with(zero()),
            lent("grid", rows()).body([bind_as("k", within(0, 9), 5), read(place).into()]),
        )
    };
    let zeroed = || call("zero", [name("k")]);
    for read in [|place: E| place.dot("n"), |place: E| place.dot("size"), see] {
        assert_eq!(
            using(grid("k", zeroed()), read),
            Err(SourceCheckError::Unproved)
        );
        assert_eq!(using(grid(zeroed(), "k"), read), Ok(()));
    }
}

fn cell(n: i128) -> E {
    name("Cell").call_named([("n", int(n))])
}

/// An element that may be copied is still lent where the call may hand back a borrow of it.
#[test]
fn a_borrow_of_an_element_that_may_be_copied_holds_the_array() {
    let using = |place: fn() -> E, between: Option<S>| {
        let mut body: Vec<S> = vec![
            bind("cells", array([cell(1), cell(2)])),
            fix_as("p", borrowed("Cell"), call("keep", [place()])),
        ];
        body.extend(between);
        body.push(name("p").dot("n").into());
        function("f")
            .param("i", within(0, 1))
            .gives(within(0, 9))
            .body(body)
    };
    let fixture = || {
        source()
            .with(record("Cell").field("n", within(0, 9)).unrestricted())
            .with(
                function("keep")
                    .passed_as("cell", Convention::Ref, "Cell")
                    .gives(borrowed("Cell"))
                    .value("cell"),
            )
    };
    for place in [|| name("cells").at(0), || name("cells").at("i")] {
        let change = assign(name("cells").at(0), cell(7));
        assert_eq!(checked(fixture(), using(place, None)), Ok(()));
        assert_eq!(
            checked(fixture(), using(place, Some(change))),
            Err(SourceCheckError::BorrowConflict)
        );
    }
    let escaping = function("f").gives(borrowed("Cell")).body([
        bind("cells", array([cell(1), cell(2)])),
        call("keep", [name("cells").at(0)]).into(),
    ]);
    assert_eq!(
        checked(fixture(), escaping),
        Err(SourceCheckError::BorrowEscape)
    );
}
