//! The head of a `when condition` statement, shared by the file body stack and the block
//! frames of expressions.

use ast::{
    Block, ElseBranch, Expr, Expression, IsTest, MatchPattern, SpanId, Spanned, Statement,
    WhenIsStatement, WhenStatement,
};
use lexer::TokenKind as Token;

use crate::cursor::{Cursor, ParseError, ParseResult};

pub(crate) struct WhenHead {
    pub when_keyword: SpanId,
    /// The condition, or the subject of a one-armed case.
    pub condition: Expression,
    /// `is Pattern`, for a one-armed case.
    pub pattern: Option<(SpanId, Spanned<MatchPattern>)>,
}

impl WhenHead {
    /// The statement this head starts, once its blocks are read.
    pub fn into_statement(
        self,
        then_block: Spanned<Block>,
        else_branch: Option<ElseBranch>,
    ) -> Statement {
        match self.pattern {
            None => Statement::When(Box::new(WhenStatement {
                when_keyword: self.when_keyword,
                condition: self.condition,
                then_block,
                else_branch,
            })),
            Some((is_keyword, pattern)) => Statement::WhenIs(Box::new(WhenIsStatement {
                when_keyword: self.when_keyword,
                subject: self.condition,
                is_keyword,
                pattern,
                then_block,
                else_branch,
            })),
        }
    }
}

impl Cursor<'_, '_> {
    /// Reads `when condition` when `return` or an indented block follows, and otherwise leaves
    /// the position and diagnostics as they were.
    ///
    /// Anything else, such as `when c then value else other` or `when x is`, is the expression
    /// form: `then` comes before a value and nothing else.
    pub(crate) fn parse_when_head(&mut self) -> ParseResult<Option<WhenHead>> {
        let saved = (self.position, self.diagnostics.len());
        let when_keyword = self.advance()?.span_id;
        // `when` alone on its line starts a chain of arms.
        if matches!(self.current(), None | Some(Token::Newline)) {
            self.position = saved.0;
            return Ok(None);
        }
        let condition = self.parse_condition()?;
        let mut head = None;
        // `is` followed by a pattern on the same line is a one-armed case; `is` ending the
        // line starts the arms of a full case, which is an expression.
        let mut pattern = None;
        let mut condition = condition;
        if self.current() == Some(Token::Is) {
            let is_keyword = self.advance()?.span_id;
            if !matches!(self.current(), None | Some(Token::Newline | Token::Dedent)) {
                let (matched, depth) = self.parse_match_pattern()?;
                if !matches!(matched.value, MatchPattern::Variant(_)) {
                    // `x is 3` and `x is in Byte` test a number: a condition, not a case.
                    let start = condition.span_id;
                    let end = matched.span_id;
                    self.check_expression_depth(depth + 1)?;
                    condition = self.node(
                        Expr::IsTest(Box::new(IsTest {
                            subject: condition,
                            is_keyword,
                            pattern: matched,
                        })),
                        start,
                        end,
                    );
                } else {
                    pattern = Some((is_keyword, matched));
                }
                // `when x is P and y is Q then`: the test is the left of a longer condition.
                if pattern.is_none() || matches!(self.current(), Some(Token::And | Token::Or)) {
                    if let Some((is_keyword, matched)) = pattern.take() {
                        let start = condition.span_id;
                        let end = matched.span_id;
                        self.check_expression_depth(depth + 1)?;
                        condition = self.node(
                            Expr::IsTest(Box::new(IsTest {
                                subject: condition,
                                is_keyword,
                                pattern: matched,
                            })),
                            start,
                            end,
                        );
                    }
                    condition = self.continue_condition(condition, depth + 1)?;
                }
            }
        }
        let started = pattern.is_some()
            || matches!(condition.value, Expr::IsTest(_))
            || self.tokens[self.position - 1].value != Token::Is;
        if started && self.current() == Some(Token::Then) {
            self.reject_then_before_statement()?;
        } else if started
            && matches!(
                self.current(),
                None | Some(Token::Return | Token::Newline | Token::Dedent)
            )
        {
            head = Some(WhenHead {
                when_keyword,
                condition,
                pattern,
            });
        }
        if head.is_none() {
            self.position = saved.0;
            self.diagnostics.truncate(saved.1);
        }
        Ok(head)
    }

    /// Moves to the indented block of a `when` statement, leaving the next line alone when
    /// there is none.
    pub(crate) fn require_block(&mut self) -> ParseResult<()> {
        if !self.indented_block_follows() {
            return Err(self.error("expected 'return' or an indented block"));
        }
        self.skip_newlines();
        Ok(())
    }

    pub(crate) fn indented_block_follows(&self) -> bool {
        self.tokens[self.position..]
            .iter()
            .map(|token| token.value)
            .find(|token| *token != Token::Newline)
            == Some(Token::Indent)
    }

    pub(crate) fn stray_else(&mut self) -> ParseError {
        self.error("'else' follows an indented block: a one-line 'when' takes none")
    }

    /// At a `then`: it must come before a value, never before `return`, a block or another
    /// statement.
    pub(crate) fn reject_then_before_statement(&mut self) -> ParseResult<()> {
        let saved = (self.position, self.diagnostics.len());
        self.advance()?;
        let message = if self.current() == Some(Token::Return) {
            Some("'return' takes no 'then': write 'when condition return value'")
        } else if matches!(self.current(), None | Some(Token::Newline | Token::Dedent)) {
            Some("an indented block takes no 'then'")
        } else if self.starts_assignment()
            || self.starts_is_destructure()
            || self.expression_statement_follows()?
        {
            Some("'then' comes before a value: put this statement in an indented block")
        } else {
            None
        };
        self.position = saved.0;
        if let Some(message) = message {
            return Err(self.error(message));
        }
        self.diagnostics.truncate(saved.1);
        Ok(())
    }

    /// An expression after `then` is a statement unless `else` follows it.
    fn expression_statement_follows(&mut self) -> ParseResult<bool> {
        let saved = (self.position, self.diagnostics.len());
        self.parse_expression()?;
        let followed = self.current() != Some(Token::Else);
        self.position = saved.0;
        self.diagnostics.truncate(saved.1);
        Ok(followed)
    }
}
