//! Local source admissibility and annotation resolution, before layout installation.
//!
//! Collection and nominal shells precede imports. This phase runs after imports;
//! semantic cycles/contracts and use-site privacy remain separate later checks.
use super::*;

#[cfg(test)]
mod tests;

/// Only this module can turn raw declarations into complete, source-free packets.
/// Successful source validation does not imply semantic layout consistency.
pub(super) struct ValidatedSourceSchemas {
    entries: Vec<ValidatedSourceSchema>,
}

struct ValidatedSourceSchema {
    schema: CheckedSourceAggregate,
    constraints: Vec<contracts::Constraint>,
}

impl ValidatedSourceSchemas {
    pub(super) fn install(self, layouts: &mut [contracts::Layout]) {
        assert_eq!(self.entries.len(), layouts.len());
        for (entry, layout) in self.entries.into_iter().zip(layouts) {
            layout.schema = entry.schema;
            layout.constraints = entry.constraints;
        }
    }
}

impl<'a> Checker<'a> {
    pub(super) fn validate_source_schemas(
        &mut self,
    ) -> diagnostics::DiagnosticResult<ValidatedSourceSchemas> {
        // Keep the two passes: every annotation resolves before any constraint.
        // Repeated field validation is intentional: its errors and work are part
        // of the existing checker contract, not an optimization in this refactor.
        let schemas = self.resolve_source_schemas()?;
        self.charge(schemas.len())
            .map_err(|flaw| self.unplaced(flaw))?;
        let mut validated = Vec::new();
        for (index, schema) in schemas.into_iter().enumerate() {
            let entry = self
                .validate_source_schema(index, schema)
                .map_err(|error| self.failure(error, self.module.schemas[index].body.span_id))?;
            validated.push(entry);
        }
        Ok(ValidatedSourceSchemas { entries: validated })
    }

    fn validate_source_schema(
        &mut self,
        index: usize,
        schema: CheckedSourceAggregate,
    ) -> Result<ValidatedSourceSchema> {
        let fields = self.source_fields(index)?;
        self.charge(fields.len())?;
        let names: Vec<_> = fields
            .iter()
            .map(|field| field.name.value.as_str())
            .collect();
        let mut constraints = Vec::new();
        // The type's parameters are in scope in its claims (`count * #size(element)`).
        let scope = self.schema_scope(index)?;
        self.proof.generics = scope.iter().map(|(name, _)| *name).collect();
        self.claim_fields = fields.clone();
        self.claim_schema = Some(index);
        let compiled = (|| -> Result<()> {
            for (slot, field) in fields.iter().enumerate() {
                let annotation = self.field_annotation(field)?;
                self.compile_constraints(
                    annotation,
                    &contracts::Term::Slot(slot),
                    &names,
                    &mut constraints,
                )?;
            }
            Ok(())
        })();
        self.proof.generics.clear();
        self.claim_fields.clear();
        self.claim_schema = None;
        compiled?;
        // Constraint terms use field slots or literal constants, not local
        // layouts. No fields or constraints are installed until all succeed.
        Ok(ValidatedSourceSchema {
            schema,
            constraints,
        })
    }

    fn resolve_source_schemas(
        &mut self,
    ) -> diagnostics::DiagnosticResult<Vec<CheckedSourceAggregate>> {
        self.charge(self.module.schemas.len())
            .map_err(|flaw| self.unplaced(flaw))?;
        let mut output = Vec::new();
        for schema in 0..self.module.schemas.len() {
            let entry = self
                .resolve_source_schema(schema)
                .map_err(|error| self.failure(error, self.module.schemas[schema].body.span_id))?;
            output.push(entry);
        }
        Ok(output)
    }

