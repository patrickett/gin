//! Calls whose results borrow from their arguments (stored borrows, slice 4): the borrow is
//! inferred from the verified body, and a result that borrows a local is rejected.
#[path = "support/said.rs"]
mod said;
use said::said;
use typecheck::{CheckedSourceFile, Limits, SourceCheckError, check_file};

fn check(text: &str) -> Result<CheckedSourceFile, SourceCheckError> {
    let file = parser::parse_strict(text).expect("strict fixture");
    check_file(&file, Limits::default())
}

fn accepts(source: &str) {
    assert!(check(source).is_ok(), "{source}: {:?}", check(source));
}

fn rejects(source: &str, error: SourceCheckError) {
    assert_eq!(check(source), Err(error), "{source}");
}

const BASE: &str = "\
#unrestricted
Byte is in 0 to 255
Cell has x in 0 to 9
";

#[test]
fn a_ref_result_is_a_borrow_of_a_parameter() {
    accepts(&format!(
        "{BASE}first(c ref Cell) ref Cell: c\nmain(): return\n"
    ));
}

const VIEW: &str = "\
#unrestricted
Length is in 0 to 4096
View(element) has
  len Length
  data ref [element; len]

  borrow(self ref, index Length where index < self.len) ref element:
    self.data.[index]
";

#[test]
fn a_view_lends_one_element() {
    accepts(&format!("{VIEW}main(): return\n"));
}

const HOLDER: &str = "\
Cell has x in 0 to 9
Holder has
  cell Cell
  look(self ref) ref Cell: self.cell
  poke(self mut) ref Cell: self.cell
  first(self ref, other ref Holder) ref Cell: self.cell
  second(self ref, other ref Holder) ref Cell: other.cell
peek(c ref Cell): return
bump(h mut Holder): return
eat(h Holder):
  h is Holder(cell)
  cell is Cell(x)
  return
";

fn go(body: &str) -> String {
    let inner: String = body.lines().map(|line| format!("  {line}\n")).collect();
    format!(
        "{HOLDER}go(flag in 0 to 1):\n  h: Holder(cell: Cell(x: 3))\n  g: Holder(cell: Cell(x: 4))\n{inner}  eat(h)\n  eat(g)\n  return\n"
    )
}

fn scoped(body: &str) -> String {
    let inner: String = body.lines().map(|line| format!("    {line}\n")).collect();
    format!(
        "{HOLDER}go(flag in 0 to 1):\n  h: Holder(cell: Cell(x: 3))\n  g: Holder(cell: Cell(x: 4))\n  when flag = 0\n{inner}  eat(h)\n  eat(g)\n  return\n"
    )
}

#[test]
fn a_result_keeps_its_source_borrowed_while_it_is_live() {
    // The result is gone with its block, so the source may be moved afterwards.
    accepts(&scoped("c := h.look\npeek(c)"));
    // While it is in scope the source cannot be moved or lent `mut`.
    rejects(
        &go("c := h.look\neat(h)\npeek(c)").replace("  eat(h)\n  eat(g)", "  eat(g)"),
        SourceCheckError::BorrowConflict,
    );
}

#[test]
fn only_the_arguments_the_body_returned_stay_borrowed() {
    // `second` borrows from `other`: `h` is free to change, `g` is not.
    accepts(&scoped("c := h.second(g)\nbump(h)\npeek(c)"));
    rejects(
        &scoped("c := h.second(g)\nbump(g)\npeek(c)"),
        SourceCheckError::BorrowConflict,
    );
    // `first` borrows from `self` only.
    accepts(&scoped("c := h.first(g)\nbump(g)\npeek(c)"));
    rejects(
        &scoped("c := h.first(g)\nbump(h)\npeek(c)"),
        SourceCheckError::BorrowConflict,
    );
}

#[test]
fn a_live_result_blocks_a_mutable_borrow_of_its_source() {
    rejects(
        &scoped("c := h.look\nd: h.poke\npeek(c)\npeek(d)"),
        SourceCheckError::BorrowConflict,
    );
    rejects(
        &scoped("c := h.look\nbump(h)\npeek(c)"),
        SourceCheckError::BorrowConflict,
    );
    // Once the result is gone the source is free again, and two shared results coexist.
    accepts(&scoped("c := h.look\nd := h.look\npeek(c)\npeek(d)"));
    accepts(&scoped("bump(h)\nc := h.look\npeek(c)"));
}

