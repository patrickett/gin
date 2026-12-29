//! Flat consuming-pattern syntax only; resolution and ownership belong later.

use ast::{
    Argument, AssignStatement, BinaryOperator, DestructurePattern, DestructureStatement, Expr,
    Expression, LiteralKind, MatchPattern, PatternFields, Spanned, Statement, UnaryOperator,
    VariantPattern,
};
use lexer::TokenKind as Token;

use crate::cursor::{Cursor, ParseError, ParseResult};
use crate::operators::binary_operator;
use ast::SpanId;

/// The operators that can be written before the colon of `place +: value`: arithmetic and
/// bitwise ones, not comparisons or `and`/`or`, which give no value to store back.
fn compound_operator(token: Token) -> Option<BinaryOperator> {
    binary_operator(token).filter(|operator| {
        !matches!(
            operator,
            BinaryOperator::Equal
                | BinaryOperator::Less
                | BinaryOperator::LessOrEqual
                | BinaryOperator::Greater
                | BinaryOperator::GreaterOrEqual
                | BinaryOperator::And
                | BinaryOperator::Or
        )
    })
}

impl Cursor<'_, '_> {
    pub(crate) fn parse_match_pattern(&mut self) -> ParseResult<(Spanned<MatchPattern>, u16)> {
        self.parse_match_pattern_nested(false)
    }

    /// A pattern; `nested` allows a binder position to hold a pattern of its own (a case arm).
    pub(crate) fn parse_match_pattern_nested(
        &mut self,
        nested: bool,
    ) -> ParseResult<(Spanned<MatchPattern>, u16)> {
        // `in Domain`: a membership test, `x is in Byte` or `x is in 0 to 9`; `n in Domain`, the
        // number of a union that holds numbers, bound to `n`.
        let binder = if self.current() == Some(Token::Id) && self.peek(1) == Some(Token::In) {
            Some(self.parse_name()?)
        } else {
            None
        };
        if self.current() == Some(Token::In) {
            let start = binder.as_ref().map(|binder| binder.span_id);
            let in_keyword = self.advance()?.span_id;
            let domain = self.parse_domain_expression()?;
            let end = domain.span_id;
            self.check_expression_depth(2)?;
            let pattern = self.node(
                MatchPattern::Domain {
                    binder,
                    in_keyword,
                    domain,
                },
                start.unwrap_or(in_keyword),
                end,
            );
            return Ok((pattern, 2));
        }
        if self.at_case_name() {
            let pattern = self.parse_variant_pattern_nested(nested)?;
            return Ok((
                Spanned::new(MatchPattern::Variant(pattern.value), pattern.span_id),
                0,
            ));
        }
        // A text literal arm, for a case over an array of numbers.
        if self.current() == Some(Token::String) {
            let spelling = self.current_spelling();
            let literal = Spanned::new(
                Expr::Literal(LiteralKind::String, spelling),
                self.advance()?.span_id,
            );
            let span = literal.span_id;
            return Ok((Spanned::new(MatchPattern::Text(literal), span), 1));
        }
        let negative = self.current() == Some(Token::Minus);
        let operator = if negative {
            Some(Spanned::new(UnaryOperator::Negate, self.advance()?.span_id))
        } else {
            None
        };
        if self.current() != Some(Token::Int) {
            let message = if negative || self.current() == Some(Token::Plus) {
                "expected an integer literal after a single '-'; other signed patterns are unsupported"
            } else {
                "expected a constructor or integer literal pattern; computed patterns and wildcards are unsupported"
            };
            return Err(self.error(message));
        }
        let spelling = self.current_spelling();
        let literal = Spanned::new(
            Expr::Literal(LiteralKind::Integer, spelling),
            self.advance()?.span_id,
        );
        let expression = if let Some(operator) = operator {
            let start = operator.span_id;
            let end = literal.span_id;
            self.node(
                Expr::Unary {
                    operator,
                    operand: Box::new(literal),
                },
                start,
                end,
            )
        } else {
            literal
        };
        if !matches!(
            self.current(),
            None | Some(
                Token::Then
                    | Token::Return
                    | Token::Newline
                    | Token::Dedent
                    | Token::Do
                    | Token::And
                    | Token::Or
                    | Token::Else
                    | Token::ParenClose
                    | Token::Comma
            )
        ) {
            return Err(self.error(
                "expected 'then' after integer literal pattern; computed patterns, ranges, and guards are unsupported",
            ));
        }
        let span = expression.span_id;
        Ok((
            Spanned::new(MatchPattern::Integer(expression), span),
            if negative { 2 } else { 1 },
        ))
    }

