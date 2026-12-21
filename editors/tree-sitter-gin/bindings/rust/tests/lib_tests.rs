use tree_sitter::{Parser, Query, QueryCursor};

const REFLECT_TYPE_DECL: &str = r#"Type is Primitive(width BigInt, signed Bool)
     or Record(name String, fields List(NamedTy))
     or Union(name String, variants List(VariantShape))
     or Tuple(elems List(Type))
     or Ptr(inner Type)
     or Ref(inner Type, mutable Bool)
     or Array(elem Type, size BigInt)
     or Opaque(name String)
"#;

fn parser() -> Parser {
    let mut parser = Parser::new();
    parser
        .set_language(&super::language())
        .expect("Error loading gin language");
    parser
}

#[test]
fn test_can_load_grammar() {
    let _ = parser();
}

#[test]
fn numbered_unions_are_rejected() {
    let mut parser = parser();
    for source in [
        "Code is Foo := 3 or Bar := 2 or Baz := 1\n",
        "Code is Foo := 3\n     or Bar := -2\n",
        "Code is Only := 7\n",
        "#bits(16)\nCode is Foo := 300 or Bar := 2\n",
    ] {
        let tree = parser.parse(source, None).unwrap();
        assert!(
            tree.root_node().has_error(),
            "{source}: {}",
            tree.root_node().to_sexp()
        );
    }
}

#[test]
fn private_blocks_are_rejected() {
    let mut parser = parser();
    for grants in ["", "(client, other.module)"] {
        let source = format!(
            "Record has\n    visible Word\n    #private{grants}\n        secret Word\n        hidden(self ref) Word:\n            when self.secret = 0 then\n                return 1\n            return self.secret\n    read(self ref) Word: self.secret\nOther has value Word\n"
        );
        let tree = parser.parse(&source, None).unwrap();
        assert!(
            tree.root_node().has_error(),
            "{source}: {}",
            tree.root_node().to_sexp()
        );
    }
}

#[test]
fn single_member_privacy_marks_the_next_member_and_takes_no_grants() {
    let mut parser = parser();
    let source = "Record has\n    #private\n    secret Word\n    visible Word\n";
    let tree = parser.parse(source, None).unwrap();
    assert!(
        !tree.root_node().has_error(),
        "{}",
        tree.root_node().to_sexp()
    );
    let members = tree
        .root_node()
        .named_child(0)
        .unwrap()
        .named_child(1)
        .unwrap();
    assert_eq!(members.kind(), "decl_member_list");
    assert_eq!(members.named_child_count(), 2);
    let secret = members.named_child(0).unwrap();
    assert_eq!(secret.named_child(0).unwrap().kind(), "attributes");
    assert_eq!(
        secret
            .child_by_field_name("name")
            .unwrap()
            .start_position()
            .row,
        2
    );
    let source = "Record has\n    #private(client)\n    secret Word\n    visible Word\n";
    let tree = parser.parse(source, None).unwrap();
    assert!(
        tree.root_node().has_error(),
        "{}",
        tree.root_node().to_sexp()
    );
}

#[test]
fn inferred_value_parameters_name_one_trait() {
    let mut parser = parser();
    for (source, valid) in [
        (
            "reclaim(self, a mut has Allocator): return a.reclaim(self)\n",
            true,
        ),
        (
            "inspect(a ref has Convert(Word) and Copy): return a.convert\n",
            false,
        ),
    ] {
        let tree = parser.parse(source, None).unwrap();
        assert_eq!(
            tree.root_node().has_error(),
            !valid,
            "{source}: {}",
            tree.root_node().to_sexp()
        );
    }
}

#[test]
fn dot_bracket_indexing_is_the_only_element_access_form() {
    let mut parser = parser();
    for source in [
        "read: values.[index]\n",
        "read: values .[index]\n",
        "read: values . [index]\n",
        "read: values.[index].[next]\n",
        "write:\n    self.values.[index]:: value\n    return\n",
        "values[Byte; 2]: [1, 2]\n",
        "values [Byte; 2]: [1, 2]\n",
    ] {
        let tree = parser.parse(source, None).unwrap();
        assert!(
            !tree.root_node().has_error(),
            "{source}: {}",
            tree.root_node().to_sexp()
        );
    }
    for source in [
        "read: values use index\n",
        "write:\n    values.(index):: value\n    return\n",
    ] {
        let tree = parser.parse(source, None).unwrap();
        assert!(
            tree.root_node().has_error(),
            "{source}: {}",
            tree.root_node().to_sexp()
        );
    }
    for source in ["read: values[0]\n", "read: make(0)[index]\n"] {
        let tree = parser.parse(source, None).unwrap();
        assert!(
            !tree.root_node().to_sexp().contains("index_expression"),
            "{source}"
        );
    }
}

