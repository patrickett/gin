//! A parsed tree holds everything its source says, so its consumers never look at the text.
use ast::{
    BinaryOperator, BindingOperator, Expr, Item, SourceFile, Span, SpanId, Spanned, Statement,
    SyntaxNodeKind, TypeBody, UnaryOperator,
};
use lexer::TokenKind;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Every span the tree refers to, whatever field holds it.
fn referenced(file: &SourceFile) -> HashSet<Span> {
    format!("{:?}", file.items)
        .split("SpanId(")
        .skip(1)
        .map(|part| {
            let id = part.split_once(')').expect("a span id is closed").0;
            file.span_table
                .get(SpanId::new(id.parse().expect("a span id")))
        })
        .collect()
}

/// Where the tree and its source disagree; nothing when the tree is faithful.
fn unfaithful(file: &SourceFile) -> Vec<String> {
    let mut found = unheld(file);
    found.extend(unvisited(file));
    found.extend(misspelled(file));
    found.extend(disordered(file));
    found
}

/// The tokens no node holds. A node may refer to a token, begin with it or end with it;
/// a separator stands between nodes and says nothing of its own.
fn unheld(file: &SourceFile) -> Vec<String> {
    let referenced = referenced(file);
    let starts: HashSet<usize> = referenced.iter().map(Span::start).collect();
    let ends: HashSet<usize> = referenced.iter().map(Span::end).collect();
    let mut unheld = Vec::new();
    let mut returns = 0;
    let mut previous = None;
    for (index, token) in file.tokens.iter().enumerate() {
        use TokenKind as Kind;
        let marked = previous == Some(Kind::Pound);
        previous = Some(token.kind);
        let held = match token.kind {
            Kind::Newline
            | Kind::Comment
            | Kind::DocComment
            | Kind::ModuleDocComment
            | Kind::Comma
            | Kind::Colon
            | Kind::Dot
            | Kind::And
            | Kind::In
            | Kind::To => true,
            // `Type has ()` ends with its `()`: no members are held as none.
            Kind::ParenOpen
                if index > 0
                    && file.tokens[index - 1].kind == Kind::Has
                    && file.tokens[index + 1].kind == Kind::ParenClose =>
            {
                ends.contains(&file.tokens[index + 1].span.end())
            }
            Kind::ParenOpen
            | Kind::ParenClose
            | Kind::Has
            | Kind::Is
            | Kind::Pound
            | Kind::Domain
            | Kind::Of => starts.contains(&token.span.start()) || ends.contains(&token.span.end()),
            Kind::Return => {
                returns += 1;
                true
            }
            Kind::Id if marked => ends.contains(&token.span.end()),
            _ => referenced.contains(&token.span),
        };
        if !held {
            unheld.push(format!("unheld {:?}", token.span.extract(&file.text)));
        }
    }
    let held = format!("{:?}", file.items)
        .matches("ReturnStatement {")
        .count();
    if returns != held {
        unheld.push(format!("{returns} returns are written and {held} held"));
    }
    unheld
}

/// The names a walk over the nodes passes by.
fn unvisited(file: &SourceFile) -> Vec<String> {
    let visited: HashSet<Span> = file
        .syntax_nodes()
        .into_iter()
        .map(|(node, _)| node.span)
        .collect();
    let mut unvisited = Vec::new();
    let mut marked = false;
    for token in &file.tokens {
        // `end` is a word of the language only where a convention may stand.
        let named = matches!(token.kind, TokenKind::Id | TokenKind::Tag)
            && !marked
            && file.text_of(token.span) != "end";
        marked = token.kind == TokenKind::Pound;
        if named && !visited.contains(&token.span) {
            unvisited.push(format!("unvisited {:?}", token.span.extract(&file.text)));
        }
    }
    unvisited
}