    /// A line with `use` outside any brackets: `core.memory use Region, carve` takes names
    /// from a module. A colon, a keyword or a block before it makes the line something else.
    pub(crate) fn starts_use(&self) -> bool {
        self.line_keyword(self.position, Token::Use).is_some()
    }

    /// A `use` line inside a body: names come from a module only at the top of a file.
    pub(crate) fn body_use(&mut self) -> ParseError {
        if let Some(at) = self.line_keyword(self.position, Token::Use) {
            self.position = at;
        }
        self.error(
            "`use` takes names from a module at the top of a file, not in a body; a value is taken apart with `is`, `p is Pair(left, right)`",
        )
    }

    /// The position of `keyword` on the line from `start`, outside any brackets, before any
    /// colon, other keyword or block.
    fn line_keyword(&self, start: usize, keyword: Token) -> Option<usize> {
        let mut at = start;
        let mut brackets = 0usize;
        for _ in start..self.tokens.len() {
            match self.tokens.get(at).map(|token| token.value) {
                None | Some(Token::Indent) => return None,
                Some(Token::Newline | Token::Dedent) if brackets == 0 => return None,
                Some(token) if token == keyword && brackets == 0 => return Some(at),
                Some(Token::BracketOpen | Token::CurlyOpen) => brackets += 1,
                Some(Token::BracketClose | Token::CurlyClose) => {
                    brackets = brackets.saturating_sub(1);
                }
                Some(
                    Token::Colon
                    | Token::ColonEq
                    | Token::ColonColon
                    | Token::Use
                    | Token::Is
                    | Token::Has
                    | Token::When
                    | Token::Then
                    | Token::Do
                    | Token::Else
                    | Token::Return,
                ) if brackets == 0 => return None,
                Some(Token::ParenOpen) => at = self.parenthesis_closes[at]?,
                _ => {}
            }
            at += 1;
        }
        None
    }

    /// A statement `value is Pattern` that takes the value apart: a case, `Point(x, y)`,
    /// `.Full(v)` or `Empty`, the fields alone, `(x, y)`, or the ends of a range, `lower to
    /// upper`. An `is` test is only ever a condition, so a statement never is one.
    pub(crate) fn starts_is_destructure(&self) -> bool {
        let kind = |at: usize| self.tokens.get(at).map(|token| token.value);
        let after = |open: usize| {
            self.parenthesis_closes
                .get(open)
                .copied()
                .flatten()
                .map(|close| close + 1)
        };
        let line_start = self.position == 0
            || matches!(
                kind(self.position - 1),
                Some(Token::Newline | Token::Indent | Token::Dedent)
            );
        let declaration =
            kind(self.position) == Some(Token::Tag) && kind(self.position + 1) == Some(Token::Is);
        if !line_start || declaration {
            return false;
        }
        let Some(is) = self.line_keyword(self.position, Token::Is) else {
            return false;
        };
        let at = is + 1;
        let end = match (kind(at), kind(at + 1), kind(at + 2)) {
            (Some(Token::ParenOpen), ..) => after(at),
            (Some(Token::Tag), Some(Token::ParenOpen), _) => after(at + 1),
            (Some(Token::Dot), Some(Token::Tag), Some(Token::ParenOpen)) => after(at + 2),
            (Some(Token::Id), Some(Token::To), Some(Token::Id)) => Some(at + 3),
            (Some(Token::Dot), Some(Token::Tag), _) => Some(at + 2),
            (Some(Token::Tag), ..) => Some(at + 1),
            _ => None,
        };
        end.is_some_and(|end| matches!(kind(end), None | Some(Token::Newline | Token::Dedent)))
    }

