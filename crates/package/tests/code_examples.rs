//! What `ginc explain` shows is true: a program with the mistake is told of it by that code, and
//! the program without it is accepted, with no warning.
use diagnostic::code::{Code, DiagnosticCode};
use typecheck::{Limits, check_module_diagnostic};

fn told(text: &str) -> Vec<DiagnosticCode> {
    let file = match parser::parse_strict(text) {
        Ok(file) => file,
        Err(errors) => return errors.iter().map(|error| error.code).collect(),
    };
    match check_module_diagnostic("example", &file, &[], Limits::default()) {
        Ok(module) => {
            let notes = module.checked().notes.iter();
            notes.map(|note| note.kind.code().into()).collect()
        }
        Err(failure) => vec![failure.code.into()],
    }
}

#[test]
fn each_mistake_is_told_by_its_code_and_gone_without_it() {
    let mut untrue = Vec::new();
    for code in DiagnosticCode::all() {
        let Some(example) = &code.entry().example else {
            continue;
        };
        let wrong = told(example.wrong);
        if !wrong.contains(&code) {
            untrue.push(format!("{code} gives {wrong:?}:\n{}", example.wrong));
        }
        let right = told(example.right);
        if !right.is_empty() {
            untrue.push(format!("{code} still gives {right:?}:\n{}", example.right));
        }
    }
    assert!(untrue.is_empty(), "{}", untrue.join("\n"));
}