/// Names, literals and operators that say something other than what is written at them.
fn misspelled(file: &SourceFile) -> Vec<String> {
    let mut spellings: Vec<(&str, Span)> = Vec::new();
    let place = |id| file.span_table.get(id);
    for (node, _) in file.syntax_nodes() {
        match node.kind {
            SyntaxNodeKind::Name(name) => spellings.push((name, node.span)),
            SyntaxNodeKind::Expression(expression) => match &expression.value {
                Expr::Literal(_, spelling) => spellings.push((spelling, node.span)),
                Expr::Binary { operator, .. } => {
                    spellings.push((operator.value.symbol(), place(operator.span_id)));
                }
                Expr::Unary { operator, .. } => {
                    let symbol = match operator.value {
                        UnaryOperator::Negate => "-",
                        UnaryOperator::Not => "not",
                        UnaryOperator::Deref => "deref",
                        UnaryOperator::DomainOf => "domain of",
                    };
                    spellings.push((symbol, place(operator.span_id)));
                }
                _ => {}
            },
            SyntaxNodeKind::Binding(binding) => {
                if let Some(value) = &binding.value {
                    let symbol = match value.operator.value {
                        BindingOperator::Colon => ":",
                        BindingOperator::ColonEquals => ":=",
                    };
                    spellings.push((symbol, place(value.operator.span_id)));
                }
            }
            _ => {}
        }
    }
    spellings
        .into_iter()
        .map(|(held, span)| (held, file.text_of(span)))
        .filter(|(held, written)| held.split_whitespace().ne(written.split_whitespace()))
        .map(|(held, written)| format!("{held:?} is written {written:?}"))
        .collect()
}

/// Items, members, statements, arms, parameters and arguments that overlap or come out of the
/// order they are written in.
fn disordered(file: &SourceFile) -> Vec<String> {
    fn spans<T>(listed: &[Spanned<T>]) -> Vec<SpanId> {
        listed.iter().map(|part| part.span_id).collect()
    }
    let mut lists = vec![spans(&file.items)];
    for (node, _) in file.syntax_nodes() {
        match node.kind {
            SyntaxNodeKind::TypeDeclaration(declaration) => {
                lists.extend(declaration.parameters.iter().map(|list| spans(&list.value)));
                if let TypeBody::Has(members) = &declaration.body.value {
                    lists.push(spans(members));
                }
            }
            SyntaxNodeKind::Binding(binding) => {
                lists.extend(binding.parameters.iter().map(|list| spans(&list.value)));
            }
            SyntaxNodeKind::Expression(expression) => match &expression.value {
                Expr::Call { arguments, .. } => lists.push(spans(&arguments.value)),
                Expr::FunctionType { parameters, .. } => lists.push(spans(&parameters.value)),
                Expr::Match(case) => lists.push(spans(&case.arms.value)),
                Expr::Block(block) => lists.push(spans(&block.statements)),
                _ => {}
            },
            SyntaxNodeKind::Statement(statement) => match &statement.value {
                Statement::When(when) => {
                    lists.push(spans(&when.then_block.value.statements));
                    let other = when.else_branch.iter();
                    lists.extend(other.map(|other| spans(&other.block.value.statements)));
                }
                Statement::WhenIs(when) => {
                    lists.push(spans(&when.then_block.value.statements));
                    let other = when.else_branch.iter();
                    lists.extend(other.map(|other| spans(&other.block.value.statements)));
                }
                _ => {}
            },
            _ => {}
        }
    }
    let mut disordered = Vec::new();
    for list in lists {
        let mut end = 0;
        for id in list {
            let span = file.span_table.get(id);
            if span.start() < end {
                disordered.push(format!("out of order {:?}", file.text_of(span)));
            }
            end = span.end();
        }
    }
    disordered
}

fn gin_files(directory: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            if path.file_name().is_some_and(|name| name != "target") {
                gin_files(&path, found);
            }
        } else if path.extension().is_some_and(|extension| extension == "gin") {
            found.push(path);
        }
    }
}

#[test]
fn every_gin_file_that_parses_is_held_whole_by_its_tree() {
    const PARSED_MIN: usize = 100;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut paths = Vec::new();
    for directory in ["core", "examples", "crates", "tools"] {
        gin_files(&root.join(directory), &mut paths);
    }
    let mut parsed = 0;
    for path in &paths {
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        let Ok(file) = parser::parse_strict(&text) else {
            continue;
        };
        parsed += 1;
        assert_eq!(
            unfaithful(&file),
            Vec::<String>::new(),
            "{}",
            path.display()
        );
    }
    assert!(parsed >= PARSED_MIN, "{parsed} of {} parsed", paths.len());
}