    /// `name`, or a field path `a.b.c`, followed by `::` or by an operator and a colon.
    pub(crate) fn starts_assignment(&self) -> bool {
        if !matches!(self.current(), Some(Token::Id | Token::SelfInstance)) {
            return false;
        }
        let mut offset = 1;
        loop {
            match self.peek(offset) {
                Some(Token::ColonColon) => return true,
                Some(token)
                    if compound_operator(token).is_some()
                        && self.peek(offset + 1) == Some(Token::Colon) =>
                {
                    return true;
                }
                Some(Token::Dot) if self.peek(offset + 1) == Some(Token::Id) => offset += 2,
                // `.[index]`: step over the balanced brackets.
                Some(Token::Dot) if self.peek(offset + 1) == Some(Token::BracketOpen) => {
                    let mut depth = 0usize;
                    offset += 1;
                    loop {
                        match self.peek(offset) {
                            Some(Token::BracketOpen) => depth += 1,
                            Some(Token::BracketClose) => {
                                depth -= 1;
                                if depth == 0 {
                                    offset += 1;
                                    break;
                                }
                            }
                            Some(Token::Newline | Token::Dedent) | None => return false,
                            _ => {}
                        }
                        offset += 1;
                    }
                }
                _ => return false,
            }
        }
    }

    /// The place before `::`: a local, then any mix of `.field` and `.[index]`, as ordinary name,
    /// member and select nodes.
    pub(crate) fn parse_place(&mut self) -> ParseResult<Expression> {
        // The root is a local, or `self` inside a method.
        let spelling = self.peek_spelling(0).unwrap_or_default().to_owned();
        let start = self.advance()?.span_id;
        let mut place = self.node(Expr::Name(spelling), start, start);
        while self.current() == Some(Token::Dot) {
            let dot = self.advance()?.span_id;
            if self.current() == Some(Token::BracketOpen) {
                let open = self.advance()?.span_id;
                let index = self.parse_expression()?;
                if self.current() != Some(Token::BracketClose) {
                    return Err(self.error("expected ']' after the index of a place"));
                }
                let close = self.advance()?.span_id;
                place = self.node(
                    Expr::Select(Box::new(ast::SelectExpression {
                        base: place,
                        dot,
                        open,
                        index,
                        length: None,
                        close,
                    })),
                    start,
                    close,
                );
                continue;
            }
            let name = self.parse_name()?;
            let end = name.span_id;
            place = self.node(
                Expr::Member {
                    base: Box::new(place),
                    name,
                },
                start,
                end,
            );
        }
        Ok(place)
    }

    /// The `::` after a place, or the operator and colon of a compound assignment.
    pub(crate) fn parse_assignment_operator(
        &mut self,
    ) -> ParseResult<(Option<Spanned<BinaryOperator>>, SpanId)> {
        let Some(operator) = self.current().and_then(compound_operator) else {
            return Ok((None, self.advance()?.span_id));
        };
        let compound = Spanned::new(operator, self.advance()?.span_id);
        Ok((Some(compound), self.advance()?.span_id))
    }

    pub(crate) fn parse_assignment(&mut self) -> ParseResult<Spanned<Statement>> {
        assert!(self.starts_assignment());
        let place = self.parse_place()?;
        let start = place.span_id;
        let (compound, operator) = self.parse_assignment_operator()?;
        let value = self.parse_expression()?;
        let end = value.span_id;
        Ok(self.node(
            Statement::Assign(AssignStatement {
                place,
                compound,
                operator,
                value,
            }),
            start,
            end,
        ))
    }

    pub(crate) fn at_destructure(&self) -> bool {
        matches!(self.current(), Some(Token::Use | Token::Is))
    }

    pub(crate) fn parse_destructure(&mut self) -> ParseResult<Spanned<Statement>> {
        let value = if self.at_destructure() {
            self.report("expected the module or value taken apart")?;
            let span = self.missing_span();
            Spanned::new(Expr::Missing, span)
        } else {
            self.parse_destructured_value()?
        };
        self.finish_destructure(value)
    }

