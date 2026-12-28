//! Writing a [`TemplateStatement`] out as the calls it stands for.
use crate::visit::Walk;
use crate::{
    Argument, Block, Expr, Expression, Name, SourceFile, SpanId, SpanTable, Spanned, Statement,
    TemplatePart, TemplateStatement,
};

impl SourceFile {
    /// Replaces each template statement with its calls, for a pass that reads calls only. Every
    /// node made here sits inside the statement it replaces.
    pub fn lower_templates(&mut self) {
        let mut spans = std::mem::take(&mut self.span_table);
        self.walk(&mut Lower { spans: &mut spans });
        self.span_table = spans;
    }
}

struct Lower<'a> {
    spans: &'a mut SpanTable,
}

impl Walk for Lower<'_> {
    fn block(&mut self, block: &mut Block) {
        if !block
            .statements
            .iter()
            .any(|statement| matches!(statement.value, Statement::Template(_)))
        {
            return;
        }
        for statement in std::mem::take(&mut block.statements) {
            match &statement.value {
                Statement::Template(template) => {
                    self.calls(statement.span_id, template, &mut block.statements);
                }
                _ => block.statements.push(statement),
            }
        }
    }
}

impl Lower<'_> {
    fn calls(
        &mut self,
        whole: SpanId,
        template: &TemplateStatement,
        statements: &mut Vec<Spanned<Statement>>,
    ) {
        let Expr::Call { callee, .. } = &template.call.value else {
            return;
        };
        let Expr::Member { base, name } = &callee.value else {
            return;
        };
        for part in &template.parts {
            let (receiver, argument) = match part {
                TemplatePart::Text(text) if is_empty(text) => continue,
                TemplatePart::Text(text) => (self.copy_place(base), text.clone()),
                TemplatePart::Hole(value) => (value.clone(), self.copy_place(base)),
            };
            statements.push(self.method_call(whole, receiver, name, argument));
        }
    }

    fn fresh(&mut self, span: SpanId) -> SpanId {
        let span = self.spans.get(span);
        self.spans.insert(span)
    }

    fn copy_name(&mut self, name: &Name) -> Name {
        let mut copy = name.clone();
        copy.span_id = self.fresh(name.span_id);
        copy
    }

    /// A name or a field of one, which is all a template's receiver may be.
    fn copy_place(&mut self, place: &Expression) -> Expression {
        let value = match &place.value {
            Expr::Member { base, name } => Expr::Member {
                base: Box::new(self.copy_place(base)),
                name: self.copy_name(name),
            },
            other => other.clone(),
        };
        Spanned::new(value, self.fresh(place.span_id))
    }

    fn method_call(
        &mut self,
        whole: SpanId,
        receiver: Expression,
        method: &Name,
        argument: Expression,
    ) -> Spanned<Statement> {
        let callee = Expr::Member {
            base: Box::new(receiver),
            name: self.copy_name(method),
        };
        let callee = Spanned::new(callee, self.fresh(whole));
        let argument = Spanned::new(Argument::Positional(argument), self.fresh(whole));
        let call = Expr::Call {
            callee: Box::new(callee),
            arguments: Spanned::new(vec![argument], self.fresh(whole)),
        };
        let call = Spanned::new(call, self.fresh(whole));
        Spanned::new(Statement::Expression(call), self.fresh(whole))
    }
}

/// `"\\(` and `)"` hold no text.
fn is_empty(text: &Expression) -> bool {
    let Expr::Literal(_, written) = &text.value else {
        return false;
    };
    let body = written
        .strip_suffix("\\(")
        .unwrap_or_else(|| &written[..written.len() - 1]);
    body.len() == 1
}
