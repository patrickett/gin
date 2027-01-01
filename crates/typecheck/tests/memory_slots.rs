//! Bytes as the address they start at, and markers that nothing needs.
mod support;

use ast::Convention;
use ast_build::{
    E, Function, S, Source, array_of, bind, borrowed_mut, function, int, name, numbers, record,
    ret, ret_nothing, source, take, within,
};
use support::check;
use typecheck::SourceCheckError;

fn with(function: impl Into<ast_build::Declaration>) -> Result<(), SourceCheckError> {
    check(&prelude().with(function)).map(|_| ())
}

fn prelude() -> Source {
    source()
        .with(numbers("Address", 0, int(u64::MAX.into())).unrestricted())
        .with(numbers("Byte", 0, 255).unrestricted())
        .with(numbers("Small", 0, 9).unrestricted())
        .with(
            record("Token").field("n", within(0, 9)).method(
                function("end")
                    .bare("self")
                    .body([take("self", "Token", ["n"]), ret_nothing()]),
            ),
        )
}

fn bytes(function: Function, length: impl Into<E>) -> Function {
    function.passed_as("bytes", Convention::Mut, array_of("Byte", length))
}

fn view(of: &str) -> S {
    bind("place", name(of).cast(borrowed_mut(array_of("Token", 1))))
}

#[test]
fn bytes_are_read_as_the_address_they_start_at() {
    let start = |ty: &str| {
        bytes(function("start"), 4)
            .gives(ty)
            .body([ret(name("bytes").cast(ty))])
    };
    assert_eq!(with(start("Address")), Ok(()));
    assert_eq!(with(start("Small")), Err(SourceCheckError::Type));
    let elements = bytes(function("elements"), 4).body([view("bytes"), ret_nothing()]);
    assert_eq!(with(elements.unchecked()), Err(SourceCheckError::Type));
}

#[test]
fn a_marker_nothing_needs_is_refused() {
    let plain = function("plain")
        .param("n", within(0, 9))
        .gives(within(0, 9))
        .body([ret("n")]);
    assert_eq!(with(plain.clone()), Ok(()));
    assert_eq!(with(plain.unchecked()), Err(SourceCheckError::Malformed));
}