#[test]
fn ranges_use_to_in_declarations_expressions_and_proofs() {
    let mut parser = parser();
    for source in [
        "Byte is in 0 to 255\n",
        "Window is -10 to 10\n",
        "values := low to max\n",
        "check(value Word where in low to max) True: return True\n",
    ] {
        let tree = parser.parse(source, None).unwrap();
        assert!(!tree.root_node().has_error(), "{source}");
        let legacy = source.replace(" to ", "...");
        let tree = parser.parse(legacy, None).unwrap();
        assert!(
            tree.root_node().has_error(),
            "accepted obsolete range: {source}"
        );
    }
}

#[test]
fn simple_decl_no_newline() {
    let mut p = parser();
    let result = p.parse("Bool is True", None);
    let tree = result.unwrap();
    assert!(
        !tree.root_node().has_error(),
        "simple decl (no newline): return {}",
        tree.root_node().to_sexp()
    );
}

#[test]
fn simple_decl_with_newline() {
    let mut p = parser();
    let result = p.parse("Bool is True\n", None);
    let tree = result.unwrap();
    assert!(
        !tree.root_node().has_error(),
        "simple decl (with newline): return {}",
        tree.root_node().to_sexp()
    );
}

#[test]
fn simple_union_decl_parses() {
    let mut p = parser();
    let result = p.parse("Bool is True or False\n", None);
    let tree = result.unwrap();
    assert!(
        !tree.root_node().has_error(),
        "simple union: {}",
        tree.root_node().to_sexp()
    );
}

#[test]
fn constructor_union_variants_parse_without_errors() {
    let mut parser = parser();
    let tree = parser
        .parse(REFLECT_TYPE_DECL, None)
        .expect("tree-sitter should parse source");

    assert!(
        !tree.root_node().has_error(),
        "constructor-style union variants should parse without errors:\n{}",
        tree.root_node().to_sexp()
    );
}

#[test]
fn list_patterns_are_rejected() {
    let mut parser = parser();
    for (pattern, valid) in [("Empty", true), ("[]", false), ("[head, ...tail]", false)] {
        let source = format!(
            "check(xs List(Int)) Bool:\n    return when xs is\n        {pattern} then True\n        else False\n"
        );
        let tree = parser.parse(&source, None).unwrap();
        assert_eq!(
            tree.root_node().has_error(),
            !valid,
            "{source}: {}",
            tree.root_node().to_sexp()
        );
    }
}

#[test]
fn every_or_in_constructor_union_highlights_as_keyword_operator() {
    let mut parser = parser();
    let tree = parser
        .parse(REFLECT_TYPE_DECL, None)
        .expect("tree-sitter should parse source");
    assert!(
        !tree.root_node().has_error(),
        "highlight regression input must parse cleanly:\n{}",
        tree.root_node().to_sexp()
    );

    let query = Query::new(&super::language(), super::HIGHLIGHTS_QUERY)
        .expect("highlights query should compile");
    let keyword_operator_index = query
        .capture_names()
        .iter()
        .position(|name| *name == "keyword.operator")
        .expect("highlights query should define @keyword.operator")
        as u32;

    use tree_sitter::StreamingIterator;
    let mut cursor = QueryCursor::new();
    let mut captures = cursor.captures(&query, tree.root_node(), REFLECT_TYPE_DECL.as_bytes());
    let mut highlighted_ors = 0;
    while let Some((query_match, capture_index)) = captures.next() {
        let capture = query_match.captures[*capture_index];
        if capture.index == keyword_operator_index
            && capture.node.utf8_text(REFLECT_TYPE_DECL.as_bytes()) == Ok("or")
        {
            highlighted_ors += 1;
        }
    }

    assert_eq!(
        highlighted_ors, 7,
        "all seven union `or` separators should be @keyword.operator"
    );
}

#[test]
fn emission_replaces_assembly_expressions() {
    let mut parser = parser();
    let emission = "read(value Word) Word: return #emit(code, [value: value])\n";
    assert!(
        !parser
            .parse(emission, None)
            .unwrap()
            .root_node()
            .has_error()
    );
    assert!(
        parser
            .parse("write(): return #asm('spec')\n", None)
            .unwrap()
            .root_node()
            .has_error()
    );
}

