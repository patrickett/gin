//! `ginc explain`: what a code means.
use diagnostic::DiagnosticCode;
use diagnostic::code::Code;
use std::fmt::Write;

const WIDTH: usize = 80;

/// What `code` means, or every code when none is asked for. An error names the codes like it.
pub fn explain(code: Option<&str>) -> Result<String, String> {
    let Some(name) = code else {
        return Ok(list(DiagnosticCode::all()));
    };
    let Some(code) = DiagnosticCode::named(name) else {
        let alike = list(DiagnosticCode::all().filter(|code| is_like(code.name(), name)));
        return Err(match alike.as_str() {
            "" => format!("there is no code `{name}`; `ginc explain` lists them all\n"),
            _ => format!("there is no code `{name}`; these are like it:\n\n{alike}"),
        });
    };
    let entry = code.entry();
    let mut text = format!("Gin {}: {name}\n\n", kind(code));
    wrap(&mut text, &format!("{}.", capitalized(entry.summary)));
    text.push('\n');
    wrap(&mut text, entry.advice);
    if let Some(example) = &entry.example {
        program(&mut text, "With the mistake:", example.wrong);
        program(&mut text, "Without it:", example.right);
    }
    Ok(text)
}

fn kind(code: DiagnosticCode) -> &'static str {
    match code.category() {
        diagnostic::Category::Flaw => "error",
        _ => "warning",
    }
}

fn is_like(code: &str, asked: &str) -> bool {
    let mut words = asked.split(['-', '_', ' ']).filter(|word| word.len() > 2);
    words.any(|word| code.split('-').any(|part| part.starts_with(word)))
}

fn list(codes: impl Iterator<Item = DiagnosticCode>) -> String {
    let mut codes: Vec<_> = codes.map(|code| code.entry()).collect();
    codes.sort_unstable_by_key(|entry| entry.name);
    let width = codes.iter().map(|entry| entry.name.len()).max();
    let width = width.unwrap_or_default();
    codes.iter().fold(String::new(), |mut text, entry| {
        let _ = writeln!(text, "{:width$}  {}", entry.name, entry.summary);
        text
    })
}

fn capitalized(text: &str) -> String {
    let mut letters = text.chars();
    let first = letters.next().map(|first| first.to_ascii_uppercase());
    first.into_iter().chain(letters).collect()
}

fn wrap(out: &mut String, text: &str) {
    let mut column = 0;
    for word in text.split_whitespace() {
        let length = word.chars().count();
        if column > 0 && column + 1 + length > WIDTH {
            out.push('\n');
            column = 0;
        }
        if column > 0 {
            out.push(' ');
            column += 1;
        }
        out.push_str(word);
        column += length;
    }
    out.push('\n');
}

fn program(out: &mut String, title: &str, source: &str) {
    let _ = write!(out, "\n{title}\n\n");
    for line in source.lines() {
        let _ = writeln!(out, "{}", format!("    {line}").trim_end());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_is_explained_with_a_program_that_has_it() {
        let text = explain(Some("divisor-may-be-zero")).unwrap();
        assert_eq!(
            text,
            "Gin error: divisor-may-be-zero\n\n\
             A number may be divided by zero.\n\n\
             The divisor can be 0 on some path. Test it first, or take one whose range leaves\n\
             0 out.\n\n\
             With the mistake:\n\n    \
             share(cake in 0 to 100, people in 0 to 8) in 0 to 100:\n        \
             cake / people\n\n\
             Without it:\n\n    \
             share(cake in 0 to 100, people in 0 to 8) in 0 to 100:\n        \
             when people > 0 then cake / people else 0\n"
        );
    }

    #[test]
    fn a_name_that_is_no_code_is_answered_with_those_like_it() {
        let text = explain(Some("missing-arms")).unwrap_err();
        assert!(text.starts_with("there is no code `missing-arms`; these are like it:"));
        assert!(text.contains("\nmissing-arm "), "{text}");
        assert!(explain(Some("xyz")).unwrap_err().contains("lists them all"));
    }

    #[test]
    fn every_code_is_listed_and_explained() {
        let listed = explain(None).unwrap();
        for code in DiagnosticCode::all() {
            assert!(listed.contains(code.name()));
            let text = explain(Some(code.name())).unwrap();
            assert!(text.lines().count() >= 5, "{text}");
        }
    }
}