#[test]
fn a_result_that_borrows_an_owned_parameter_escapes() {
    rejects(
        &format!("{HOLDER}stolen(h Holder) ref Cell: h.cell\n"),
        SourceCheckError::BorrowEscape,
    );
    rejects(
        &format!("{HOLDER}local() ref Cell:\n  h: Holder(cell: Cell(x: 1))\n  h.cell\n"),
        SourceCheckError::BorrowEscape,
    );
}

#[test]
fn a_result_passes_through_a_wrapper() {
    let wrapper = format!("{HOLDER}via(h ref Holder) ref Cell: return h.look\n");
    accepts(&format!("{wrapper}main(): return\n"));
}

const VIEWS: &str = "\
Cell has x in 0 to 9
View has
  data ref Cell
  look(self ref) ref Cell: self.data
Owner has
  cell Cell
  view(self ref) View: return View(data: self.cell)
peek(c ref Cell): return
bump(o mut Owner): return
eat(o Owner):
  o is Owner(cell)
  cell is Cell(x)
  return
";

fn with_owner(body: &str) -> String {
    let inner: String = body.lines().map(|line| format!("    {line}\n")).collect();
    format!(
        "{VIEWS}go(flag in 0 to 1):\n  o: Owner(cell: Cell(x: 3))\n  when flag = 0\n{inner}  eat(o)\n  return\n"
    )
}

#[test]
fn a_returned_view_keeps_the_owner_borrowed() {
    accepts(&with_owner("v: o.view\npeek(v.data)"));
    rejects(
        &with_owner("v: o.view\nbump(o)\npeek(v.data)"),
        SourceCheckError::BorrowConflict,
    );
    accepts(&with_owner("bump(o)\nv: o.view\npeek(v.data)"));
}

#[test]
fn a_result_borrowed_through_a_view_keeps_what_the_view_borrows() {
    accepts(&with_owner("v: o.view\nc := v.look\npeek(c)"));
    // The result is a copy of the view's own borrow of `o`, so `o` stays borrowed even
    // when the view itself is no longer used.
    rejects(
        &with_owner("v: o.view\nc := v.look\nbump(o)\npeek(c)"),
        SourceCheckError::BorrowConflict,
    );
}

const OPAQUE: &str = "\
Cell has x in 0 to 9
Holder has
  cell Cell
#unchecked
cell_of: [0, 0, 64, 249, 192, 3, 95, 214] as (h ref Holder) ref Cell
peek(c ref Cell): return
bump(h mut Holder): return
eat(h Holder):
  h is Holder(cell)
  cell is Cell(x)
  return
";

fn with_opaque(body: &str) -> String {
    let inner: String = body.lines().map(|line| format!("    {line}\n")).collect();
    format!(
        "{OPAQUE}go(flag in 0 to 1):\n  h: Holder(cell: Cell(x: 3))\n  when flag = 0\n{inner}  eat(h)\n  return\n"
    )
}

#[test]
fn a_function_without_a_body_borrows_from_every_borrowed_argument() {
    accepts(&with_opaque("c := cell_of(h)\npeek(c)"));
    rejects(
        &with_opaque("c := cell_of(h)\nbump(h)\npeek(c)"),
        SourceCheckError::BorrowConflict,
    );
    accepts(&with_opaque("bump(h)\nc := cell_of(h)\npeek(c)"));
}

fn module(
    name: &str,
    text: &str,
    dependencies: &[&typecheck::CheckedSourceModule],
) -> Result<typecheck::CheckedSourceModule, SourceCheckError> {
    let source = parser::parse_strict(text).expect("valid syntax");
    typecheck::check_module(name, &source, dependencies, Limits::default())
}

#[test]
fn an_imported_function_keeps_its_result_sources() {
    let library = module(
        "lib.cells",
        "Cell has x in 0 to 9\nHolder has\n  cell Cell\n  look(self ref) ref Cell: self.cell\npeek(c ref Cell): return\nbump(h mut Holder): return\neat(h Holder):\n  h is Holder(cell)\n  cell is Cell(x)\n  return\n",
        &[],
    )
    .unwrap();
    let client = |body: &str| {
        let inner: String = body.lines().map(|line| format!("    {line}\n")).collect();
        module(
            "client",
            &format!("lib.cells use Cell, Holder, peek, bump, eat\ngo(flag in 0 to 1):\n  h: Holder(cell: Cell(x: 3))\n  when flag = 0\n{inner}  eat(h)\n  return\n"),
            &[&library],
        )
        .map(|_| ())
    };
    assert_eq!(client("c := h.look\npeek(c)"), Ok(()));
    assert_eq!(
        client("c := h.look\nbump(h)\npeek(c)"),
        Err(SourceCheckError::BorrowConflict)
    );
}

