//! Names: unknown, declared twice, bound so that they cannot be written, or needing themselves.
use super::*;

impl<'a> Checker<'a> {
    /// No declaration answers to `name`.
    pub(in crate::source_check) fn unknown(&self, name: &str) -> Flaw {
        let said = Said::Unknown(name.to_owned());
        Flaw::told(SourceCheckError::UnknownName, self.visiting, said)
    }

    /// `flaw` of resolving `annotation`; a name nothing declares is said to be wanted as a type.
    pub(in crate::source_check) fn unknown_type(
        &self,
        flaw: Flaw,
        annotation: &Expression,
    ) -> Flaw {
        if flaw != SourceCheckError::UnknownName {
            return flaw;
        }
        let kind = SourceCheckError::Unsupported;
        let Some(told) = flaw.told else {
            let message = "a name in this type annotation is not defined or imported".to_owned();
            let fix = "check the names in it, or import them".to_owned();
            let explanation =
                Explanation::new(SourceCheckCode::UnknownType, message, Support::Fix(fix));
            return self.explain_with(kind, explanation).at(annotation.span_id);
        };
        let said = match told.said {
            Said::Unknown(name) => {
                let near = self.similar_names(&name, false);
                let fix = near.unwrap_or_else(|| DECLARE.to_owned());
                let message = format!("there is no type `{name}` in scope");
                Said::Explained(Explanation::new(
                    SourceCheckCode::UnknownType,
                    message,
                    Support::Fix(fix),
                ))
            }
            said => said,
        };
        Flaw::told(kind, told.at, said)
    }

    /// The names closest to `name`: types, and unless a type is wanted, values and functions.
    pub(super) fn similar_names(&self, name: &str, values: bool) -> Option<String> {
        let locals = self.proof.names.iter().map(|(name, _)| *name);
        let locals = locals.filter(|_| values);
        let functions = self.module.function_names.iter().filter(|_| values);
        let types = self.module.type_names.iter();
        let declared = functions.chain(types).map(|(name, _)| name.as_str());
        let mut near: Vec<(usize, &str)> = locals
            .chain(declared)
            .filter(|other| !other.contains('#'))
            .filter_map(|other| Some((near_distance(name, other)?, other)))
            .collect();
        near.sort_unstable();
        near.dedup();
        near.truncate(SUGGESTIONS_MAX);
        let near: Vec<String> = near.iter().map(|(_, name)| format!("`{name}`")).collect();
        match near.as_slice() {
            [] => None,
            [one] => Some(format!("{one} has a similar name")),
            many => Some(format!("these have similar names: {}", many.join(", "))),
        }
    }

    pub(in crate::source_check) fn not_assignable(&mut self, name: &str) -> Flaw {
        let parameters = self.proof.parameter_roles.iter();
        let parameters = parameters.filter(|role| matches!(role, calls::Parameter::Value(_)));
        let parameters = parameters.count();
        let at = self.proof.names.position(name);
        let fix = if at.is_some_and(|at| at < parameters) {
            "a parameter can be changed when it is `mut`".to_owned()
        } else {
            format!("bind it with `:` to change it later, as in `{name}: ...`")
        };
        let mut explanation = Explanation::new(
            SourceCheckCode::NotMutable,
            format!("`{name}` cannot be changed"),
            Support::Fix(fix),
        );
        if let Some(at) = self.declared.get(name) {
            explanation.related.push((*at, "bound here".to_owned()));
        }
        self.explain_with(SourceCheckError::Immutable, explanation)
    }

    /// `error` from declaring `parameter`; a repeated name points at the one before it.
    pub(in crate::source_check) fn parameter_again(
        &mut self,
        error: Flaw,
        binding: &'a Binding,
        parameter: &'a ast::Parameter,
    ) -> Flaw {
        if error != SourceCheckError::Duplicate {
            return error;
        }
        let name = &parameter.name;
        let parameters = diagnostics::declared_parameters(binding).into_iter();
        let mut parameters = parameters.flat_map(|parameters| &parameters.value);
        let first = parameters.find(|other| other.value.name.value == name.value);
        let first = first.map(|first| first.value.name.span_id);
        self.declared_twice(name, first.filter(|at| *at != name.span_id))
    }

