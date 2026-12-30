//! Element access through a borrowed array (`data ref [element; len]`): the bound is proved from
//! the sibling length, a borrow reads without moving, and a linear element is never moved out
//! by index.
mod support;

use ast::Convention;
use ast_build::{
    E, Function, Source, Ty, array_of, assign, borrowed, function, given, name, record, ret,
    ret_nothing, source, take, within,
};
use support::check;
use typecheck::SourceCheckError;

fn window(method: Function) -> Source {
    source()
        .with(
            record("Token").field("n", within(0, 9)).method(
                function("end")
                    .bare("self")
                    .body([take("self", "Token", ["n"]), ret_nothing()]),
            ),
        )
        .with(
            record("Window")
                .over("element")
                .field("len", within(0, 100))
                .field("data", borrowed(array_of("element", "len")))
                .method(method),
        )
}

fn len() -> E {
    name("self").dot("len")
}

fn element(index: impl Into<E>) -> E {
    name("self").dot("data").at(index)
}

/// `peek(self ref, index ...) ref element`, reading the element at `index`
fn peek(index: Ty) -> Source {
    window(
        function("peek")
            .passed("self", Convention::Ref)
            .param("index", index)
            .gives(borrowed("element"))
            .body([element("index").into()]),
    )
}

/// A method of a window that has an element.
fn of_some(name: &str) -> Function {
    function(name).passed_as("self", Convention::Ref, given(len().greater(0)))
}

#[test]
fn a_borrow_of_an_element_below_the_length_is_accepted() {
    check(&peek(within(0, 100).given(name("index").less(len())))).unwrap();
}

#[test]
fn an_index_not_below_the_length_is_unproved() {
    assert_eq!(
        check(&peek(within(0, 100))),
        Err(SourceCheckError::Unproved)
    );
    assert_eq!(
        check(&peek(within(0, 100).given(name("index").at_most(len())))),
        Err(SourceCheckError::Unproved)
    );
}

#[test]
fn a_linear_element_is_not_moved_out_by_index() {
    for name in ["steal", "copy_out"] {
        let moved = of_some(name).gives("element").body([ret(element(0))]);
        assert_eq!(
            check(&window(moved)),
            Err(SourceCheckError::MoveOutOfBorrow)
        );
    }
}

#[test]
fn a_write_through_a_ref_view_is_refused() {
    let poke = of_some("poke")
        .param("value", "element")
        .body([assign(element(0), "value"), ret_nothing()]);
    assert!(check(&window(poke)).is_err());
}