const PAIR: &str = "\
#unrestricted
Byte is in 0 to 255
#unrestricted
Side is .Left or .Right
Cell has x in 0 to 9
Pair has
  a Cell
  b Cell
first_of(p ref Pair) ref Cell: p.a
written_of(p mut Pair) mut Cell: p.a
make() Cell: Cell(x: 1)
peek(c ref Cell): return
bump(p mut Pair): return
drop(c Cell):
  c is Cell(x)
  return
eat(p Pair):
  p is Pair(a, b)
  drop(a)
  drop(b)
  return
";

fn chooser(pick: &str, body: &str) -> String {
    let inner: String = body.lines().map(|line| format!("    {line}\n")).collect();
    format!(
        "{PAIR}{pick}go(flag in 0 to 1, other in 0 to 1):\n  p: Pair(a: Cell(x: 3), b: Cell(x: 4))\n  when flag = 0\n{inner}  eat(p)\n  return\n"
    )
}

fn detail(source: &str, error: SourceCheckError) -> String {
    let file = parser::parse_strict(source).expect("strict fixture");
    let failure = typecheck::check_file_diagnostic(&file, Limits::default()).expect_err(source);
    assert_eq!(failure.error, error, "{source}");
    said(&failure).message
}

const CHOICES: [&str; 6] = [
    "pick(p ref Pair, first in 0 to 1, side Side) ref Cell: when first = 1 then p.a else p.b\n",
    "pick(p ref Pair, first in 0 to 1, side Side) ref Cell:\n  when first = 1 then p.a else (when side is .Left then p.b else p.a)\n",
    "pick(p ref Pair, first in 0 to 1, side Side) ref Cell: when side is\n  .Left then p.a\n  .Right then p.b\n",
    "pick(p ref Pair, first in 0 to 1, side Side) ref Cell:\n  when first = 1 return when side is .Left then p.a else p.b\n  p.b\n",
    "pick(p ref Pair, first in 0 to 1, side Side) ref Cell:\n  when\n    first = 1 then p.a\n    side is .Left then p.b\n    else first_of(p)\n",
    "pick(p ref Pair, first in 0 to 1, side Side) ref Cell: return when first = 1 then p.a else first_of(p)\n",
];

// A result declared `ref` lends the place each arm of a choice names, so the caller's source
// stays borrowed while the result is live: the choice is never a copy.
#[test]
fn a_borrowing_result_that_chooses_between_places_lends_the_chosen_place() {
    for pick in CHOICES {
        accepts(&chooser(pick, "c := pick(p, 1, Side.Left)\npeek(c)"));
        rejects(
            &chooser(pick, "c := pick(p, 1, Side.Left)\nbump(p)\npeek(c)"),
            SourceCheckError::BorrowConflict,
        );
    }
}

#[test]
fn a_mut_result_lends_each_arm_mut_so_a_shared_place_is_refused() {
    accepts(&chooser(
        "pick(p mut Pair, first in 0 to 1) mut Cell: when first = 1 then p.a else written_of(p)\n",
        "c: pick(p, 1)\npeek(c)",
    ));
    for pick in [
        "pick(p ref Pair, first in 0 to 1) mut Cell: when first = 1 then p.a else p.b\n",
        "pick(p mut Pair, q ref Pair, first in 0 to 1) mut Cell: when first = 1 then p.a else q.b\n",
        "pick(p ref Pair, first in 0 to 1) mut Cell: when first = 1 then first_of(p) else first_of(p)\n",
        "pick(b ref Byte) mut Byte: b\n",
        "pick(b ref Byte, c mut Byte, first in 0 to 1) mut Byte: when first = 1 then c else b\n",
        "pick(p ref Pair) mut Cell:\n  c ref Cell := p.a\n  c\n",
    ] {
        rejects(
            &chooser(pick, "peek(p.a)"),
            SourceCheckError::BorrowConflict,
        );
    }
    accepts(&chooser(
        "pick(b mut Byte, c mut Byte, first in 0 to 1) mut Byte: when first = 1 then c else b\n",
        "peek(p.a)",
    ));
}

#[test]
fn an_arm_of_a_borrowing_result_that_is_not_a_place_has_nothing_to_lend() {
    for pick in [
        "pick(p ref Pair) ref Cell: Cell(x: 1)\n",
        "pick(p ref Pair) ref Cell: make()\n",
        "pick(p ref Pair, first in 0 to 1) ref Cell: when first = 1 then p.a else Cell(x: 1)\n",
        "pick(p ref Pair, first in 0 to 1) ref Cell: when first = 1 then make() else p.b\n",
        "pick(p ref Pair, first in 0 to 1) ref Byte: when first = 1 then 3 else 4\n",
    ] {
        let message = detail(&chooser(pick, "peek(p.a)"), SourceCheckError::Type);
        assert!(message.contains("nothing to lend"), "{pick}: {message}");
    }
}

