//! A postfix chain on call results lowers to MLIR and computes what the source says.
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
