#![allow(dead_code)]

use std::path::Path;
use std::process::Command;

/// The instructions of `symbol` in the objects of the directory `out`, without its `ret`.
pub fn disassembled(out: &Path, symbol: &str) -> Vec<String> {
    let objects: Vec<_> = std::fs::read_dir(out)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == "o"))
        .collect();
    let dump = Command::new("objdump")
        .args(["-d", "--no-show-raw-insn", "--no-leading-addr"])
        .arg(format!("--disassemble-symbols=_{symbol}"))
        .args(&objects)
        .output()
        .unwrap();
    let text = String::from_utf8(dump.stdout).unwrap();
    let start = text
        .lines()
        .position(|line| line.trim_end() == format!("<_{symbol}>:"))
        .unwrap_or_else(|| panic!("no {symbol} in\n{text}"));
    text.lines()
        .skip(start + 1)
        .take_while(|line| !line.trim().is_empty())
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|line| line != "ret")
        .collect()
}
