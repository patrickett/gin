//! `(name in domain of Domain: value)` is the value, checked in the domain; the name is not kept.
mod support;

use ast_build::{S, Source, bind, function, inline, name, source, within};
use support::check;

/// `name(n in 0 to 50) in 0 to upper`
fn of_fifty(name: &str, upper: i32, body: impl Into<Vec<S>>) -> Source {
    source().with(
        function(name)
            .param("n", within(0, 50))
            .gives(within(0, upper))
            .body(body),
    )
}

#[test]
fn a_value_that_fits_the_domain_passes() {
    let value = inline("value", within(0, 100), name("n") + 3);
    check(&of_fifty("widen", 100, [value.into()])).unwrap();
}

#[test]
fn a_value_that_may_not_fit_is_rejected() {
    let value = inline("value", within(0, 20), "n");
    assert!(check(&of_fifty("narrow", 20, [value.into()])).is_err());
}

#[test]
fn the_bound_name_does_not_leak() {
    let value = inline("value", within(0, 100), "n");
    assert!(check(&of_fifty("leak", 100, [value.into(), name("value").into()])).is_err());
}

#[test]
fn it_works_as_a_local_initializer_and_inside_arithmetic() {
    let next = ast_build::group(inline("m", within(0, 100), "n") + 1);
    check(&of_fifty(
        "bump",
        255,
        [bind("next", next), name("next").into()],
    ))
    .unwrap();
}