    /// At the `use` after a module, `core.memory use Region, carve`, or the `is` after a value,
    /// `slot is Full(address)`: what it takes.
    pub(crate) fn finish_destructure(
        &mut self,
        value: Expression,
    ) -> ParseResult<Spanned<Statement>> {
        let pattern = match self.current() {
            Some(Token::Use) => {
                let keyword = self.advance()?.span_id;
                (keyword, self.parse_use_names()?)
            }
            Some(Token::Is) => {
                let keyword = self.advance()?.span_id;
                (keyword, self.parse_is_pattern()?)
            }
            _ => return Err(self.error("expected `use` and the names it takes")),
        };
        let (keyword, pattern) = pattern;
        let start = value.span_id;
        let end = pattern.span_id;
        Ok(self.node(
            Statement::Destructure(DestructureStatement {
                value,
                keyword,
                pattern,
            }),
            start,
            end,
        ))
    }

    /// `Region, carve` or `(Region, carve)`: the declarations a module gives.
    fn parse_use_names(&mut self) -> ParseResult<Spanned<DestructurePattern>> {
        let fields = if self.current() == Some(Token::ParenOpen) {
            self.parse_pattern_fields(false, true)?
        } else {
            self.parse_bare_names()?
        };
        let (open, close) = (fields.open, fields.close);
        Ok(self.node(DestructurePattern::Fields(fields), open, close))
    }

    /// `Full(address)`, `.Full(address)`, `(address, length)` or `lower to upper`.
    fn parse_is_pattern(&mut self) -> ParseResult<Spanned<DestructurePattern>> {
        if self.at_case_name() {
            let pattern = self.parse_variant_pattern()?;
            let span = pattern.span_id;
            return Ok(Spanned::new(DestructurePattern::Case(pattern.value), span));
        }
        if self.current() == Some(Token::ParenOpen) {
            let fields = self.parse_pattern_fields(false, false)?;
            let (open, close) = (fields.open, fields.close);
            return Ok(self.node(DestructurePattern::Fields(fields), open, close));
        }
        if self.current() != Some(Token::Id) || self.peek(1) != Some(Token::To) {
            return Err(self.error(
                "expected what `is` takes apart: `Point(x, y)`, `(x, y)` or `lower to upper`",
            ));
        }
        let lower = self.parse_name()?;
        self.advance()?;
        if self.current() != Some(Token::Id) {
            return Err(self.error("expected the name of the upper end after `to`"));
        }
        let upper = self.parse_name()?;
        let start = self.spans.get(lower.span_id).start();
        let end = self.spans.get(upper.span_id).end();
        let open = self.spans.insert(ast::Span::new(start, start));
        let close = self.spans.insert(ast::Span::new(end, end));
        let binders = self.node(vec![lower, upper], open, close);
        let fields = PatternFields {
            open,
            binders,
            selectors: vec![None, None],
            nested: vec![None, None],
            rest: None,
            close,
        };
        Ok(self.node(DestructurePattern::Ends(fields), open, close))
    }

    /// The names after `use`, to the end of the line: `Address, Pointer` or `fiver: five`. The
    /// list has no parentheses, so its delimiters are zero-width at its two ends.
    fn parse_bare_names(&mut self) -> ParseResult<PatternFields> {
        if !matches!(self.current(), Some(Token::Id | Token::Tag)) {
            return Err(self.error("expected the names `use` takes"));
        }
        let start = self.current_span().start();
        let open = self.spans.insert(ast::Span::new(start, start));
        let mut binders = Vec::new();
        let mut selectors = Vec::new();
        loop {
            binders.push(self.parse_name()?);
            if self.current() == Some(Token::Colon) {
                self.advance()?;
                selectors.push(Some(self.parse_name()?));
            } else {
                selectors.push(None);
            }
            if self.current() != Some(Token::Comma) {
                break;
            }
            self.advance()?;
        }
        let last = selectors
            .last()
            .and_then(Option::as_ref)
            .or(binders.last())
            .map(|name| name.span_id)
            .expect("at least one name");
        let end = self.spans.get(last).end();
        let close = self.spans.insert(ast::Span::new(end, end));
        let nested = vec![None; binders.len()];
        let binders = self.node(binders, open, close);
        Ok(PatternFields {
            open,
            binders,
            selectors,
            nested,
            rest: None,
            close,
        })
    }