    fn resolve_source_schema(&mut self, schema: usize) -> Result<CheckedSourceAggregate> {
        let scope = self.schema_scope(schema)?;
        self.fill_numbers(schema)?;
        let declaration = self.module.schemas[schema];
        self.charge(declaration.name.value.len() + scope.len())?;
        let mut parameters = Vec::new();
        for (name, _) in &scope {
            self.charge(name.len())?;
            parameters.push((*name).to_owned());
        }
        let mut fields = Vec::new();
        if let TypeBody::Domain(written) = &declaration.body.value {
            // The hidden integer a linear domain wraps; never written in source.
            let (lower, upper) = self.domain_bounds(written)?;
            fields.push(CheckedSourceField {
                name: "value".to_owned(),
                ty: SourceType::Integer { lower, upper },
                private: true,
                borrow: None,
                length: None,
            });
        }
        let written = self.source_fields(schema)?;
        let siblings: Vec<&str> = written
            .iter()
            .map(|field| field.name.value.as_str())
            .collect();
        for field in written {
            self.validate_field(field)?;
            let annotation = self.field_annotation(field)?;
            let (ty, borrow, length) =
                self.resolve_field_annotation(annotation, &scope, &siblings)?;
            self.charge(field.name.value.len() + 1)?;
            fields.push(CheckedSourceField {
                name: field.name.value.clone(),
                ty,
                private: field.is_private(),
                borrow,
                length,
            });
        }
        self.check_length_fields(&fields)?;
        let borrowing = Self::borrowing_of(&fields);
        Ok(CheckedSourceAggregate {
            name: declaration.name.value.clone(),
            parameters,
            fields,
            variants: self.written_variants(schema, &scope)?,
            capability: self.module.schema_capability[schema],
            kind: AggregateKind::of(declaration),
            wrapping: self.module.schema_wrap[schema],
            defaults: self.parameter_defaults(schema)?,
            bounds: self.parameter_bounds(schema),
            provides: self.provided_traits(schema)?,
            borrowing,
            numbers: self.number_ranges(schema)?,
            domain_claims: self.domain_claims(declaration)?,
            discriminant: None,
        })
    }

    fn source_fields(&mut self, schema: usize) -> Result<Vec<&'a Binding>> {
        self.fields_of(self.module.schemas[schema])
    }

    /// The written fields of a `has` declaration, each checked. Methods are declared as
    /// functions.
    pub(super) fn fields_of(
        &mut self,
        declaration: &'a TypeDeclaration,
    ) -> Result<Vec<&'a Binding>> {
        let TypeBody::Has(members) = &declaration.body.value else {
            return Ok(Vec::new());
        };
        self.charge(members.len())?;
        let mut fields: Vec<&Binding> = Vec::new();
        for member in members {
            let field = match &member.value {
                TypeMember::Binding(field) => field,
                // A provision names a trait; its members are declared as methods.
                TypeMember::Provision(_) | TypeMember::ProvisionApplied(_) => continue,
                TypeMember::Error => return Err(Flaw::unexplained(SourceCheckError::Malformed)),
            };
            if diagnostics::is_method(field) {
                continue;
            }
            self.field_syntax(field)?;
            let name = self.name(&field.name)?;
            self.charge_product(fields.len(), name.len() + 1)?;
            if fields.iter().any(|other| other.name.value == name) {
                return Err(self.declared_twice(
                    &field.name,
                    fields
                        .iter()
                        .find(|other| other.name.value == name)
                        .map(|other| other.name.span_id),
                ));
            }
            fields.push(field);
        }
        Ok(fields)
    }

    pub(super) fn validate_field(&mut self, field: &'a Binding) -> Result<()> {
        if field.parameters.is_some()
            || field.value.is_some()
            || field.convention.is_some()
            || field.result_binder.is_some()
            || field.contract.is_some()
        {
            {
                let detail = "a field is a name and a type".to_owned();
                let support = explain::Support::Fix("remove what follows the type".to_owned());
                return Err(self.explain(
                    SourceCheckError::Unsupported,
                    SourceCheckCode::InvalidField,
                    detail,
                    support,
                ));
            }
        }
        if !field.attributes.is_empty() {
            {
                let detail = "a field takes no attribute".to_owned();
                let support = explain::Support::Fix("remove the attribute".to_owned());
                return Err(self.explain(
                    SourceCheckError::Unsupported,
                    SourceCheckCode::MisplacedAttribute,
                    detail,
                    support,
                ));
            }
        }
        Ok(())
    }
}
