//! What a field may be, checked before its annotation decides a layout.
use super::*;

impl<'a> Checker<'a> {
    pub(super) fn field_syntax(&mut self, field: &'a Binding) -> Result<()> {
        self.validate_field(field)?;
        if let Some(annotation) = &field.annotation {
            self.schema_annotation_syntax(annotation)?;
        }
        Ok(())
    }

    fn schema_annotation_syntax(&mut self, annotation: &'a Spanned<Annotation>) -> Result<()> {
        match &annotation.value {
            Annotation::Expression(expression) => self.schema_expression_syntax(expression),
            Annotation::Domain {
                is_keyword: None,
                domain,
            } => self.schema_domain_syntax(domain),
            // `capacity Count(x) and capacity <= limit`: a field with claims.
            Annotation::Refined {
                base: Some(base),
                refinements,
            } => {
                self.schema_expression_syntax(base)?;
                self.schema_refinements_syntax(refinements)
            }
            _ => Err(self.type_wanted(SourceCheckError::Unsupported, annotation.span_id)),
        }
    }

    fn schema_domain_syntax(&mut self, domain: &'a Spanned<TypeDomain>) -> Result<()> {
        self.charge(domain.refinements.len() + 2)?;
        let DomainBase::Range { lower, upper, .. } = &domain.base.value else {
            return Err(self.range_wanted(SourceCheckError::Unsupported, domain.span_id));
        };
        self.schema_expression_syntax(lower)?;
        self.schema_expression_syntax(upper)?;
        self.schema_refinements_syntax(&domain.refinements)?;
        Ok(())
    }

    fn schema_refinements_syntax(&mut self, refinements: &'a [Spanned<Refinement>]) -> Result<()> {
        for clause in refinements {
            match &clause.predicate.value {
                RefinementPredicate::Expression(expression) => {
                    self.schema_expression_syntax(expression)?;
                }
                RefinementPredicate::ImplicitComparison { operator, right } => {
                    self.comparison(operator)?;
                    self.schema_expression_syntax(right)?;
                }
                RefinementPredicate::ImplicitDomain(domain) => {
                    self.schema_domain_syntax(domain)?;
                }
            }
        }
        Ok(())
    }

    fn schema_expression_syntax(&mut self, root: &'a Expression) -> Result<()> {
        self.charge(1)?;
        let mut pending = vec![root];
        while let Some(expression) = pending.pop() {
            self.charge(1)?;
            match &expression.value {
                Expr::Name(_) => {}
                Expr::Literal(LiteralKind::Integer, _) => {
                    let text = literal_spelling(expression)?;
                    self.integer(text, false)?;
                }
                Expr::Group(child) => {
                    self.charge(1)?;
                    pending.push(child);
                }
                // `data ref T` / `data mut T`: a field that borrows. Where one may appear is
                // decided when the field's type is resolved, not by its spelling.
                Expr::PrefixedType(prefix) if Self::is_borrow_prefix(prefix) => {
                    self.charge(1)?;
                    pending.push(&prefix.target);
                }
                Expr::Sequence(sequence) => {
                    self.charge(sequence.elements.len())?;
                    pending.extend(&sequence.elements);
                }
                Expr::Array(array) => self.schema_array_syntax(array, &mut pending)?,
                Expr::Call { callee, arguments } => {
                    self.schema_arguments_syntax(arguments, &mut pending)?;
                    self.charge(1)?;
                    pending.push(callee);
                }
                Expr::Unary { operator, operand } => {
                    self.unary(operator, UnaryOperator::Negate)?;
                    if matches!(operand.value, Expr::Literal(LiteralKind::Integer, _)) {
                        let text = literal_spelling(operand)?;
                        self.integer(text, true)?;
                    } else {
                        self.charge(1)?;
                        pending.push(operand);
                    }
                }
                Expr::Binary { left, right, .. } => {
                    self.charge(2)?;
                    pending.extend([left.as_ref(), right.as_ref()]);
                }
                // `cell.field` or `cell.accessor`: a field of another field of the record, which
                // the claim's term resolution reads (an accessor unfolds to its field).
                Expr::Member { base, name } => {
                    self.name(name)?;
                    self.charge(1)?;
                    pending.push(base);
                }
                // `#size`, `#alignment`: a compile-time query in a claim.
                Expr::Query { name, .. } => {
                    self.name(name)?;
                }
                _ => {
                    return Err(self.type_wanted(SourceCheckError::Unsupported, expression.span_id));
                }
            }
        }
        Ok(())
    }

    fn schema_arguments_syntax(
        &mut self,
        arguments: &'a Spanned<Vec<Spanned<Argument>>>,
        pending: &mut Vec<&'a Expression>,
    ) -> Result<()> {
        self.charge(arguments.value.len())?;
        for argument in &arguments.value {
            let Argument::Positional(expression) = &argument.value else {
                return Err(self.type_argument_wanted(SourceCheckError::Type, argument.span_id));
            };
            pending.push(expression);
        }
        Ok(())
    }

    fn schema_array_syntax(
        &mut self,
        array: &'a ArrayExpression,
        pending: &mut Vec<&'a Expression>,
    ) -> Result<()> {
        self.charge(array.elements.len() + 1)?;
        pending.extend(&array.elements);
        pending.extend(array.length.iter().map(|length| &length.value));
        Ok(())
    }
}