    /// `name` is only lent to this function, which may not move it.
    pub(in crate::source_check) fn only_lent(&mut self, name: &str) -> Flaw {
        let mut explanation = Explanation::new(
            SourceCheckCode::MoveOutOfBorrow,
            format!("`{name}` is only lent to this function, so it cannot be moved or ended here"),
            Support::Fix("take it without `ref` or `mut` to own it".to_owned()),
        );
        if let Some(at) = self.declared.get(name) {
            explanation.related.push((*at, "lent here".to_owned()));
        }
        self.explain_with(SourceCheckError::MoveOutOfBorrow, explanation)
    }

    pub(in crate::source_check) fn name_taken(&mut self, name: &str) -> Flaw {
        let mut explanation = Explanation::new(
            SourceCheckCode::DeclaredTwice,
            format!("`{name}` is already declared"),
            Support::Fix("give one of them another name".to_owned()),
        );
        if let Some(at) = self.declared.get(name) {
            explanation
                .related
                .push((*at, "first declared here".to_owned()));
        }
        self.explain_with(SourceCheckError::Duplicate, explanation)
    }

    pub(in crate::source_check) fn declared_twice(
        &mut self,
        name: &ast::Name,
        first: Option<SpanId>,
    ) -> Flaw {
        let mut explanation = Explanation::new(
            SourceCheckCode::DeclaredTwice,
            format!("`{}` is declared twice", name.value),
            Support::Fix("give one of them another name".to_owned()),
        );
        let first = first.map(|at| (at, "first declared here".to_owned()));
        explanation.related.extend(first);
        self.explain_with(SourceCheckError::Duplicate, explanation)
            .at(name.span_id)
    }

    /// `name` of `schema` is written outside the code that may read it.
    pub(in crate::source_check) fn private(&self, schema: usize, name: &str) -> Flaw {
        let layout = &self.module.layouts[schema].schema;
        let owner = &layout.name;
        if layout.kind != AggregateKind::Domain {
            return self.private_field(owner, name);
        }
        self.explain(
            SourceCheckError::Privacy,
            SourceCheckCode::PrivateName,
            format!("the number a `{owner}` holds is private to it"),
            Support::Here(format!("only the methods of `{owner}` use it")),
        )
    }

    pub(in crate::source_check) fn private_field(&self, owner: &str, name: &str) -> Flaw {
        self.explain(
            SourceCheckError::Privacy,
            SourceCheckCode::PrivateName,
            format!("`{name}` is private to the module that declares `{owner}`"),
            Support::Here("a name that starts with `_` is private".to_owned()),
        )
    }

    pub(in crate::source_check) fn without_value(&self, binding: &Binding) -> Flaw {
        let name = &binding.name.value;
        self.miswritten(
            SourceCheckError::MissingBody,
            SourceCheckCode::MissingBody,
            format!("`{name}` is given no value"),
            format!("write one after its type, as in `{name} in 0 to 9: 5`"),
        )
        .at(binding.name.span_id)
    }

    /// Where `name` says what it is.
    pub(in crate::source_check) fn declared_at(&self, name: &str) -> Support {
        match self.declared.get(name) {
            Some(at) => Support::There(*at, format!("`{name}` is declared here")),
            None => Support::Fix(format!("give `{name}` another value")),
        }
    }

    /// `local.name(...)` where no lookup found the method.
    pub(in crate::source_check) fn require_method(&mut self, callee: &'a Expression) -> Result<()> {
        let Expr::Member { base, name } = &callee.value else {
            return Ok(());
        };
        let Expr::Name(head) = &base.value else {
            return Ok(());
        };
        let Some(index) = self.local_position(head)? else {
            return Ok(());
        };
        let held = self.proof.names[index].1;
        let mut explanation = Explanation::new(
            SourceCheckCode::UnknownMethod,
            format!("{} has no method `{}`", self.value_phrase(held), name.value),
            Support::Fix("use a method the type declares".to_owned()),
        );
        if let Some(at) = self.declared.get(head.as_str()) {
            let label = format!("`{head}` is {}", self.value_phrase(held));
            explanation.related.push((*at, label));
        }
        Err(self.explain_with(SourceCheckError::UnknownName, explanation))
    }

