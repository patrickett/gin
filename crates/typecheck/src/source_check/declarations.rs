//! The functions and methods a module declares: each signature, its markers (`#entry`,
//! `#infix`), and the methods a type writes or takes from the traits it provides.
use super::*;
use diagnostics::{CODE_SUFFIX, DiagnosticResult, FunctionDeclaration};

impl<'a> Checker<'a> {
    pub(super) fn function_declarations(
        &mut self,
    ) -> DiagnosticResult<Vec<FunctionDeclaration<'a>>> {
        let mut bindings = Vec::new();
        self.module.schema_cursor = 0;
        let files = self.files;
        for file in files {
            let mut pending = None;
            self.unchecked_pending = None;
            for item in &file.items {
                self.function_declaration(item, &mut bindings, &mut pending)
                    .map_err(|error| self.failure(error, item.span_id))?;
            }
            // A marker marks a function of its own file: one with nothing after it is refused.
            if let Some(marker) = pending.or(self.unchecked_pending.take()) {
                return Err(self.failure(SourceCheckError::Malformed, marker));
            }
        }
        self.require_terminals()?;
        Ok(bindings)
    }

    /// The operator a method's `#infix('op')` names. The method must be a receiver method
    /// taking exactly one operand, and the operator one of the binary operators a type may define.
    pub(super) fn infix_operator(
        &mut self,
        method: &'a Binding,
        parent: SpanId,
    ) -> Result<Option<InfixOperator>> {
        let mut operator = None;
        for attribute in &method.attributes {
            let FieldAttribute::Infix {
                hash,
                keyword,
                open,
                operator: written,
                close,
            } = attribute.value
            else {
                // `#private` hides the method from importers; it names no operator.
                if let FieldAttribute::Private {
                    hash,
                    private_keyword,
                } = attribute.value
                {
                    self.child(parent, attribute.span_id)?;
                    self.child(attribute.span_id, hash)?;
                    self.child(attribute.span_id, private_keyword)?;
                    self.token(hash, "#")?;
                    self.token(private_keyword, "private")?;
                    continue;
                }
                // `#inline` is a hint the checker has nothing to say about.
                if let FieldAttribute::Inline { hash, keyword } = attribute.value {
                    self.child(parent, attribute.span_id)?;
                    self.child(attribute.span_id, hash)?;
                    self.child(attribute.span_id, keyword)?;
                    self.token(hash, "#")?;
                    self.token(keyword, "inline")?;
                    continue;
                }
                if let FieldAttribute::Unchecked { hash, keyword } = attribute.value {
                    self.child(parent, attribute.span_id)?;
                    self.child(attribute.span_id, hash)?;
                    self.child(attribute.span_id, keyword)?;
                    self.token(hash, "#")?;
                    self.token(keyword, "unchecked")?;
                    continue;
                }
                return Err(SourceCheckError::Unsupported);
            };
            self.child(parent, attribute.span_id)?;
            for (part, text) in [(hash, "#"), (keyword, "infix"), (open, "("), (close, ")")] {
                self.child(attribute.span_id, part)?;
                self.token(part, text)?;
            }
            self.child(attribute.span_id, written)?;
            let spelled = self.span(written)?;
            let found = spelled
                .strip_prefix('\'')
                .and_then(|text| text.strip_suffix('\''))
                .and_then(|text| {
                    InfixOperator::ALL
                        .into_iter()
                        .find(|op| op.symbol() == text)
                });
            let Some(found) = found else {
                let detail = format!(
                    "`#infix({spelled})` is not supported on `{}`: use one of {}",
                    method.name.value,
                    InfixOperator::ALL
                        .map(|op| format!("'{}'", op.symbol()))
                        .join(", ")
                );
                return Err(self.explain(SourceCheckError::InfixOperator, detail));
            };
            if operator.replace(found).is_some() {
                return Err(SourceCheckError::Duplicate);
            }
        }
        if operator.is_some() {
            let parameters = method
                .parameters
                .as_ref()
                .map_or(&[][..], |parameters| &parameters.value[..]);
            if parameters
                .first()
                .map(|first| first.value.name.value.as_str())
                != Some("self")
            {
                let detail = format!(
                    "`#infix` method `{}` must take `self` first",
                    method.name.value
                );
                return Err(self.explain(SourceCheckError::MethodReceiver, detail));
            }
            if parameters.len() != 2 {
                let detail = format!(
                    "`#infix` method `{}` must take `self` and exactly one operand",
                    method.name.value
                );
                return Err(self.explain(SourceCheckError::InfixOperator, detail));
            }
        }
        Ok(operator)
    }

    /// A linear domain must define a terminal exit: a method that takes `self` and does
    /// not hand back a value of the domain. Without one a value could never be ended.
    fn require_terminals(&mut self) -> DiagnosticResult<()> {
        for schema in 0..self.module.schemas.len() {
            let declaration = self.module.schemas[schema];
            // Only a linear domain needs a way to be ended.
            if !matches!(declaration.body.value, TypeBody::Domain(_))
                || self.module.schema_capability[schema] == Capability::Unrestricted
            {
                continue;
            }
            let name = declaration.name.value.as_str();
            let terminal = self.module.schema_domain_has[schema].is_some_and(|has| {
                let TypeBody::Has(members) = &has.body.value else {
                    return false;
                };
                // The type's own methods and those its provided traits add.
                let mut methods: Vec<&Binding> = Vec::new();
                for member in members {
                    match &member.value {
                        TypeMember::Binding(method) => methods.push(method),
                        TypeMember::Provision(provided) => {
                            for (declaration, _) in &self.module.traits {
                                if declaration.name.value != provided.value {
                                    continue;
                                }
                                if let TypeBody::Has(trait_members) = &declaration.body.value {
                                    methods.extend(trait_members.iter().filter_map(|m| {
                                        match &m.value {
                                            TypeMember::Binding(method) => Some(&**method),
                                            _ => None,
                                        }
                                    }));
                                }
                            }
                        }
                        TypeMember::ProvisionApplied(_) | TypeMember::Error => {}
                    }
                }
                methods.into_iter().any(|method| {
                    let takes_self = method
                        .parameters
                        .as_ref()
                        .and_then(|parameters| parameters.value.first())
                        // A receiver that only borrows cannot end the value.
                        .is_some_and(|first| {
                            first.value.name.value == "self"
                                && first.value.convention.as_ref().is_none_or(|convention| {
                                    !matches!(
                                        convention.value.keyword.value,
                                        Convention::Ref | Convention::Mut
                                    )
                                })
                        });
                    let returns_domain = method.annotation.as_ref().is_some_and(|annotation| {
                        matches!(&annotation.value, Annotation::Expression(expression)
                            if matches!(&expression.value, Expr::Name(result) if result == name))
                    });
                    takes_self && !returns_domain
                })
            });
            self.charge(name.len() + 1)?;
            if !terminal {
                let detail = format!(
                    "`{name}` is linear, so it needs a method that takes `self` and ends it"
                );
                let error = self.explain(SourceCheckError::MissingTerminal, detail);
                return Err(self.failure(error, declaration.name.span_id));
            }
        }
        Ok(())
    }

    /// `#entry` must be followed directly by the function it marks, once per module.
    fn mark_entry(
        &mut self,
        item: &'a Spanned<Item>,
        bindings: &[FunctionDeclaration<'a>],
        pending: &mut Option<SpanId>,
    ) -> Result<()> {
        match &item.value {
            Item::Entry => {
                if pending.replace(item.span_id).is_some() {
                    return Err(SourceCheckError::Duplicate);
                }
            }
            Item::Unchecked => {}
            Item::Binding(_) if pending.take().is_some() => {
                if self.module.entry.replace(bindings.len() - 1).is_some() {
                    return Err(SourceCheckError::Duplicate);
                }
            }
            _ if pending.is_some() => return Err(SourceCheckError::Malformed),
            _ => {}
        }
        Ok(())
    }

    /// The system calls the entry, not Gin: it takes numbers, in the registers the system
    /// passes them in, and returns an exit status.
    pub(super) fn entry_contract(
        &mut self,
        bindings: &[FunctionDeclaration<'a>],
    ) -> DiagnosticResult<()> {
        let Some(entry) = self.module.entry else {
            return Ok(());
        };
        let span = bindings[entry].span;
        let function = self
            .function_interface(entry)
            .map_err(|e| self.failure(e, span))?;
        let signature = &function.signature;
        let status = I256::from(u8::MAX);
        let exit_status = match signature.result {
            SourceType::Integer { lower, upper } => lower >= I256::ZERO && upper <= status,
            _ => false,
        };
        let numbers = signature
            .parameters
            .iter()
            .zip(&function.passing)
            .all(|(ty, passing)| matches!(ty, SourceType::Integer { .. }) && !passing.borrows());
        if signature.type_parameters.is_empty() && numbers && exit_status {
            return Ok(());
        }
        let detail = format!(
            "the system starts the program at `{}`, so it takes numbers and returns an exit status within `0 to 255`",
            signature.name
        );
        let error = self.explain(SourceCheckError::Type, detail);
        Err(self.failure(error, span))
    }

    fn function_declaration(
        &mut self,
        item: &'a Spanned<Item>,
        bindings: &mut Vec<FunctionDeclaration<'a>>,
        pending: &mut Option<SpanId>,
    ) -> Result<()> {
        match &item.value {
            Item::Unchecked => {
                self.token(item.span_id, "#unchecked")?;
                if self.unchecked_pending.replace(item.span_id).is_some() {
                    return Err(SourceCheckError::Duplicate);
                }
            }
            Item::Binding(binding) => {
                let unchecked = self.unchecked_pending.take().is_some();
                if diagnostics::code_binding(binding).is_some() {
                    if !unchecked {
                        self.culprit = Some(binding.name.span_id);
                        let detail = format!(
                            "the bytes of `{}` are run as they are, unproved: write `#unchecked` before it",
                            binding.name.value
                        );
                        return Err(self.explain(SourceCheckError::Malformed, detail));
                    }
                } else if unchecked {
                    if binding.parameters.is_none() {
                        self.culprit = Some(binding.name.span_id);
                        let detail = format!(
                            "`#unchecked` marks a function, and `{}` is not one",
                            binding.name.value
                        );
                        return Err(self.explain(SourceCheckError::Malformed, detail));
                    }
                    self.unchecked_functions.push(binding);
                }
            }
            Item::Entry => {}
            _ if self.unchecked_pending.is_some() => {
                let detail = "`#unchecked` marks the function written directly after it".to_owned();
                return Err(self.explain(SourceCheckError::Malformed, detail));
            }
            _ => {}
        }
        match &item.value {
            Item::Entry | Item::Unchecked | Item::Wrap | Item::Unrestricted | Item::Import(_) => {}
            Item::Type(declaration) => {
                let at = self.module.schema_cursor;
                let schema = self
                    .module
                    .schemas
                    .get(at)
                    .is_some_and(|schema| std::ptr::eq(*schema, &**declaration))
                    .then_some(at);
                if schema.is_some() {
                    self.module.schema_cursor += 1;
                }
                self.method_declarations(item, declaration, schema, bindings)?
            }
            Item::Binding(binding)
                if constants::is_constant(binding)
                    && binding
                        .value
                        .as_ref()
                        .is_some_and(|body| constants::integer_form(&body.expression)) =>
            {
                self.declare_constant(binding, item.span_id)?
            }
            Item::Binding(binding) => {
                self.binding_spans(binding, item.span_id)?;
                self.unique_symbol(&binding.name.value)?;
                self.charge(binding.name.value.len() + 2)?;
                self.module
                    .function_names
                    .push((binding.name.value.clone(), bindings.len()));
                self.module.functions.push(None);
                bindings.push(FunctionDeclaration {
                    binding,
                    span: item.span_id,
                    receiver: None,
                    infix: None,
                    provided: false,
                    trait_result: None,
                    abstract_trait: None,
                    code_part: false,
                });
                // Its code is worked out like a constant: a function of nothing, never called.
                if diagnostics::code_binding(binding).is_some() {
                    self.module.function_names.push((
                        format!("{}{CODE_SUFFIX}", binding.name.value),
                        bindings.len(),
                    ));
                    self.module.functions.push(None);
                    bindings.push(FunctionDeclaration {
                        binding,
                        span: item.span_id,
                        receiver: None,
                        infix: None,
                        provided: false,
                        trait_result: None,
                        abstract_trait: None,
                        code_part: true,
                    });
                }
            }
            _ => return Err(SourceCheckError::Unsupported),
        }
        self.mark_entry(item, bindings, pending)
    }

    /// Each method of a non-generic record or domain becomes the function `Type.name` whose
    /// bare `self` has the receiver type. A provided trait adds its methods the same way,
    /// except those the type writes itself. Only by-value `self` is supported.
    fn method_declarations(
        &mut self,
        item: &'a Spanned<Item>,
        declaration: &'a TypeDeclaration,
        schema: Option<usize>,
        bindings: &mut Vec<FunctionDeclaration<'a>>,
    ) -> Result<()> {
        if self.is_alias(declaration) {
            return Ok(());
        }
        let TypeBody::Has(members) = &declaration.body.value else {
            return Ok(());
        };
        if self
            .module
            .traits
            .iter()
            .any(|(other, _)| std::ptr::eq(*other, declaration))
        {
            // A trait's bodies are checked where a type provides them, but its member
            // headers are validated where it is declared.
            self.child(item.span_id, declaration.body.span_id)?;
            self.fields_of(declaration)?;
            self.trait_closure(declaration)?;
            for member in members {
                let TypeMember::Binding(method) = &member.value else {
                    continue;
                };
                if diagnostics::self_is_misplaced(method) {
                    let detail = format!(
                        "`self` must be the first parameter of `{}`",
                        method.name.value
                    );
                    return Err(self.explain(SourceCheckError::MethodReceiver, detail));
                }
                self.child(item.span_id, member.span_id)?;
                self.binding_spans(method, member.span_id)?;
                self.infix_operator(method, member.span_id)?;
                // A method with no body is the signature a call through a bound reads.
                if method.value.is_none() {
                    let name = format!("{}.{}", declaration.name.value, method.name.value);
                    self.unique_symbol(&name)?;
                    self.charge(name.len() + 2)?;
                    self.module.function_names.push((name, bindings.len()));
                    self.module.functions.push(None);
                    bindings.push(FunctionDeclaration {
                        binding: method,
                        span: member.span_id,
                        receiver: None,
                        infix: None,
                        provided: false,
                        trait_result: None,
                        abstract_trait: Some(declaration),
                        code_part: false,
                    });
                }
            }
            return Ok(());
        }
        // A record is its own schema; a domain's `has` block belongs to the domain.
        let receiver = schema
            .or_else(|| self.paired_schema(&declaration.name.value))
            .ok_or(SourceCheckError::UnknownName)?;
        if self.paired_schema(&declaration.name.value).is_some() {
            // A domain's or union's members are methods only: a domain's single field is
            // hidden and a union has none.
            self.child(item.span_id, declaration.body.span_id)?;
            if !self.fields_of(declaration)?.is_empty() {
                return Err(SourceCheckError::Unsupported);
            }
        }
        // The traits are looked up once, not once per method.
        let provisions = self.expanded_provisions(members)?;
        for member in members {
            if let TypeMember::Binding(method) = &member.value
                && diagnostics::is_method(method)
            {
                let inherited = self.provided_infix(&provisions, method)?;
                if let Some(field) = accessor_field(method) {
                    self.accessors.push((
                        declaration.name.value.clone(),
                        method.name.value.clone(),
                        field,
                    ));
                    if plain_accessor(method) {
                        self.plain_accessors
                            .push((declaration.name.value.clone(), method.name.value.clone()));
                    }
                }
                self.register_method(
                    (item.span_id, member.span_id),
                    (declaration, members, receiver),
                    method,
                    inherited,
                    false,
                    bindings,
                )?;
            }
        }
        for (provided, _) in provisions {
            let name = provided.name.value.as_str();
            let (_, trait_span) = self.trait_named(name)?;
            let TypeBody::Has(trait_members) = &provided.body.value else {
                return Err(SourceCheckError::Malformed);
            };
            for trait_member in trait_members {
                let TypeMember::Binding(method) = &trait_member.value else {
                    continue;
                };
                self.charge_product(members.len(), method.name.value.len() + 1)?;
                let own_method = members.iter().find_map(|own| match &own.value {
                    TypeMember::Binding(other)
                        if diagnostics::is_method(other)
                            && other.name.value == method.name.value =>
                    {
                        Some(&**other)
                    }
                    _ => None,
                });
                if let Some(own_method) = own_method {
                    // A trait's claims are assumed at every call through it, so a provider must
                    // promise exactly them (it then proves them in its own body). One that writes
                    // no result takes a result list with no claims from the trait.
                    let inherits = !method.alternatives.is_empty()
                        && sums::writes_no_result(own_method)
                        && !sums::contracted(method);
                    if !inherits && self.contract_text(method) != self.contract_text(own_method) {
                        if !method.alternatives.is_empty() && sums::writes_no_result(own_method) {
                            let detail = format!(
                                "`{}.{}` has `where` claims in its trait's result: write the result and its claims",
                                declaration.name.value, method.name.value
                            );
                            return Err(self.explain(SourceCheckError::Type, detail));
                        }
                        let detail = format!(
                            "`{}.{}` must promise the same `where` claims as `{}` declares",
                            declaration.name.value, method.name.value, name
                        );
                        return Err(self.explain(SourceCheckError::Type, detail));
                    }
                    continue;
                }
                if method.value.is_none() {
                    // A required method the type has not written.
                    let detail = format!(
                        "`{}` must write `{}`, which `{}` declares without a body",
                        declaration.name.value, method.name.value, name
                    );
                    return Err(self.explain(SourceCheckError::MissingBody, detail));
                }
                self.register_method(
                    (trait_span, trait_member.span_id),
                    (declaration, members, receiver),
                    method,
                    (None, None),
                    true,
                    bindings,
                )?;
                self.module
                    .provided_from
                    .push((bindings.len() - 1, name.to_owned()));
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)] // one declaration, threaded explicitly
    fn register_method(
        &mut self,
        (parent, member_span): (SpanId, SpanId),
        (declaration, members, receiver): (&'a TypeDeclaration, &'a [Spanned<TypeMember>], usize),
        method: &'a Binding,
        inherited: (Option<InfixOperator>, Option<&'a Expression>),
        provided: bool,
        bindings: &mut Vec<FunctionDeclaration<'a>>,
    ) -> Result<()> {
        // A generic type's methods are generic over its parameters when they take `self`, which
        // is where the arguments are read from; the others write their own type parameters
        // (`reclaim_storage(x, storage Allocation(x), ...)`), which are the method's alone.
        if diagnostics::self_is_misplaced(method) {
            let detail = format!(
                "`self` must be the first parameter of `{}`",
                method.name.value
            );
            return Err(self.explain(SourceCheckError::MethodReceiver, detail));
        }
        self.child(parent, member_span)?;
        self.binding_spans(method, member_span)?;
        // Fields and methods share one member namespace.
        self.charge_product(members.len(), method.name.value.len() + 1)?;
        let clash = members.iter().any(|other| {
            matches!(&other.value, TypeMember::Binding(field)
                if !diagnostics::is_method(field) && field.name.value == method.name.value)
        });
        if clash {
            return Err(SourceCheckError::Duplicate);
        }
        let (inherited, trait_result) = inherited;
        let name = format!("{}.{}", declaration.name.value, method.name.value);
        self.unique_symbol(&name)?;
        self.charge(name.len() + 2)?;
        let infix = match self.infix_operator(method, member_span)? {
            Some(operator) => Some(operator),
            None => inherited,
        };
        if let Some(operator) = infix {
            self.charge(self.module.infix_decls.len() + 1)?;
            let duplicate = bindings
                .iter()
                .any(|other| other.receiver == Some(receiver) && other.infix == Some(operator));
            if duplicate {
                return Err(SourceCheckError::Duplicate);
            }
            self.module.infix_decls.push((operator, bindings.len()));
        }
        if !provided && self.module.schema_capability[receiver] == Capability::Unrestricted {
            self.note_redundant_terminal(declaration, method, member_span);
        }
        self.module.function_names.push((name, bindings.len()));
        self.module.functions.push(None);
        bindings.push(FunctionDeclaration {
            binding: method,
            span: member_span,
            receiver: Some(receiver),
            infix,
            provided,
            trait_result,
            abstract_trait: None,
            code_part: false,
        });
        Ok(())
    }

    pub(super) fn unique_symbol(&mut self, name: &str) -> Result<()> {
        if self.declared_name(name)? {
            return Err(SourceCheckError::Duplicate);
        }
        Ok(())
    }

    /// A method that takes only `self` and does nothing but `return` ends a value that an
    /// `#unrestricted` type may simply discard, so it is redundant.
    fn note_redundant_terminal(
        &mut self,
        declaration: &'a TypeDeclaration,
        method: &'a Binding,
        member_span: SpanId,
    ) {
        let takes_only_self = method
            .parameters
            .as_ref()
            .is_some_and(|parameters| parameters.value.len() == 1)
            && diagnostics::is_method(method)
            && !diagnostics::self_is_misplaced(method);
        let empty = method.annotation.is_none()
            && matches!(
                method.value.as_ref().map(|value| &value.expression.value),
                Some(Expr::Block(block))
                    if matches!(&block.statements[..], [statement]
                        if matches!(&statement.value, Statement::Return(ret) if ret.value.is_none()))
            );
        if takes_only_self && empty {
            let detail = format!(
                "`{}` does nothing: `{}` is `#unrestricted`, so its values may be discarded without it",
                method.name.value, declaration.name.value
            );
            self.note(SourceCheckNoteKind::RedundantTerminal, member_span, detail);
        }
    }

    /// A function whose last line is `return value` returns the value without the keyword.
    /// The note is on the keyword alone, so an editor can offer to delete just that.
    pub(super) fn note_redundant_return(&mut self, binding: &'a Binding) {
        if binding.parameters.is_none() {
            return;
        }
        let Some(Expr::Block(block)) = binding.value.as_ref().map(|value| &value.expression.value)
        else {
            return;
        };
        let Some(last) = block.statements.last() else {
            return;
        };
        let Statement::Return(ret) = &last.value else {
            return;
        };
        // A `#todo` hole stays `return #todo`: it is a placeholder for a body, not a value.
        let Some(value) = &ret.value else {
            return;
        };
        if matches!(value.value, Expr::Hole)
            || !self
                .text_of(last.span_id)
                .is_some_and(|text| text.starts_with("return"))
        {
            return;
        }
        let start = self.span_of(last.span_id).start();
        let keyword = Span::new(start, start + "return".len());
        let detail = format!(
            "`return` is redundant: the last line of `{}` is already its result",
            binding.name.value
        );
        self.note_located(
            SourceCheckNoteKind::RedundantReturn,
            Some((keyword, last.span_id.file() as usize)),
            detail,
            Vec::new(),
        );
    }

    /// The written `where` claims of a function and of each result variant, spacing collapsed.
    fn contract_text(&self, binding: &Binding) -> Vec<String> {
        let text = |contract: Option<&Spanned<Contract>>| {
            contract
                .and_then(|contract| self.text_of(contract.span_id))
                .map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "))
                .unwrap_or_default()
        };
        std::iter::once(text(binding.contract.as_ref()))
            .chain(
                binding
                    .alternatives
                    .iter()
                    .map(|alt| text(alt.value.contract.as_ref())),
            )
            .collect()
    }
}

/// Whether the first written parameter of `method` is the bare receiver `self`.
pub(super) fn takes_self(method: &Binding) -> bool {
    method
        .parameters
        .as_ref()
        .and_then(|parameters| parameters.value.first())
        .is_some_and(|first| {
            first.value.name.value == "self" && receiver_annotation(&first.value.annotation)
        })
}

/// A receiver writes no type: bare `self`, or `self and claim` (refinements with no base).
pub(super) fn receiver_annotation(annotation: &Option<Spanned<Annotation>>) -> bool {
    match annotation {
        None => true,
        Some(annotation) => matches!(&annotation.value, Annotation::Refined { base: None, .. }),
    }
}

/// The field an inline nullary accessor returns: `name(self ...) T: return self.field`, where the
/// returned value may also pass through `.as_num` and `as T`, which change the type of the
/// number and never its value. Anything else is not an accessor a claim may unfold.
pub(super) fn accessor_field(method: &Binding) -> Option<String> {
    let parameters = method.parameters.as_ref()?;
    if parameters.value.len() != 1 || parameters.value[0].value.name.value != "self" {
        return None;
    }
    let Expr::Block(block) = &method.value.as_ref()?.expression.value else {
        return None;
    };
    let [statement] = block.statements.as_slice() else {
        return None;
    };
    let Statement::Return(returned) = &statement.value else {
        return None;
    };
    let mut current = returned.value.as_ref()?;
    loop {
        match &current.value {
            Expr::Cast { value, .. } => current = value,
            Expr::Group(inner) => current = inner,
            Expr::Member { base, name } if name.value == "as_num" => current = base,
            Expr::Member { .. } => {
                // `self.field`, or `self.field.member...` through fields and accessors.
                let mut path = Vec::new();
                let mut part = current;
                loop {
                    match &part.value {
                        Expr::Member { base, name } => {
                            path.push(name.value.as_str());
                            part = base;
                        }
                        Expr::Name(root) if root == "self" => break,
                        _ => return None,
                    }
                }
                path.reverse();
                return Some(path.join("."));
            }
            _ => return None,
        }
    }
}

/// An accessor whose body is exactly `return self.field`: reading it is reading the field, with
/// the field's own type.
pub(super) fn plain_accessor(method: &Binding) -> bool {
    let Some(Expr::Block(block)) = method.value.as_ref().map(|value| &value.expression.value)
    else {
        return false;
    };
    let [statement] = block.statements.as_slice() else {
        return false;
    };
    let Statement::Return(returned) = &statement.value else {
        return false;
    };
    // `self.field`, or a chain of members from `self` (`self.bytes.length`): a pure read of the
    // receiver. Each hop is a field or another such accessor, resolved when it is read; a hop
    // that is not (a method that computes) makes the read an ordinary call again.
    let mut part = returned.value.as_ref().map(|value| &value.value);
    let mut hops = 0;
    while let Some(Expr::Member { base, .. }) = part {
        hops += 1;
        if let Expr::Name(root) = &base.value {
            // A chain longer than one hop must be a bare read: a method that promises something
            // about its result (`where`) computes it, however it is spelled.
            return root == "self"
                && (hops == 1 || (method.contract.is_none() && method.alternatives.is_empty()));
        }
        part = Some(&base.value);
    }
    false
}
