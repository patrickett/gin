//! A path into a package as written, `lib.util.five` or `app.math.Box`: its names and the one
//! under the cursor, read from the syntax tree. Whether the first name is a package's, and what
//! the others name, is for hover and go-to-definition to decide.

use ast::SourceFile;

use crate::at::named_at;

/// The names of the path at `offset` up to and including the one under it. `None` off a name,
/// for one name alone, and for names that follow an expression (`f().lib.util`), which are
/// fields and not a path.
pub fn written_path(file: &SourceFile, offset: usize) -> Option<Vec<String>> {
    let path = named_at(file, offset)?.path?;
    Some(path.written().into_iter().map(str::to_owned).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(text: &str, offset: usize) -> Option<Vec<String>> {
        written_path(&parser::parse(text).unwrap().file, offset)
    }

    #[test]
    fn the_names_before_the_cursor_and_the_one_under_it() {
        let text = "run() in 0 to 9: app.math.double(lib.util.five())";
        let at = |name: &str| text.find(name).unwrap() + 1;
        assert_eq!(
            path(text, at("double")),
            Some(vec!["app".into(), "math".into(), "double".into()])
        );
        assert_eq!(
            path(text, at("math")),
            Some(vec!["app".into(), "math".into()])
        );
        assert_eq!(path(text, at("lib")), Some(vec!["lib".into()]));
        assert_eq!(path(text, at("run")), None);
    }

    #[test]
    fn fields_of_an_expression_and_dot_cases_are_no_path() {
        assert_eq!(path("x: f().lib.util", 12), None);
        assert_eq!(path("x: .Overflow", 5), None);
        assert_eq!(path("x: 0..lib", 8), None);
    }
}
