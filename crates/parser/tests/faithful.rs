//! A parsed tree holds everything its source says, so its consumers never look at the text.
use ast::{
    BinaryOperator, BindingOperator, Expr, Item, SourceFile, Span, SpanId, Spanned, Statement,
    SyntaxNodeKind, UnaryOperator,
};
use lexer::{Lexer, TokenKind};
use std::collections::{HashMap, HashSet};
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
    let mut lexer = Lexer::new(&file.text);
    while let Some(token) = lexer.next_raw() {
        use TokenKind as Kind;
        let marked = previous == Some(Kind::Pound);
        previous = Some(token.kind);
        // The raw lexer reads a double-quoted text in pieces; the tree holds it as one literal.
        if token.kind == Kind::FormatStringDelim
            && let Some(literal) = referenced
                .iter()
                .find(|span| span.start() == token.span.start() && span.end() > token.span.end())
        {
            lexer.skip_to(literal.end());
            continue;
        }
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
    let mut lexer = Lexer::new(&file.text);
    while let Some(token) = lexer.next_raw() {
        let named = matches!(token.kind, TokenKind::Id | TokenKind::Tag) && !marked;
        marked = token.kind == TokenKind::Pound;
        if token.kind == TokenKind::FormatStringDelim
            && let Some(literal) = visited
                .iter()
                .find(|span| span.start() == token.span.start() && span.end() > token.span.end())
        {
            lexer.skip_to(literal.end());
            continue;
        }
        if named && !visited.contains(&token.span) {
            unvisited.push(format!("unvisited {:?}", token.span.extract(&file.text)));
        }
    }
    unvisited
}

fn misspelled(file: &SourceFile) -> Vec<String> {
    let mut misspelled = Vec::new();
    for (node, _) in file.syntax_nodes() {
        let held = match node.kind {
            SyntaxNodeKind::Name(name) => name,
            SyntaxNodeKind::PatternBinder(name)
            | SyntaxNodeKind::PatternSelector(name)
            | SyntaxNodeKind::LoopBinder(name)
            | SyntaxNodeKind::ResultBinder(name) => &name.value,
            SyntaxNodeKind::Expression(expression) => match &expression.value {
                Expr::Name(name) => name,
                Expr::Literal(_, spelling) => spelling,
                _ => continue,
            },
            SyntaxNodeKind::BinaryOperator(operator) => binary(operator.value),
            SyntaxNodeKind::UnaryOperator(operator) => match operator.value {
                UnaryOperator::Negate => "-",
                UnaryOperator::Not => "not",
                UnaryOperator::Deref => "deref",
                UnaryOperator::DomainOf => "domain of",
            },
            SyntaxNodeKind::BindingOperator(operator) => match operator.value {
                BindingOperator::Colon => ":",
                BindingOperator::ColonEquals => ":=",
            },
            _ => continue,
        };
        let written = node.span.extract(&file.text);
        if held.split_whitespace().ne(written.split_whitespace()) {
            misspelled.push(format!("{held:?} is written {written:?}"));
        }
    }
    misspelled
}

fn binary(operator: BinaryOperator) -> &'static str {
    match operator {
        BinaryOperator::Add => "+",
        BinaryOperator::Subtract => "-",
        BinaryOperator::Multiply => "*",
        BinaryOperator::Divide => "/",
        BinaryOperator::Remainder => "%",
        BinaryOperator::Equal => "=",
        BinaryOperator::Less => "<",
        BinaryOperator::LessOrEqual => "<=",
        BinaryOperator::Greater => ">",
        BinaryOperator::GreaterOrEqual => ">=",
        BinaryOperator::BitAnd => "&",
        BinaryOperator::BitOr => "|",
        BinaryOperator::BitXor => "^",
        BinaryOperator::ShiftLeft => "<<",
        BinaryOperator::ShiftRight => ">>",
        BinaryOperator::And => "and",
        BinaryOperator::Or => "or",
    }
}

/// Items, members, statements, arms, parameters and arguments that overlap or come out of the
/// order they are written in.
fn disordered(file: &SourceFile) -> Vec<String> {
    let mut ends: HashMap<usize, usize> = HashMap::new();
    let mut disordered = Vec::new();
    for (node, parent) in file.syntax_nodes() {
        if !matches!(
            node.kind,
            SyntaxNodeKind::Item(_)
                | SyntaxNodeKind::TypeMember(_)
                | SyntaxNodeKind::Statement(_)
                | SyntaxNodeKind::MatchArm(_)
                | SyntaxNodeKind::Parameter(_)
                | SyntaxNodeKind::Argument(_)
        ) {
            continue;
        }
        let parent = parent.expect("a listed node has a parent");
        let end = ends.entry(parent).or_default();
        if node.span.start() < *end {
            disordered.push(format!("out of order {:?}", node.span.extract(&file.text)));
        }
        *end = node.span.end();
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
        "f(p own Box(Item), q mut Word) r Result where r < limit: p\n",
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