#[test]
fn indented_returns_and_dedented_loops_preserve_sibling_functions() {
    let mut parser = parser();
    for source in [
        "first Int:\n    return 1\nsecond Int:\n    return 2\n",
        "run:\n    for index in 0 to 3 do\n        observe(index)\n    after\n    return\nnext: 1\n",
        "run:\n    while ready do\n        when done then\n            return 1\n        observe\n    return 0\nnext: 1\n",
        "run:\n    when ready then\n        when done then\n            return 1\n        return 2\n    return 3\n",
        "run Int:\n    when ready then\n        observe\n    return 1\n",
        "run:\n\twhile ready do\n\t\tobserve\n\treturn 0\nnext:\n\treturn 1\n",
        "run:\n    -- before loop\n    while ready do\n        -- before statement\n        observe\n\n    -- after loop\n    return 0\n\nnext:\n    return 1\n",
    ] {
        let tree = parser.parse(source, None).unwrap();
        assert!(
            !tree.root_node().has_error(),
            "{source}: {}",
            tree.root_node().to_sexp()
        );
        let root = tree.root_node();
        let expected = if source.contains("next:") || source.contains("second Int:") {
            2
        } else {
            1
        };
        assert_eq!(
            root.named_child_count(),
            expected,
            "{source}: {}",
            root.to_sexp()
        );
    }
}

#[test]
fn while_requires_do_before_its_body() {
    let mut parser = parser();
    for delimiter in ["", "then", "do do"] {
        let source = format!("run: while ready {delimiter}\n    observe\n");
        let tree = parser.parse(&source, None).unwrap();
        assert!(
            tree.root_node().has_error(),
            "{source}: {}",
            tree.root_node().to_sexp()
        );
    }
    let source = "run: while index < limit and ready or not done do\n    observe\n";
    let tree = parser.parse(source, None).unwrap();
    assert!(
        !tree.root_node().has_error(),
        "{}",
        tree.root_node().to_sexp()
    );
}

#[test]
fn aligned_returns_are_rejected_by_the_editor_grammar() {
    let mut parser = parser();
    {
        let source = "run Int:\n    value: 1\nreturn value\n";
        let tree = parser.parse(source, None).unwrap();
        assert!(
            tree.root_node().has_error(),
            "{source}: {}",
            tree.root_node().to_sexp()
        );
    }
}

#[test]
fn case_guards_stay_on_their_arm_and_is_blocks_do_not_nest() {
    let mut parser = parser();
    for (source, valid) in [
        (
            "value: when input is\n    Some(Left(y)) and y > 0 then y\n    Some(_) then 0\n    None then -1\n",
            true,
        ),
        (
            "value: when input is\n    Some(x) and x is\n        Left(y) and y > 0 then\n            adjusted: y + 1\n            adjusted\n        Right(y) then y\n    Some(_) then 0\n    None then -1\n",
            false,
        ),
        (
            "value: when\n    ready and input is\n        Some(x) then x\n        None then 0\n    else -1\n",
            false,
        ),
        (
            "value: when ready and input is\n    Some(x) then x\n    None then 0\n",
            false,
        ),
    ] {
        let tree = parser.parse(source, None).unwrap();
        assert_eq!(
            tree.root_node().has_error(),
            !valid,
            "{source}: {}",
            tree.root_node().to_sexp()
        );
    }
}

#[test]
fn headers_without_values_sequences_and_margin_comments_parse() {
    let mut parser = parser();
    for source in [
        "acquire(bytes in 1 to 64) Extent\n",
        "pair: (1, 2)\nsingle: (1,)\nfilled: (0; 4)\nswap(p (Int, Int)) (Int, Int): p\n",
        "main:\n    build(Token(number: first), 0) is .Failed(partial)\n    partial\n",
        "run:\n    first\n-- note\n    second\n",
    ] {
        let tree = parser.parse(source, None).unwrap();
        assert!(
            !tree.root_node().has_error(),
            "{source}: {}",
            tree.root_node().to_sexp()
        );
    }
}

#[test]
fn a_call_on_its_own_line_is_not_a_header() {
    let mut parser = parser();
    let source = "run:\n    flush()\n    close()\n    x: 1\n    return\n";
    let tree = parser.parse(source, None).unwrap();
    assert!(
        !tree.root_node().has_error(),
        "{}",
        tree.root_node().to_sexp()
    );
    let body = tree
        .root_node()
        .named_child(0)
        .unwrap()
        .child_by_field_name("value")
        .unwrap();
    let kinds: Vec<_> = body
        .named_children(&mut body.walk())
        .map(|node| node.kind())
        .collect();
    assert_eq!(
        kinds,
        [
            "call_expression",
            "call_expression",
            "bind_statement",
            "return_statement"
        ]
    );
}

#[test]
fn empty_has_declarations_end_before_the_following_declaration() {
    let mut parser = parser();
    for source in ["Empty has\n", "Empty has\nOther has\n    value Word\n"] {
        let tree = parser.parse(source, None).unwrap();
        assert!(
            !tree.root_node().has_error(),
            "{source}: {}",
            tree.root_node().to_sexp()
        );
    }
}