    /// The item `name` declares what another item already does.
    pub(in crate::source_check) fn declared_again(&mut self, name: &'a ast::Name) -> Flaw {
        let items = self.files.iter().flat_map(|file| &file.items);
        let mut names = items.filter_map(|item| match &item.value {
            ast::Item::Type(declaration) => Some(&declaration.name),
            ast::Item::Binding(binding) => Some(&binding.name),
            _ => None,
        });
        let other = names.find(|other| other.value == name.value && other.span_id != name.span_id);
        let explanation = Explanation {
            numbers: Numbers::Unrelated,
            related: other
                .map(|other| (other.span_id, "also declared here".to_owned()))
                .into_iter()
                .collect(),
            ..Explanation::new(
                SourceCheckCode::DeclaredTwice,
                format!("`{}` is declared twice", name.value),
                Support::Fix("give one of them another name".to_owned()),
            )
        };
        self.explain_with(SourceCheckError::Duplicate, explanation)
            .at(name.span_id)
    }

    /// What is left of `bindings` when none can be checked before the others: some of them need
    /// each other. `graph` has what each one uses.
    pub(in crate::source_check) fn needs_itself(
        &self,
        bindings: &[diagnostics::FunctionDeclaration<'a>],
        graph: &[Vec<usize>],
    ) -> SourceCheckFailure {
        let left = |index: &usize| self.module.functions[*index].is_none();
        let mut path: Vec<usize> = Vec::new();
        let mut next = (0..bindings.len()).find(left);
        while let Some(index) = next
            && !path.contains(&index)
        {
            path.push(index);
            next = graph[index].iter().copied().find(left);
        }
        let Some(start) = next.and_then(|index| path.iter().position(|other| *other == index))
        else {
            return SourceCheckFailure::bare(SourceCheckError::Malformed);
        };
        let circle = &path[start..];
        let name = |index: usize| {
            let own = &bindings[index].binding.name.value;
            match bindings[index].receiver {
                Some(schema) => format!("`{}.{own}`", self.module.schemas[schema].name.value),
                None => format!("`{own}`"),
            }
        };
        let first = bindings[circle[0]].binding;
        let function = diagnostics::declared_parameters(first).is_some();
        let message = match circle {
            [only] if function => format!("{} calls itself, which is not supported", name(*only)),
            [only] => format!("{} is worked out from itself", name(*only)),
            [one, next, ..] => format!(
                "{} needs {}, which leads back to {}",
                name(*one),
                name(*next),
                name(*one)
            ),
            [] => return SourceCheckFailure::bare(SourceCheckError::Malformed),
        };
        let fix = match function {
            true => "repeat with a loop instead",
            false => "give it a value that does not use its own name",
        };
        let related = circle[1..].iter().map(|index| {
            let at = bindings[*index].binding.name.span_id;
            (at, "part of the same circle".to_owned())
        });
        let explanation = Explanation {
            numbers: Numbers::Unrelated,
            related: related.collect(),
            ..Explanation::new(
                SourceCheckCode::CircularDefinition,
                message,
                Support::Fix(fix.to_owned()),
            )
        };
        let flaw = self.explain_with(SourceCheckError::Unsupported, explanation);
        self.failure(flaw.at(first.name.span_id), bindings[circle[0]].span)
    }
}

/// How many edits turn `name` into `other`, a swap of neighbors being one, or None when that is
/// more than a third of the name.
fn near_distance(name: &str, other: &str) -> Option<usize> {
    let name: Vec<char> = name.chars().collect();
    let other: Vec<char> = other.chars().collect();
    let limit = (name.len() / 3).max(1);
    if name.len() < 2 || name.len().abs_diff(other.len()) > limit {
        return None;
    }
    let mut before: Vec<usize> = Vec::new();
    let mut above: Vec<usize> = (0..=other.len()).collect();
    for (i, a) in name.iter().enumerate() {
        let mut row = vec![i + 1];
        for (j, b) in other.iter().enumerate() {
            let replaced = above[j] + usize::from(a != b);
            let mut best = replaced.min(above[j + 1] + 1).min(row[j] + 1);
            if i > 0 && j > 0 && *a == other[j - 1] && name[i - 1] == *b {
                best = best.min(before[j - 1] + 1);
            }
            row.push(best);
        }
        before = std::mem::replace(&mut above, row);
    }
    let distance = above[other.len()];
    (distance > 0 && distance <= limit).then_some(distance)
}
