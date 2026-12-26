#[test]
fn recovered_utf8_edit_prefixes_keep_nodes_inside_their_parents() {
    let source = concat!(
        "--- hé 🦀\nprivate\nBox has value Int\n",
        "first(x Int) Int: return x\n",
        "second := (first(1), 2)\n",
        "third := [1, 2\nfourth := 'hé'\n",
    );
    for end in 0..=source.len() {
        if source.is_char_boundary(end) {
            let prefix = &source[..end];
            let file = parser::parse(prefix).unwrap().file;
            let nodes = file.syntax_nodes();
            for (node, parent) in &nodes {
                assert!(prefix.get(node.span.to_range()).is_some());
                if let Some(parent) = *parent {
                    assert!(nodes[parent].0.span.start() <= node.span.start());
                    assert!(node.span.end() <= nodes[parent].0.span.end());
                }
            }
        }
    }
}
