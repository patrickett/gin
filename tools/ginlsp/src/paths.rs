//! A path into a package as written, `lib.util.five` or `app.math.Box`: its names and the one
//! under the cursor. Only the tree is read; whether the first name is a package's, and what
//! the others name, is for hover and go-to-definition to decide.

use ast::{Expr, Expression, SourceFile, SyntaxNodeKind};

/// The names of the path at byte `offset` up to and including the one under it. `None` off a
/// name, for one name alone, and for names that follow an expression (`f().lib.util`), which
/// are fields and not a path.
pub fn written_path(file: &SourceFile, offset: usize) -> Option<Vec<&str>> {
    path_touching(file, offset).or_else(|| {
        let before = file.text.get(..offset)?.char_indices().next_back()?.0;
        path_touching(file, before)
    })
}

fn path_touching(file: &SourceFile, offset: usize) -> Option<Vec<&str>> {
    let found = file.node_at_offset(offset)?;
    if !matches!(found.node.kind, SyntaxNodeKind::Name(_)) {
        return None;
    }
    let mut members = found.ancestors.iter().rev().filter_map(|node| {
        let SyntaxNodeKind::Expression(expression) = node.kind else {
            return None;
        };
        Some(expression)
    });
    let under = members.next()?;
    let path = names(under)?;
    let continues = members.next().is_some_and(|outer| {
        matches!(&outer.value, Expr::Member { base, .. } | Expr::IncompleteMember { base }
            if std::ptr::eq(&raw const **base, under))
    });
    (path.len() >= 2 || continues).then_some(path)
}

fn names(expression: &Expression) -> Option<Vec<&str>> {
    match &expression.value {
        Expr::Name(name) => Some(vec![name]),
        Expr::Member { base, name } => {
            let mut path = names(base)?;
            path.push(&name.value);
            Some(path)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path_at(text: &str, offset: usize) -> Option<Vec<String>> {
        let file = parser::parse(text).unwrap().file;
        written_path(&file, offset).map(|path| path.into_iter().map(str::to_owned).collect())
    }

    #[test]
    fn the_names_before_the_cursor_and_the_one_under_it() {
        let text = "run() in 0 to 9: app.math.double(lib.util.five())\n";
        let path = |name: &str| {
            let start = text.find(name).unwrap();
            let found = path_at(text, start);
            for offset in start..=start + name.len() {
                assert_eq!(path_at(text, offset), found, "{name} at {offset}");
            }
            found.map(|path| path.join("."))
        };
        assert_eq!(path("double").as_deref(), Some("app.math.double"));
        assert_eq!(path("math").as_deref(), Some("app.math"));
        assert_eq!(path("lib").as_deref(), Some("lib"));
        assert_eq!(path("five").as_deref(), Some("lib.util.five"));
        assert_eq!(path("run"), None);
    }

    #[test]
    fn a_path_over_two_lines_is_one_path_and_one_in_a_comment_is_none() {
        let text = "f(): app.math\n    .double() -- app.math.half\n";
        let at = |name: &str| path_at(text, text.find(name).unwrap());
        assert_eq!(at("double").unwrap(), ["app", "math", "double"]);
        assert_eq!(at("half"), None);
    }

    #[test]
    fn an_unfinished_path_and_an_import_are_paths() {
        let text = "f(): app.math.\n";
        assert_eq!(path_at(text, 10).unwrap(), ["app", "math"]);
        let text = "app.math use double\n";
        assert_eq!(path_at(text, 5).unwrap(), ["app", "math"]);
    }

    #[test]
    fn fields_of_an_expression_and_dot_cases_are_no_path() {
        assert_eq!(path_at("x: f().lib.util\n", 12), None);
        assert_eq!(path_at("x: .Overflow\n", 5), None);
    }
}