const SOURCE: &str = "\
#unrestricted
Point has
    x in 0 to 9
    y in 0 to 9
    #infix('+')
    add(self, other Self) Self: self
Maybe(x) is .Some(x) or .None
limit := 4 * -2
f(p Point, n Int where n < 9) in 0 to 18:
    a: g(p.x, (n, 2), [1, 2])
    when not (a > 1) and a = 2 return 1
    while a < 9 do
        a +: 1
    when p is
        .Some(v) then v
        else 0
    return a
";

#[test]
fn the_rarer_forms_are_held_whole_too() {
    for source in [
        "Digit has Numeric and Ordered(Digit)\n",
        "f(p Point) Bool: p is Maybe.Some and p is .None\n",
        "f(p Point) Bool: p is n in Digit\n",
        "f(p Point):\n    when p is\n        Maybe.Some(v) then v\n        else 0\n",
        "f(p Point):\n    when p is\n        .Some(.Pair(a, b)) then a\n        else 0\n",
        "f(p Point):\n    when p is\n        .Some(v) and v > least then v\n        else 0\n",
        "f(p Point):\n    when p is Maybe.Some(v) return v\n    0\n",
        "f(p Point):\n    p is (left: x, right: y)\n    left\n",
        "f(p Point):\n    p is Point(x, y)\n    x\n",
        "f(p Point):\n    for item in p do\n        use_up(item)\n",
        "f(p Point):\n    i: 0\n    while i < p.n and i <= top do\n        i: i + 1\n",
        "f(p Point): #size(Point)\n",
        "f(p Point): [p; count]\n",
        "f(p Point): p.[index]\n",
        "f(p Point): g(value: p, other: Word)\n",
        "f(p Point): p as Word\n",
        "f(p end Box(Item), q mut Word) r Result where r < limit: p\n",
        "lib.util use five, six: seven\n",
    ] {
        let file = parser::parse_strict(source).unwrap_or_else(|error| panic!("{source}{error:?}"));
        assert_eq!(unfaithful(&file), Vec::<String>::new(), "{source}");
    }
}

#[test]
fn a_tree_that_lost_or_changed_what_was_written_is_noticed() {
    fn body(file: &mut SourceFile) -> &mut Vec<Spanned<Statement>> {
        let Item::Binding(function) = &mut file.items.last_mut().unwrap().value else {
            panic!("a function");
        };
        let Expr::Block(block) = &mut function.value.as_mut().unwrap().expression.value else {
            panic!("a block");
        };
        &mut block.statements
    }
    let damages: [(&str, fn(&mut SourceFile)); 7] = [
        ("an item is dropped", |file| {
            file.items.remove(1);
        }),
        ("a statement is dropped", |file| {
            body(file).remove(1);
        }),
        ("a return is dropped", |file| {
            body(file).pop();
        }),
        ("a return is read as its value", |file| {
            let last = body(file).last_mut().unwrap();
            let Statement::Return(returned) = &last.value else {
                panic!("a return");
            };
            last.value = Statement::Expression(returned.value.clone().unwrap());
        }),
        ("statements are swapped", |file| body(file).swap(0, 1)),
        ("names are changed", |file| {
            file.visit_expressions_mut(&mut |expression| {
                if let Expr::Name(name) = &mut expression.value {
                    name.push('x');
                }
            });
        }),
        ("operators are changed", |file| {
            file.visit_expressions_mut(&mut |expression| {
                if let Expr::Binary { operator, .. } = &mut expression.value {
                    operator.value = BinaryOperator::Divide;
                }
            });
        }),
    ];
    let file = parser::parse_strict(SOURCE).unwrap();
    assert_eq!(unfaithful(&file), Vec::<String>::new());
    for (what, damage) in damages {
        let mut damaged = file.clone();
        damage(&mut damaged);
        assert_ne!(unfaithful(&damaged), Vec::<String>::new(), "{what}");
    }
}
