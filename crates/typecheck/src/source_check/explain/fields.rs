//! Fields: which are missing, unknown or given the wrong value.
use super::*;

impl<'a> Checker<'a> {
    pub(in crate::source_check) fn fields_left_out(&mut self, schema: usize) -> Flaw {
        let schema = &self.module.layouts[schema].schema;
        let fields = schema.fields.iter().map(|field| field.name.as_str());
        let fields = fields.collect::<Vec<_>>().join(", ");
        let detail = format!("`{}` has {fields}", schema.name);
        let fix = "name every field, or end with `...`".to_owned();
        self.explain(
            SourceCheckError::Type,
            SourceCheckCode::WrongFields,
            detail,
            Support::Fix(fix),
        )
    }

    pub(in crate::source_check) fn field_annotation(
        &mut self,
        field: &'a Binding,
    ) -> Result<&'a Spanned<Annotation>> {
        field.annotation.as_ref().ok_or_else(|| {
            let name = &field.name.value;
            let detail = format!("the field `{name}` has no type");
            let fix = format!("write one after its name, as in `{name} in 0 to 9`");
            self.explain(
                SourceCheckError::Type,
                SourceCheckCode::MissingType,
                detail,
                Support::Fix(fix),
            )
        })
    }

    pub(in crate::source_check) fn labels_are_not_fields(&mut self, schema: usize) -> Flaw {
        let owner = &self.module.layouts[schema].schema.name;
        let explanation = Explanation {
            numbers: Numbers::Unrelated,
            ..Explanation::new(
                SourceCheckCode::WrongFields,
                format!("the names here are not the fields of `{owner}`"),
                Support::Fix(self.fields_help(schema)),
            )
        };
        self.explain_with(SourceCheckError::Type, explanation)
    }

    fn field_names(&self, schema: usize) -> Vec<String> {
        let fields = &self.module.layouts[schema].schema.fields;
        fields
            .iter()
            .filter(|field| !field.private && !field.name.is_empty())
            .map(|field| format!("`{}`", field.name))
            .collect()
    }

    fn fields_help(&self, schema: usize) -> String {
        let names = self.field_names(schema);
        match names.as_slice() {
            [] => "it has no field to name".to_owned(),
            [one] => format!("its field is {one}"),
            many => format!("its fields are {}", many.join(", ")),
        }
    }

    pub(in crate::source_check) fn no_field(&self, schema: usize, name: &str) -> Flaw {
        let owner = &self.module.layouts[schema].schema.name;
        let explanation = Explanation::new(
            SourceCheckCode::UnknownField,
            format!("`{owner}` has no field `{name}`"),
            Support::Fix(self.fields_help(schema)),
        );
        self.explain_with(SourceCheckError::UnknownName, explanation)
    }

    /// `schema` named as a value, without the fields that make one.
    pub(in crate::source_check) fn fields_wanted(&mut self, schema: usize) -> Flaw {
        let owner = &self.module.layouts[schema].schema.name;
        let names = self.field_names(schema);
        let message = if names.is_empty() {
            format!("`{owner}` is a type: a value of it is made with what it holds, `{owner}(...)`")
        } else {
            format!(
                "`{owner}` is a type: a value of it is made with {}",
                names.join(", ")
            )
        };
        let fix = format!("write it as `{owner}(...)`");
        self.explain_type(SourceCheckCode::NotAValue, message, Support::Fix(fix))
    }

    /// Why `arguments` are not the fields of `schema`, unless `error` already says.
    pub(in crate::source_check) fn wrong_fields(
        &mut self,
        error: Flaw,
        schema: usize,
        arguments: &'a Spanned<Vec<Spanned<Argument>>>,
    ) -> Flaw {
        if error != SourceCheckError::Type {
            return error;
        }
        let owner = self.module.layouts[schema].schema.name.clone();
        let fields = &self.module.layouts[schema].schema.fields;
        let mut missing: Vec<&str> = fields.iter().map(|field| field.name.as_str()).collect();
        let mut wrong = None;
        for argument in &arguments.value {
            let (name, shorthand) = match &argument.value {
                Argument::Named { name, .. } => (name.value.as_str(), false),
                Argument::Positional(Spanned {
                    value: Expr::Name(name),
                    ..
                }) => (name.as_str(), true),
                _ => continue,
            };
            if let Some(at) = missing.iter().position(|field| *field == name) {
                missing.remove(at);
            } else if wrong.is_none() {
                let twice = fields.iter().any(|field| field.name == name);
                wrong = Some((name, argument.span_id, twice, shorthand));
            }
        }
        let missing: Vec<String> = missing
            .iter()
            .filter(|name| !name.is_empty())
            .map(|name| format!("`{name}`"))
            .collect();
        let missing = missing.join(", ");
        let mut wrong_at = None;
        let mut explanation = match wrong {
            Some((name, at, twice, shorthand)) => {
                wrong_at = Some(at);
                let fix = match missing.as_str() {
                    "" if twice => "leave one of the two out".to_owned(),
                    "" => self.fields_help(schema),
                    missing if shorthand => format!(
                        "a value is given for a field by its name, as in `field: {name}`; still without a value: {missing}"
                    ),
                    missing => format!("still without a value: {missing}"),
                };
                let message = if twice {
                    format!("the field `{name}` is given twice")
                } else {
                    format!("`{owner}` has no field `{name}`")
                };
                Explanation::new(
                    if twice {
                        SourceCheckCode::WrongFields
                    } else {
                        SourceCheckCode::UnknownField
                    },
                    message,
                    Support::Fix(fix),
                )
            }
            None if missing.is_empty() => return error,
            None => Explanation::new(
                SourceCheckCode::WrongFields,
                format!("`{owner}` is made without a value for {missing}"),
                Support::Fix(format!("give a value for {missing}")),
            ),
        };
        explanation.numbers = Numbers::Unrelated;
        if let Some(declaration) = self.module.schemas.get(schema) {
            explanation
                .related
                .push((declaration.name.span_id, "declared here".to_owned()));
        }
        let flaw = self.explain_with(error.kind, explanation);
        match wrong_at {
            Some(at) => flaw.at(at),
            None => flaw,
        }
    }

    /// Point a value that does not fit its field at itself and at the field.
    pub(in crate::source_check) fn field_misfit(
        &mut self,
        mut error: Flaw,
        schema: usize,
        given: &[(usize, &'a Expression)],
    ) -> Flaw {
        let Some(explanation) = error.misfit() else {
            return error;
        };
        let Some(index) = explanation.field else {
            return error;
        };
        let Some((_, value)) = given.iter().find(|(field, _)| *field == index) else {
            return error;
        };
        let name = &self.module.layouts[schema].schema.fields[index].name;
        if let Some(declaration) = self.module.schemas.get(schema)
            && let TypeBody::Has(members) = &declaration.body.value
            && let Some(field) = members.iter().find(|member| {
                matches!(&member.value, TypeMember::Binding(field) if field.name.value == *name)
            })
        {
            explanation
                .related
                .push((field.span_id, "the field is declared here".to_owned()));
        }
        error.at(value.span_id)
    }
}