    pub(crate) fn parse_variant_pattern(&mut self) -> ParseResult<Spanned<VariantPattern>> {
        self.parse_variant_pattern_nested(false)
    }

    /// At `Name` or `.Name`, the start of a case pattern.
    fn at_case_name(&self) -> bool {
        match self.current() {
            Some(Token::Tag) => true,
            Some(Token::Dot) => self.peek(1) == Some(Token::Tag),
            _ => false,
        }
    }

    /// At `Union.Name` or `Union(arguments).Name`: a case of one instance of a union, each
    /// part written against the next.
    fn at_qualified_case(&self) -> bool {
        if self.current() != Some(Token::Tag) {
            return false;
        }
        let dot = match self.peek(1) {
            Some(Token::Dot) => self.position + 1,
            Some(Token::ParenOpen) if self.touches(self.position, self.position + 1) => {
                match self.parenthesis_closes[self.position + 1] {
                    Some(close) => close + 1,
                    None => return false,
                }
            }
            _ => return false,
        };
        matches!(
            self.tokens.get(dot).map(|token| token.value),
            Some(Token::Dot)
        ) && matches!(
            self.tokens.get(dot + 1).map(|token| token.value),
            Some(Token::Tag)
        ) && self.touches(dot - 1, dot)
            && self.touches(dot, dot + 1)
    }

    /// Whether the tokens at `left` and `right` are written against each other.
    fn touches(&self, left: usize, right: usize) -> bool {
        match (self.tokens.get(left), self.tokens.get(right)) {
            (Some(left), Some(right)) => {
                self.spans.get(left.span_id).end() == self.spans.get(right.span_id).start()
            }
            _ => false,
        }
    }

    /// `Maybe` or `Maybe(Point)` before the `.` of a qualified case.
    fn parse_case_qualifier(&mut self) -> ParseResult<Expression> {
        let name = self.parse_name()?;
        let callee = Spanned::new(Expr::Name(name.value), name.span_id);
        if self.current() != Some(Token::ParenOpen) {
            return Ok(callee);
        }
        let open = self.advance()?.span_id;
        let mut arguments = Vec::new();
        while self.current() != Some(Token::ParenClose) {
            self.checkpoint()?;
            let argument = self.parse_domain_expression()?;
            let span = argument.span_id;
            arguments.push(Spanned::new(Argument::Positional(argument), span));
            match self.current() {
                Some(Token::Comma) => {
                    self.advance()?;
                }
                Some(Token::ParenClose) => {}
                _ => {
                    return Err(
                        self.error("expected ',' or ')' in the arguments of a case's union")
                    );
                }
            }
        }
        let close = self.advance()?.span_id;
        let arguments = self.node(arguments, open, close);
        let start = callee.span_id;
        Ok(self.node(
            Expr::Call {
                callee: Box::new(callee),
                arguments,
            },
            start,
            close,
        ))
    }

    pub(crate) fn parse_variant_pattern_nested(
        &mut self,
        nested: bool,
    ) -> ParseResult<Spanned<VariantPattern>> {
        if !self.at_case_name() {
            return Err(
                self.error("expected a constructor pattern; nested patterns are unsupported")
            );
        }
        let qualifier = if self.at_qualified_case() {
            Some(Box::new(self.parse_case_qualifier()?))
        } else {
            None
        };
        let dot = if self.current() == Some(Token::Dot) {
            Some(self.advance()?.span_id)
        } else {
            None
        };
        let constructor = self.parse_name()?;
        let start = qualifier
            .as_ref()
            .map(|qualifier| qualifier.span_id)
            .or(dot)
            .unwrap_or(constructor.span_id);
        if self.current() != Some(Token::ParenOpen) {
            return Ok(self.node(
                VariantPattern {
                    qualifier: qualifier.clone(),
                    dot,
                    constructor: constructor.clone(),
                    fields: None,
                },
                start,
                constructor.span_id,
            ));
        }
        let fields = self.parse_pattern_fields(nested, false)?;
        let close = fields.close;
        Ok(self.node(
            VariantPattern {
                qualifier,
                dot,
                constructor,
                fields: Some(fields),
            },
            start,
            close,
        ))
    }

