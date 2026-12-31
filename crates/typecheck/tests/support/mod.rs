use ast_build::Source;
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
