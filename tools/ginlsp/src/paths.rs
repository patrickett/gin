//! A path into a package as written, `lib.util.five` or `app.math.Box`: its names and the one
//! under the cursor. Only the text is read; whether the first name is a package's, and what
//! the others name, is for hover and go-to-definition to decide.

use crate::hover::word_at;

/// The dotted names around byte `offset`, each by its byte range, and the index of the one
/// that contains `offset`. `None` off a name, for one name alone, and for names that follow an
/// expression (`f().lib.util`), which are fields and not a path.
pub fn path_at(text: &str, offset: usize) -> Option<(Vec<(usize, usize)>, usize)> {
    let (start, end) = word_at(text, offset)?;
    let mut names = vec![(start, end)];
    while let Some(before) = text[..names[0].0].strip_suffix('.') {
        let (head, tail) = word_at(before, before.len())?;
        if tail != before.len() {
            return None;
        }
        names.insert(0, (head, tail));
    }
    let at = names.len() - 1;
    let mut right = end;
    while text[right..].starts_with('.') {
        let Some((head, tail)) = word_at(text, right + 1).filter(|&(head, _)| head == right + 1)
        else {
            break;
        };
        names.push((head, tail));
        right = tail;
    }
    (names.len() >= 2).then_some((names, at))
}

/// The names of the path at `offset` up to and including the one under it.
pub fn written_path(text: &str, offset: usize) -> Option<Vec<&str>> {
    let (names, at) = path_at(text, offset)?;
    Some(
        names[..=at]
            .iter()
            .map(|&(start, end)| &text[start..end])
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_names_before_the_cursor_and_the_one_under_it() {
        let text = "run() in 0 to 9: app.math.double(lib.util.five())";
        let at = |name: &str| text.find(name).unwrap() + 1;
        assert_eq!(
            written_path(text, at("double")),
            Some(vec!["app", "math", "double"])
        );
        assert_eq!(written_path(text, at("math")), Some(vec!["app", "math"]));
        assert_eq!(written_path(text, at("lib")), Some(vec!["lib"]));
        assert_eq!(path_at(text, at("lib")).unwrap().0.len(), 3);
        assert_eq!(written_path(text, at("run")), None);
    }

    #[test]
    fn fields_of_an_expression_and_dot_cases_are_no_path() {
        assert_eq!(written_path("x: f().lib.util", 12), None);
        assert_eq!(written_path("x: .Overflow", 5), None);
        assert_eq!(written_path("x: 0..lib", 8), None);
    }
}