#[test]
fn an_arm_of_a_borrowing_result_may_not_lend_what_does_not_outlive_the_call() {
    for pick in [
        "pick(p ref Pair, q Pair, first in 0 to 1) ref Cell: when first = 1 then q.b else q.a\n",
        "pick(p ref Pair, first in 0 to 1) ref Cell:\n  mine: Pair(a: Cell(x: 1), b: Cell(x: 2))\n  when first = 1 then mine.a else mine.b\n",
        "pick(b ref Byte, first in 0 to 1) ref Byte:\n  mine: 3 as Byte\n  when first = 1 then b else mine\n",
        "pick(b Byte) ref Byte: b\n",
    ] {
        rejects(&chooser(pick, "peek(p.a)"), SourceCheckError::BorrowEscape);
    }
}

// A binding declared as a borrow lends each arm of a choice too; a binding or a field refuses a
// value.
#[test]
fn a_binding_or_field_declared_a_borrow_lends_each_arm_or_refuses_a_value() {
    let holder = "Holder has\n  cell ref Cell\n";
    accepts(&chooser(
        holder,
        "c ref Cell := when other = 0 then p.a else p.b\npeek(c)",
    ));
    rejects(
        &chooser(
            holder,
            "c ref Cell := when other = 0 then p.a else p.b\nbump(p)\npeek(c)",
        ),
        SourceCheckError::BorrowConflict,
    );
    for body in [
        "c ref Cell := Cell(x: 1)\npeek(c)",
        "c ref Cell := when other = 0 then p.a else make()\npeek(c)",
    ] {
        let message = detail(&chooser(holder, body), SourceCheckError::Type);
        assert!(message.contains("nothing to lend"), "{body}: {message}");
    }
    // A field takes a place or a borrow held in a local, never a value nor a choice.
    for body in [
        "h: Holder(cell: make())\npeek(h.cell)",
        "h: Holder(cell: when other = 0 then p.a else p.b)\npeek(h.cell)",
    ] {
        let message = detail(&chooser(holder, body), SourceCheckError::Type);
        assert!(
            message.contains("holds a borrow, not a value"),
            "{body}: {message}"
        );
    }
}

// What a `ref` parameter reaches is never lent `mut`, even when its type may be copied.
#[test]
fn a_ref_parameter_of_a_copyable_type_is_not_lent_to_a_mut_parameter() {
    for text in [
        "#unrestricted\nByte is in 0 to 255\nset(c mut Byte):\n  c :: 3\n  return\nf(b ref Byte):\n  set(b)\n  return\n",
        "#unrestricted\nByte is in 0 to 255\n#unrestricted\nCell has x Byte\nset(c mut Cell):\n  c.x :: 3\n  return\nf(b ref Cell):\n  set(b)\n  return\n",
    ] {
        rejects(text, SourceCheckError::BorrowConflict);
    }
}

const WINDOW: &str = "\
#unrestricted
Byte is in 0 to 255
#unrestricted
Window has
    bytes ref [Byte; 8]
";

/// The method a caller reaches through a trait is unknown there: what its result borrows has to
/// be in the trait's header, or the caller would let it outlive the array.
#[test]
fn a_provider_borrows_only_what_its_trait_says() {
    let given = |header: &str, provided: &str, result: &str, value: &str| {
        format!(
            "{WINDOW}{header} has\n    give(self ref, bytes ref [Byte; 8]) {result}\n#unrestricted\nGiver has {provided}\n    tag Byte\n    give(self ref, bytes ref [Byte; 8]) {value}\nmain(): return\n"
        )
    };
    let view = "Window: Window(bytes: bytes)";
    accepts(&given("Gives", "Gives", "Window", view));
    accepts(&given(
        "Gives(out)",
        "Gives(Byte)",
        "out",
        "Byte: bytes.[0]",
    ));
    rejects(
        &given("Gives(out)", "Gives(Window)", "out", view),
        SourceCheckError::BorrowEscape,
    );
    let several = ".Some(Window) or .None";
    rejects(
        &given(
            "Gives",
            "Gives",
            several,
            &format!("{several}: .Some(Window(bytes: bytes))"),
        ),
        SourceCheckError::BorrowEscape,
    );
    rejects(
        &format!(
            "{WINDOW}Again has\n    again(self ref) Self\n#unrestricted\nCopied has Again\n    bytes ref [Byte; 8]\n    again(self ref) Copied: Copied(bytes: self.bytes)\nmain(): return\n"
        ),
        SourceCheckError::BorrowEscape,
    );
}

