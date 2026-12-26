use ast::{SourceFile, SpanId};

/// The items of `file` in full, each span as its byte range, so that trees whose span ids were
/// issued in different orders can be compared.
#[must_use]
pub fn outline(file: &SourceFile) -> String {
    const OPEN: &str = "SpanId(";
    let debug = format!("{:#?}", file.items);
    let mut parts = debug.split(OPEN);
    let mut outline = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let (id, rest) = part.split_once(')').expect("a span id is closed");
        let id = id.trim().trim_end_matches(',').parse().expect("a span id");
        let span = file.span_table.get(SpanId::new(id));
        outline.push_str(&format!("{}..{}{rest}", span.start(), span.end()));
    }
    outline
}
