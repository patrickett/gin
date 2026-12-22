use ast::{SourceFile, SyntaxNode, SyntaxNodeKind};

fn assert_same_node(actual: SyntaxNode<'_>, expected: SyntaxNode<'_>) {
    assert_eq!(actual.span, expected.span);
    assert_eq!(
        std::mem::discriminant(&actual.kind),
        std::mem::discriminant(&expected.kind),
    );
    if let (SyntaxNodeKind::Item(actual), SyntaxNodeKind::Item(expected)) =
        (actual.kind, expected.kind)
    {
        assert!(std::ptr::eq(actual, expected));
    }
}

fn assert_matches_full_scan(file: &SourceFile) {
    let nodes = file.syntax_nodes();
    assert_eq!(
        nodes
            .iter()
            .filter(|(node, _)| matches!(node.kind, SyntaxNodeKind::Item(_)))
            .count(),
        file.items.len(),
    );
    let mut depths = Vec::with_capacity(nodes.len());
    for (_, parent) in &nodes {
        depths.push(parent.map_or(0, |parent| depths[parent] + 1));
    }
    for offset in 0..=file.text.len() {
        if !file.text.is_char_boundary(offset) {
            assert!(file.node_at_offset(offset).is_none());
            continue;
        }
        let end_touch = file
            .text
            .as_bytes()
            .get(offset)
            .is_none_or(u8::is_ascii_whitespace);
        let mut best = 0;
        for (index, (node, _)) in nodes.iter().enumerate() {
            let span = node.span;
            let touches = span.contains(offset) || span.end() == offset;
            let eligible = span.is_empty() || span.contains(offset) || end_touch;
            if touches
                && eligible
                && (span.is_empty(), depths[index]) > (nodes[best].0.span.is_empty(), depths[best])
            {
                best = index;
            }
        }
        let hit = file.node_at_offset(offset).unwrap();
        assert_same_node(hit.node, nodes[best].0);
        let mut ancestors = Vec::new();
        let mut parent = nodes[best].1;
        for _ in 0..nodes.len() {
            let Some(index) = parent else { break };
            ancestors.push(nodes[index].0);
            parent = nodes[index].1;
        }
        ancestors.reverse();
        assert_eq!(hit.ancestors.len(), ancestors.len());
        for (actual, expected) in hit.ancestors.into_iter().zip(ancestors) {
            assert_same_node(actual, expected);
        }
    }
}

#[test]
fn ordered_item_queries_match_full_scan_at_every_source_boundary() {
    for count in [0, 1, 2, 32, 128] {
        let source = (0..count)
            .map(|index| format!("value{index} := {index}\n"))
            .collect::<String>();
        assert_matches_full_scan(&parser::parse_strict(&source).unwrap());
    }
}

#[test]
fn touching_and_zero_width_items_retain_source_order_ties() {
    let mut file = SourceFile {
        name: None,
        tokens: Vec::new(),
        text: "ab ".into(),
        span_table: Default::default(),
        symbols: Default::default(),
        items: Vec::new(),
        comments: Vec::new(),
    };
    for range in [0..1, 1..1, 1..1, 1..2, 2..2, 3..3] {
        file.items.push(ast::Spanned::with_range(
            &mut file.span_table,
            ast::Item::Error,
            range,
        ));
    }
    assert_matches_full_scan(&file);
    file.items.clear();
    assert_matches_full_scan(&file);
}

#[test]
fn recovered_item_queries_match_full_scan_through_utf8_edit_prefixes() {
    let source = concat!(
        "--- hé 🦀\nprivate\nBox has value Int\n",
        "first(x Int) Int: return x\n",
        "second := (first(1), 2)\n",
        "third := [1, 2\nfourth := 'hé'\n",
    );
    for end in 0..=source.len() {
        if source.is_char_boundary(end) {
            let output = parser::parse(&source[..end]).unwrap();
            assert_matches_full_scan(&output.file);
        }
    }
}
