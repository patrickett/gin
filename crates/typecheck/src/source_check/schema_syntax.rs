//! Layout authority depends on retained fields faithfully covering written source.
use super::*;

impl<'a> Checker<'a> {
    pub(super) fn file_syntax(&mut self) -> Result<()> {
        self.charge(self.item_count())?;
        let files = self.files;
        for (index, file) in files.iter().enumerate() {
            let mut cursor = 0;
            let mut previous_directive = false;
            for item in &file.items {
                self.span(item.span_id)?;
                let range = self.range_of(item.span_id);
                let directive = matches!(
                    item.value,
                    Item::Entry | Item::Unchecked | Item::Wrap | Item::Unrestricted
                );
                // `#a, #b` on one line is the same two directives as on two lines.
                let comma = previous_directive
                    && directive
                    && matches!(
                        self.gap_tokens(range.file, cursor, range.start)?,
                        [token] if token.kind == SourceTokenKind::Comma
                    );
                if !comma {
                    self.syntax_trivia(range.file, cursor, range.start)?;
                }
                previous_directive = directive;
                cursor = range.end;
            }
            self.syntax_trivia_to_eof(index as u32, cursor)?;
        }
        Ok(())
    }

    pub(super) fn declaration_syntax(
        &mut self,
        parent: SpanId,
        declaration: &'a TypeDeclaration,
    ) -> Result<()> {
        let range = self.range_of(parent);
        let name = self.range_of(declaration.name.span_id);
        let body = self.range_of(declaration.body.span_id);
        if range.start != name.start || range.end != body.end {
            return Err(SourceCheckError::Malformed);
        }
        let mut cursor = name.end;
        if let Some(parameters) = &declaration.parameters {
            let parameters = self.range_of(parameters.span_id);
            self.syntax_trivia(parameters.file, cursor, parameters.start)?;
            cursor = parameters.end;
        }
        self.syntax_trivia(body.file, cursor, body.start)
    }

    pub(super) fn field_syntax(&mut self, parent: SpanId, field: &'a Binding) -> Result<()> {
        self.validate_field(field)?;
        let range = self.range_of(parent);
        let mut cursor = range.start;
        self.child(parent, field.name.span_id)?;
        let name = self.range_of(field.name.span_id);
        self.syntax_trivia(name.file, cursor, name.start)?;
        cursor = name.end;
        if let Some(annotation) = &field.annotation {
            self.child(parent, annotation.span_id)?;
            self.schema_annotation_syntax(annotation)?;
            let annotation = self.range_of(annotation.span_id);
            self.syntax_trivia(annotation.file, cursor, annotation.start)?;
            cursor = annotation.end;
        }
        // `Type or Other`: each further variant of a result, with the `or` before it.
        for alternative in &field.alternatives {
            self.child(parent, alternative.span_id)?;
            let part = self.range_of(alternative.span_id);
            self.syntax_trivia(part.file, cursor, part.start)?;
            cursor = part.end;
        }
        self.syntax_trivia(range.file, cursor, range.end)
    }

    /// Has members are separated by a comma or a newline, never hidden syntax.
    /// Comments are lexer trivia; their commas and attribute-looking text are inert.
    pub(super) fn field_gap(
        &mut self,
        file: u32,
        start: usize,
        end: usize,
        between: bool,
    ) -> Result<()> {
        let gap = self.gap(file, start, end)?;
        if gap.open_comment
            || gap.commas > usize::from(between)
            || (between && gap.commas == 0 && !gap.newline)
        {
            return Err(SourceCheckError::Malformed);
        }
        Ok(())
    }
}
