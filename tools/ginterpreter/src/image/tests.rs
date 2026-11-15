use super::{Def, closure_hashes, closure_of};

#[test]
fn closure_hashes_preserve_snapshot_identity_for_every_four_definition_graph() {
    const COUNT: usize = 4;
    for edges in 0u32..1 << (COUNT * COUNT) {
        let defs: Vec<Def> = (0..COUNT)
            .map(|index| Def {
                key: format!("fn definition_{index}/0"),
                name: format!("definition_{index}"),
                kind: "function",
                text: format!("definition_{index}() := {index}\n"),
                uses: (0..COUNT)
                    .filter(|target| edges & (1 << (index * COUNT + target)) != 0)
                    .map(|target| (target, "checker"))
                    .collect(),
                mentions_target: false,
            })
            .collect();
        let expected: Vec<u64> = (0..COUNT)
            .map(|index| closure_of(&defs, index, &mut Vec::new()))
            .collect();
        assert_eq!(closure_hashes(&defs), expected, "graph {edges:#06x}");
    }
    assert!(closure_hashes(&[]).is_empty());
}