/// A trait's method has no body to say what it borrows, so every argument lent stays borrowed
/// for as long as the view it returns, and a view inside a view holds the loan as well.
#[test]
fn a_view_keeps_its_loan_through_a_trait_and_inside_another_view() {
    let through = |go: &str| {
        format!(
            "{WINDOW}Gives has\n    give(self ref, bytes ref [Byte; 8]) Window\n{go}main(): return\n"
        )
    };
    accepts(&through(
        "go(t has Gives, given ref t, bytes ref [Byte; 8]) Window: given.give(bytes)\n",
    ));
    rejects(
        &through(
            "go(t has Gives, given ref t) Window:\n    local [Byte; 8]: [7; 8]\n    given.give(local)\n",
        ),
        SourceCheckError::BorrowEscape,
    );
    let nested = |write: &str| {
        format!(
            "{WINDOW}#unrestricted\nOuter has\n    window Window\nwrap(bytes ref [Byte; 8]) Outer: Outer(window: Window(bytes: bytes))\ngo() Byte:\n    local [Byte; 8]: [7; 8]\n    outer: wrap(local)\n{write}    outer.window.bytes.[0]\nmain(): return\n"
        )
    };
    accepts(&nested(""));
    rejects(
        &nested("    local.[0] :: 4\n"),
        SourceCheckError::BorrowConflict,
    );
    // A record that also owns something holds its borrow all the same.
    let mixed = |held: &str, made: &str| {
        format!(
            "{WINDOW}Token has\n    tag Byte\nMixed has\n    {held}\n    token Token\nwrap(bytes ref [Byte; 8]) Mixed: Mixed({made}, token: Token(tag: 1))\ngo() Mixed:\n    local [Byte; 8]: [7; 8]\n    wrap(local)\nmain(): return\n"
        )
    };
    for (held, made) in [
        ("bytes ref [Byte; 8]", "bytes: bytes"),
        ("window Window", "window: Window(bytes: bytes)"),
    ] {
        rejects(&mixed(held, made), SourceCheckError::BorrowEscape);
    }
}

/// A function is checked once for each way through it, and its result may borrow what any of
/// them returned a borrow of.
#[test]
fn a_result_borrows_what_every_way_through_the_function_does() {
    let pick = |write: &str| {
        format!(
            "{WINDOW}pick(a ref [Byte; 8], b ref [Byte; 8], n Byte) Window:\n    when n > 3 then Window(bytes: a) else Window(bytes: b)\ngo(n Byte) Byte:\n    one [Byte; 8]: [7; 8]\n    two [Byte; 8]: [8; 8]\n    window: pick(one, two, n)\n{write}    window.bytes.[0]\nmain(): return\n"
        )
    };
    accepts(&pick(""));
    rejects(
        &pick("    one.[0] :: 4\n"),
        SourceCheckError::BorrowConflict,
    );
    rejects(
        &pick("    two.[0] :: 4\n"),
        SourceCheckError::BorrowConflict,
    );
}

#[test]
fn a_union_keeps_the_loan_of_the_view_it_may_be() {
    let union = |function: &str| {
        format!(
            "{WINDOW}#unrestricted\nGone has\n    tag Byte\n#unrestricted\nMaybe is Window or Gone\nwrap(bytes ref [Byte; 8]) Maybe:\n    when bytes.[0] > 100 then Gone(tag: 1) else Window(bytes: bytes)\ncopied(from ref Maybe) Maybe: from\n{function}main(): return\n"
        )
    };
    let read = |write: &str| {
        union(&format!(
            "go() Byte:\n    local [Byte; 8]: [7; 8]\n    maybe: wrap(local)\n{write}    when maybe is\n        Window then maybe.bytes.[0]\n        Gone then 0\n"
        ))
    };
    accepts(&read(""));
    rejects(
        &read("    local.[0] :: 4\n"),
        SourceCheckError::BorrowConflict,
    );
    for returned in ["wrap(local)", "copied(wrap(local))"] {
        rejects(
            &union(&format!(
                "go() Maybe:\n    local [Byte; 8]: [7; 8]\n    {returned}\n"
            )),
            SourceCheckError::BorrowEscape,
        );
    }
}
