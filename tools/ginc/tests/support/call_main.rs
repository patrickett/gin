//! A `main` for `lli` that calls functions of a lowered module, in the widths they take and
//! give back.

#![allow(dead_code)]

use std::cmp::Ordering;

/// `module` with a `main` that calls `function` with the number of arguments less one, in the
/// width the function takes it in, and exits with what the function gives back.
pub fn with_main(module: &str, function: &str) -> String {
    let (parameters, result) = signature(module, function);
    let argument = parameters[0].0;
    let (argument_ops, n) = resize("%count", (32, true), argument, "n");
    let (result_ops, out) = resize("%r", result, 32, "out");
    let result = result.0;
    module.replacen(
        "module {",
        &format!(
            "module {{\n  func.func @main(%argc: i32) -> i32 {{\n    %one = arith.constant 1 : i32\n    %count = arith.subi %argc, %one : i32\n{argument_ops}    %r = func.call @{function}({n}) : (i{argument}) -> i{result}\n{result_ops}    return {out} : i32\n  }}"
        ),
        1,
    )
}

/// The bits of each register `function` of `module` takes, and of the one it gives back, and
/// whether each is extended by its sign.
pub fn signature(module: &str, function: &str) -> (Vec<(u32, bool)>, (u32, bool)) {
    let start = module
        .find(&format!("func.func @{function}("))
        .unwrap_or_else(|| panic!("no `{function}` in {module}"));
    let header = module[start..].lines().next().unwrap();
    let (parameters, result) = header.split_once(") -> ").unwrap();
    let parameters = parameters
        .split("%arg")
        .skip(1)
        .map(|parameter| register(&parameter[parameter.find(": ").unwrap() + 2..]))
        .collect();
    (parameters, register(result.trim_start_matches('(')))
}

fn register(text: &str) -> (u32, bool) {
    let text = text.trim_start_matches('i');
    let digits: String = text.chars().take_while(char::is_ascii_digit).collect();
    let signed = !text[digits.len()..].starts_with(" {llvm.zeroext}");
    (digits.parse().unwrap(), signed)
}

/// The ops that make `value`, of `from` bits and signed or not, into `to` bits, and the value
/// they make, named `%{name}`.
pub fn resize(value: &str, (from, signed): (u32, bool), to: u32, name: &str) -> (String, String) {
    let operation = match from.cmp(&to) {
        Ordering::Equal => return (String::new(), value.to_owned()),
        Ordering::Less if signed => "arith.extsi",
        Ordering::Less => "arith.extui",
        Ordering::Greater => "arith.trunci",
    };
    (
        format!("    %{name} = {operation} {value} : i{from} to i{to}\n"),
        format!("%{name}"),
    )
}
