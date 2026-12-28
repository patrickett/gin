//! A template is one token to the grammar, and its holes are read when a method call on a line
//! of its own turns out to have been given it.
use ast::{
    Argument, Expr, Expression, LiteralKind, Span, Spanned, Statement, TemplatePart,
    TemplateStatement,
};
use lexer::{Lexer, Token as RawToken, TokenKind as Token};

use crate::cursor::{Cursor, ParseResult};

pub(crate) struct Template {
    pub span: Span,
    /// One more than the holes.
    pub chunks: Vec<Span>,
    pub holes: Vec<Span>,
}

impl Template {
    pub fn new(written: &str, span: Span) -> Self {
        let start = span.start();
        let mut chunks = Vec::new();
        let mut holes = Vec::new();
        let mut text = start;
        for hole in Lexer::holes(written) {
            chunks.push(Span::new(text, start + hole.start));
            holes.push(Span::new(start + hole.start, start + hole.end));
            text = start + hole.end;
        }
        chunks.push(Span::new(text, span.end()));
        Self {
            span,
            chunks,
            holes,
        }
    }
}

impl Cursor<'_, '_> {
    /// The file's tokens see a template as its pieces and the code between them, so what a hole
    /// names is found there like any other name.
    pub(crate) fn lex_template(&mut self, token: RawToken) {
        let written = token.span;
        let template = Template::new(written.extract(self.source), written);
        for (index, chunk) in template.chunks.iter().enumerate() {
            self.lexed.push(RawToken {
                kind: Token::String,
                span: *chunk,
            });
            if let Some(hole) = template.holes.get(index) {
                self.lexed.extend(hole_tokens(self.source, *hole));
            }
        }
        self.templates.insert(written.start(), template);
    }

    /// `statement`, made a template statement when it gives a method a template.
    pub(crate) fn template_statement(
        &mut self,
        mut statement: Spanned<Statement>,
    ) -> ParseResult<Spanned<Statement>> {
        let Some(start) = self.written_template(&statement) else {
            return Ok(statement);
        };
        let template = self.templates.remove(&start).expect("just found");
        let mut parts = Vec::with_capacity(template.chunks.len() + template.holes.len());
        for (index, chunk) in template.chunks.iter().enumerate() {
            let written = chunk.extract(self.source).to_owned();
            let text = Expr::Literal(LiteralKind::String, written);
            parts.push(TemplatePart::Text(Spanned::new(
                text,
                self.spans.insert(*chunk),
            )));
            if let Some(hole) = template.holes.get(index) {
                parts.push(TemplatePart::Hole(self.parse_hole(*hole)?));
            }
        }
        let Statement::Expression(call) = statement.value else {
            unreachable!("a template is given by an expression statement");
        };
        statement.value = Statement::Template(Box::new(TemplateStatement { call, parts }));
        Ok(statement)
    }

    /// Where the template starts that `statement` gives a method of a name or a field.
    fn written_template(&self, statement: &Spanned<Statement>) -> Option<usize> {
        let Statement::Expression(expression) = &statement.value else {
            return None;
        };
        let Expr::Call { callee, arguments } = &expression.value else {
            return None;
        };
        let Expr::Member { base, .. } = &callee.value else {
            return None;
        };
        let [argument] = arguments.value.as_slice() else {
            return None;
        };
        let Argument::Positional(value) = &argument.value else {
            return None;
        };
        let written = self.spans.get(value.span_id);
        let template = self.templates.get(&written.start())?;
        (template.span == written && is_place(base)).then_some(written.start())
    }

    /// The expression between `\(` and `)`, read as if it were the whole source.
    fn parse_hole(&mut self, hole: Span) -> ParseResult<Expression> {
        let mut raw = Vec::new();
        for token in hole_tokens(self.source, hole) {
            if token.kind != Token::Comment {
                let span = self.spans.insert(token.span);
                raw.push(Spanned::new(token.kind, span));
            }
        }
        // One line, so there is no layout to work out; `layout::normalize` would read the
        // hole's column as an indentation.
        let no_starts = vec![false; raw.len()];
        let tokens = std::mem::replace(&mut self.tokens, raw);
        let starts = std::mem::replace(&mut self.statement_starts, no_starts);
        let position = std::mem::replace(&mut self.position, 0);
        let layout_end = self.expression_layout_end.take();
        let closes = crate::layout::parenthesis_closes(
            &self.tokens,
            &self.statement_starts,
            &self.spans,
            self.options,
        )?;
        let closes = std::mem::replace(&mut self.parenthesis_closes, closes);
        let value = self.parse_expression().and_then(|value| {
            if self.current().is_some_and(|token| token != Token::Newline) {
                return Err(self.error("a hole holds one expression"));
            }
            Ok(value)
        });
        self.tokens = tokens;
        self.statement_starts = starts;
        self.position = position;
        self.expression_layout_end = layout_end;
        self.parenthesis_closes = closes;
        Ok(value?)
    }
}

fn hole_tokens(source: &str, hole: Span) -> impl Iterator<Item = RawToken> {
    Lexer::new(hole.extract(source)).map(move |mut token| {
        let span = token.span.to_range();
        token.span = Span::new(hole.start() + span.start, hole.start() + span.end);
        token
    })
}

fn is_place(expression: &Expression) -> bool {
    match &expression.value {
        Expr::Name(_) => true,
        Expr::Member { base, .. } => is_place(base),
        _ => false,
    }
}
