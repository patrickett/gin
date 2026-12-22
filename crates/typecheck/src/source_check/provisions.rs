//! What a type's `has` line provides: the traits it composes, each once, and what a provided
//! trait attaches to a method the type writes itself.
use super::*;

impl<'a> Checker<'a> {
    /// The transitive traits a declaration composes, once each. Exit markers distinguish a
    /// diamond from a cycle; every visit is budgeted and the stack is bounded by source size.
    pub(super) fn trait_closure(
        &mut self,
        root: &'a TypeDeclaration,
    ) -> Result<Vec<&'a TypeDeclaration>> {
        let mut pending = vec![(root, false)];
        let mut active: Vec<&'a TypeDeclaration> = Vec::new();
        let mut complete: Vec<&'a TypeDeclaration> = Vec::new();
        let mut traits = Vec::new();
        while let Some((current, exiting)) = pending.pop() {
            self.charge(active.len() + complete.len() + 1)?;
            if exiting {
                assert!(std::ptr::eq(active.pop().expect("active trait"), current));
                complete.push(current);
                continue;
            }
            if active.iter().any(|other| std::ptr::eq(*other, current)) {
                let detail = format!(
                    "cyclic trait composition involving `{}`",
                    current.name.value
                );
                return Err(self.explain(SourceCheckError::Type, detail));
            }
            if complete.iter().any(|other| std::ptr::eq(*other, current)) {
                continue;
            }
            traits.push(current);
            active.push(current);
            pending.push((current, true));
            let TypeBody::Has(members) = &current.body.value else {
                return Err(SourceCheckError::Malformed);
            };
            self.charge(members.len())?;
            for member in members.iter().rev() {
                let Some((name, span, arguments)) = Self::provision_parts(member) else {
                    continue;
                };
                self.token(span, name)?;
                let component = self.trait_named(name)?.0;
                if !arguments.is_empty()
                    || component
                        .parameters
                        .as_ref()
                        .is_some_and(|p| !p.value.is_empty())
                {
                    let detail = format!(
                        "trait composition requires a parameterless trait, but found `{name}`"
                    );
                    return Err(self.explain(SourceCheckError::Unsupported, detail));
                }
                pending.push((component, false));
            }
        }
        Ok(traits)
    }

    /// Expand a provider's written traits, preserving arguments on direct provisions.
    pub(super) fn expanded_provisions(
        &mut self,
        members: &'a [Spanned<TypeMember>],
    ) -> Result<Vec<(&'a TypeDeclaration, &'a [Spanned<Argument>])>> {
        let mut provisions: Vec<(&'a TypeDeclaration, &'a [Spanned<Argument>])> = Vec::new();
        for member in members {
            let Some((name, span, arguments)) = Self::provision_parts(member) else {
                continue;
            };
            self.token(span, name)?;
            if let TypeMember::ProvisionApplied(applied) = &member.value {
                self.child(member.span_id, applied.span_id)?;
            }
            let root = self.trait_named(name)?.0;
            if root.parameters.as_ref().map_or(0, |p| p.value.len()) != arguments.len() {
                return Err(SourceCheckError::Type);
            }
            for provided in self.trait_closure(root)? {
                self.charge(provisions.len() + 1)?;
                if provisions
                    .iter()
                    .any(|(other, _)| std::ptr::eq(*other, provided))
                {
                    if !arguments.is_empty() && std::ptr::eq(provided, root) {
                        return Err(SourceCheckError::Duplicate);
                    }
                    continue;
                }
                let applied = if std::ptr::eq(provided, root) {
                    arguments
                } else {
                    &[]
                };
                provisions.push((provided, applied));
            }
        }
        Ok(provisions)
    }

    pub(super) fn trait_named(&mut self, name: &str) -> Result<(&'a TypeDeclaration, SpanId)> {
        self.charge_product(self.module.traits.len(), name.len() + 1)?;
        self.module
            .traits
            .iter()
            .find(|(declaration, _)| declaration.name.value == name)
            .copied()
            .ok_or(SourceCheckError::UnknownName)
    }

    /// The operator a provided trait attaches to a method the type writes itself, so an
    /// override keeps the trait's `#infix`.
    /// The trait a provision names and the arguments it applies it to: `Numeric`, or
    /// `Add(MemorySizeResult)`.
    pub(super) fn provision_parts(
        member: &'a Spanned<TypeMember>,
    ) -> Option<(&'a str, SpanId, &'a [Spanned<Argument>])> {
        match &member.value {
            TypeMember::Provision(name) => Some((name.value.as_str(), name.span_id, &[])),
            TypeMember::ProvisionApplied(expression) => {
                let Expr::Call { callee, arguments } = &expression.value else {
                    return None;
                };
                let Expr::Name(name) = &callee.value else {
                    return None;
                };
                Some((name.as_str(), callee.span_id, arguments.value.as_slice()))
            }
            _ => None,
        }
    }

    /// What a provided trait attaches to a method the type writes itself: its operator, and the
    /// results it may have (`trait_results.rs`).
    pub(super) fn provided_infix(
        &mut self,
        provisions: &[(&'a TypeDeclaration, &'a [Spanned<Argument>])],
        method: &'a Binding,
    ) -> Result<(Option<InfixOperator>, Vec<TraitResult<'a>>)> {
        let (mut operator, mut results) = (None, Vec::new());
        for &(provided, arguments) in provisions {
            let TypeBody::Has(trait_members) = &provided.body.value else {
                continue;
            };
            for trait_member in trait_members {
                let TypeMember::Binding(candidate) = &trait_member.value else {
                    continue;
                };
                if candidate.name.value != method.name.value {
                    continue;
                }
                if operator.is_none() {
                    operator = self.infix_operator(candidate, trait_member.span_id)?;
                }
                if let Some(result) = self.trait_result_argument(provided, candidate, arguments)? {
                    self.charge(1)?;
                    results.push(result);
                }
            }
        }
        Ok((operator, results))
    }
}
