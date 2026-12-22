/// The extent of a `"` string in the source: from the opening quote to just past the closing one,
/// or to the end of the line when there is none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FormatString {
    pub start: usize,
    pub end: usize,
    /// A `\(` opens an interpolation hole.
    pub hole: bool,
    pub closed: bool,
}

impl FormatString {
    /// `\"` and `\\` are escapes and `\(` opens a hole; the text ends at the next `"` or at the
    /// end of the line.
    ///
    /// # Panics
    /// Panics when `start` is not the position of a `"` in `source`.
    #[must_use]
    pub fn scan(source: &str, start: usize) -> Self {
        let bytes = source.as_bytes();
        assert_eq!(bytes.get(start), Some(&b'"'));
        let mut at = start + 1;
        let mut hole = false;
        while let Some(&byte) = bytes.get(at) {
            match byte {
                b'"' => {
                    return Self {
                        start,
                        end: at + 1,
                        hole,
                        closed: true,
                    };
                }
                b'\n' => break,
                b'\\' => match bytes.get(at + 1) {
                    Some(b'"' | b'\\') => at += 2,
                    Some(b'(') => {
                        hole = true;
                        at += 2;
                    }
                    _ => at += 1,
                },
                _ => at += 1,
            }
        }
        Self {
            start,
            end: at,
            hole,
            closed: false,
        }
    }
}
