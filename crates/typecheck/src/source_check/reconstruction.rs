//! Casts between numbers and domains, and who may make a value of a type out of memory.
use super::*;

impl<'a> Checker<'a> {
    pub(super) fn cast_syntax(
        &mut self,
        expression: &'a Expression,
        value: &'a Expression,
        as_keyword: SpanId,
        target: &'a Expression,
    ) -> Result<()> {
        for span in [value.span_id, as_keyword, target.span_id] {
            self.child(expression.span_id, span)?;
        }
        self.keyword(as_keyword, "as")?;
        let range = self.range_of(expression.span_id);
        let value = self.range_of(value.span_id);
        let keyword = self.range_of(as_keyword);
        let target = self.range_of(target.span_id);
        if range.start != value.start || range.end != target.end {
            return Err(SourceCheckError::Malformed);
        }
        self.syntax_trivia(target.file, value.end, keyword.start)?;
        self.syntax_trivia(target.file, keyword.end, target.start)
    }

    pub(super) fn cast_target(&mut self, expression: &'a Expression) -> Result<SourceType> {
        self.charge(self.proof.generics.len())?;
        let scope: Vec<_> = self
            .proof
            .generics
            .iter()
            .enumerate()
            .map(|(index, name)| {
                (
                    *name,
                    SourceType::Generic {
                        index: index as u32,
                    },
                )
            })
            .collect();
        self.resolve_type(expression, &scope)
    }

    /// `value as Target`: a number (or a domain over one) viewed as another domain. The
    /// conversion holds only where the value's range is proved to fit.
    pub(super) fn reconstruct(&mut self, value: Value, target: SourceType) -> Result<Value> {
        self.charge(1)?;
        self.number_cast(value, target)
    }
}
