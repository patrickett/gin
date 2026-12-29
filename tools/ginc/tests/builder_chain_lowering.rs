//! A postfix chain on call results lowers to MLIR and computes what the source says.
#[path = "support/package.rs"]
mod support;
use std::process::Command;

const SOURCE: &str = "\
Div has
    kids in 0 to 9
    child(self end where self.kids < 9) out Div where out.kids = self.kids + 1:
        self is Div(kids)
        Div(kids: kids + 1)
    end(self end) in 0 to 9:
        self is Div(kids)
        kids

two() in 0 to 9: Div(kids: 0).child.child.end
";

fn emit(source: &str) -> String {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("input.gin");
    std::fs::write(&path, source).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "mlir"])
        .arg(&path)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

const SYMBOL: &str = "\
#unrestricted
Symbol is .Putchar or .Labs

Symbol has
    flip(self) Symbol: when self is
        .Putchar then Symbol.Labs
        .Labs then Symbol.Putchar
    code(self) in 0 to 1: when self is
        .Putchar then 0
        .Labs then 1

";

#[test]
fn a_chain_on_a_union_parameter_calls_each_link_in_order() {
    let text = emit(&format!(
        "{SYMBOL}answer(s Symbol) in 0 to 1: s.flip.flip.code\n"
    ));
    let flip = text.find("func.call @Symbol.flip").expect(&text);
    let code = text.find("func.call @Symbol.code").expect(&text);
    assert!(flip < code, "{text}");
    assert_eq!(text.matches("func.call @Symbol.flip").count(), 2, "{text}");
}

#[test]
fn a_grouped_receiver_lowers_like_the_ungrouped_chain() {
    let text = emit(&format!(
        "{SYMBOL}answer(s Symbol) in 0 to 1: (s.flip).flip.code\n"
    ));
    assert_eq!(text.matches("func.call @Symbol.flip").count(), 2, "{text}");
}

#[test]
fn a_chain_from_a_written_out_variant_lowers() {
    let text = emit(&format!(
        "{SYMBOL}answer() in 0 to 1: Symbol.Labs.flip.flip.code\n"
    ));
    assert!(text.contains("func.func @answer"), "{text}");
}

#[test]
fn a_chain_of_call_results_emits_and_returns_the_count_of_links() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("input.gin");
    std::fs::write(&path, SOURCE).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "mlir"])
        .arg(&path)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("func.func @two"), "{text}");
    assert!(text.contains("= arith.constant 2 : i8"), "{text}");
}

const GENERIC: &str = "\
Sized has
    size(self ref) in 0 to 9

#unrestricted
Leaf has Sized
    n in 0 to 9
    size(self ref) in 0 to 9: self.n

#unrestricted
Pair(first has Sized, second has Sized) has Sized
    left first
    right second
    size(self ref) in 0 to 9: (self.left.size + self.right.size) % 10

#unrestricted
Div(kids has Sized) has Sized
    inner kids
    more(self end) Div(Pair(kids, Leaf)):
        self is Div(inner)
        Div(inner: Pair(left: inner, right: Leaf(n: 1)))
    child(self end, next has Sized, value next) Div(Pair(kids, next)):
        self is Div(inner)
        Div(inner: Pair(left: inner, right: value))
    size(self ref) in 0 to 9: self.inner.size

div(n in 0 to 9) Div(Leaf): Div(inner: Leaf(n: n))

wrap(kids has Sized, inner kids) Div(Pair(Pair(kids, Leaf), Leaf)): Div(inner).more.more

";

/// Each spelling of the same tree lowers to a body and gives the sum of its leaves.
#[test]
fn a_chain_on_a_generic_record_is_recorded_and_runs() {
    for (value, expected) in [
        ("Div(inner: Leaf(n: n)).more", 1),
        ("Div(inner: Leaf(n: n)).more.more", 2),
        ("div(n).more", 1),
        ("wrap(Leaf(n: n))", 2),
        ("wrap(Leaf(n: n)).more", 3),
        ("Div(inner).more", 1),
        ("Div(inner).child(Leaf(n: 2)).more", 3),
        ("div(n).child(Leaf(n: 2)).more", 3),
        (
            "Div(inner: Leaf(n: n)).child(Leaf(n: 2)).child(Leaf(n: 3))",
            5,
        ),
        (
            "(Div(inner: Leaf(n: n)).child(Leaf(n: 2))).child(Leaf(n: 3))",
            5,
        ),
        (
            "Div(inner: Leaf(n: n)).child(Div(inner: Leaf(n: 2)).more).more",
            4,
        ),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let source = format!(
            "{GENERIC}#entry\nstart(n in 0 to 9) in 0 to 255:\n    inner: Leaf(n: n)\n    page: {value}\n    page.size\n"
        );
        support::write_program(directory.path(), "app", &source);
        let program = directory.path().join("program");
        let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
            .args(["--emit", "exe", "--output"])
            .arg(&program)
            .arg(directory.path())
            .output()
            .unwrap();
        assert!(output.status.success(), "{value}: {output:?}");
        for n in [0, 4] {
            assert_eq!(
                support::status(&program, n),
                Some(n as i32 + expected),
                "{value}"
            );
        }
    }
}
