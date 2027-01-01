#![allow(dead_code)]
use ast_build::Function;
use ast_build::S;
use ast_build::Source;
use ast_build::function;
use i256::I256;
use typecheck::CheckedSourceBody;
use typecheck::CheckedSourceBodyKind;
use typecheck::CheckedSourceBodyKind as Kind;
use typecheck::Evaluated;
use typecheck::{CheckedSourceFile, Limits, SourceCheckError, check_file};

/// Checks the tree alone. Beyond the source a note quotes, what the checker makes of it may not
/// depend on there being text.
pub fn check(source: &Source) -> Result<CheckedSourceFile, SourceCheckError> {
    let written = source.written();
    let checked = check_file(&source.tree(), Limits::default());
    assert_eq!(
        without_wording(checked.clone()),
        without_wording(check_file(&written, Limits::default())),
        "with and without its text:\n{}",
        written.text
    );
    checked
}

fn without_wording(
    mut checked: Result<CheckedSourceFile, SourceCheckError>,
) -> Result<CheckedSourceFile, SourceCheckError> {
    for note in checked.iter_mut().flat_map(|file| &mut file.notes) {
        note.explanation = diagnostic::Explanation::new(String::new(), None, Vec::new());
    }
    checked
}

pub fn budget(flow: bool, amount: u32) -> Limits {
    if flow {
        Limits {
            flow_work_max: amount,
            ..Limits::default()
        }
    } else {
        Limits {
            work_max: amount,
            ..Limits::default()
        }
    }
}

pub fn f(body: impl Into<Vec<S>>) -> Function {
    function("f").body(body)
}

pub fn int(value: i64) -> Evaluated {
    Evaluated::Integer(I256::from(value))
}

/// The node the single `return` of the body yields.
pub fn returned(body: &CheckedSourceBody) -> &CheckedSourceBodyKind {
    let CheckedSourceBodyKind::Block { result, .. } = body.expressions[body.root as usize].kind
    else {
        panic!("root is a block");
    };
    let CheckedSourceBodyKind::Return { value } = body.expressions[result as usize].kind else {
        panic!("block ends in a return");
    };
    &body.expressions[value as usize].kind
}

pub fn root_integer(file: &CheckedSourceFile, name: &str) -> Option<i128> {
    let at = file.functions.iter().position(|f| f.name == name)?;
    let body = file.bodies[at].as_ref()?;
    let Kind::Block { result, .. } = &body.expressions[body.root as usize].kind else {
        return None;
    };
    let Kind::Return { value } = body.expressions[*result as usize].kind else {
        return None;
    };
    match &body.expressions[value as usize].kind {
        Kind::Integer(n) => Some(n.as_i128()),
        _ => None,
    }
}