    /// `(binder, binder: field)`. `nested` lets a binder position hold a pattern of its own (a
    /// case arm); `named` lets a binder or field be a capitalized name, as the declarations of
    /// a module are.
    fn parse_pattern_fields(&mut self, nested: bool, named: bool) -> ParseResult<PatternFields> {
        assert_eq!(self.current(), Some(Token::ParenOpen));
        let open = self.advance()?.span_id;
        let mut binders = Vec::new();
        let mut selectors = Vec::new();
        let mut inner: Vec<Option<Box<Spanned<VariantPattern>>>> = Vec::new();
        let mut binder_required = true;
        let mut rest = None;
        for _ in self.position..=self.tokens.len() {
            self.checkpoint()?;
            match self.current() {
                // A line break between binders separates them, as a comma does.
                Some(Token::Newline) if !self.starts_statement(self.position) => {
                    self.advance()?;
                    binder_required = true;
                }
                Some(Token::ParenClose) => break,
                Some(Token::Infer) if binder_required && !named && rest.is_none() => {
                    rest = Some(self.advance()?.span_id);
                    binder_required = false;
                }
                _ if rest.is_some() && self.current() != Some(Token::Newline) => {
                    return Err(self.error("`...` ends a pattern: nothing may follow it"));
                }
                Some(Token::Id | Token::Tag)
                    if binder_required && (named || self.current() == Some(Token::Id)) =>
                {
                    binders.push(self.parse_name()?);
                    inner.push(None);
                    // `binder: field` binds the local `binder` to the field named `field`.
                    if self.current() == Some(Token::Colon) {
                        self.advance()?;
                        if !named && self.at_case_name() {
                            return Err(self.error(
                                "in a pattern the pattern comes first: `Done(Full(v): value)`; `value: Full(v)` is a construction",
                            ));
                        }
                        if self.current() != Some(Token::Id)
                            && !(named && self.current() == Some(Token::Tag))
                        {
                            return Err(self.error(
                                "expected a field name after the colon of a pattern binder",
                            ));
                        }
                        selectors.push(Some(self.parse_name()?));
                    } else {
                        selectors.push(None);
                    }
                    binder_required = false;
                }
                Some(Token::Comma) if !binder_required => {
                    self.advance()?;
                    binder_required = true;
                }
                // `Flaw(OutOfMemory)`: a pattern in place of a binder, in a case arm only.
                Some(Token::Tag | Token::Dot)
                    if nested && binder_required && self.at_case_name() =>
                {
                    let pattern = self.parse_variant_pattern_nested(true)?;
                    binders.push(pattern.value.constructor.clone());
                    inner.push(Some(Box::new(pattern)));
                    // `Full(v): value`: the pattern takes the field named `value`, as a binder does.
                    if self.current() == Some(Token::Colon) {
                        self.advance()?;
                        if self.current() != Some(Token::Id) {
                            return Err(self.error(
                                "expected a field name after the colon of a nested pattern",
                            ));
                        }
                        selectors.push(Some(self.parse_name()?));
                    } else {
                        selectors.push(None);
                    }
                    binder_required = false;
                }
                None | Some(Token::Then | Token::Return | Token::ColonEq | Token::Dedent) => break,
                _ => {
                    return Err(self.error(
                        "expected a flat pattern binder or ','; nested patterns are unsupported",
                    ));
                }
            }
        }
        let close = if self.current() == Some(Token::ParenClose) {
            self.advance()?.span_id
        } else {
            self.report("expected ')' after pattern binders")?;
            self.missing_span()
        };
        let binders = self.node(binders, open, close);
        Ok(PatternFields {
            open,
            binders,
            selectors,
            nested: inner,
            rest,
            close,
        })
    }
}
