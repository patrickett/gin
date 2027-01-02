//! Acyclic nominal type applications and a flat ledger of fully initialized values.
//!
//! A root owns its existing child IDs, not freshly synthesized child obligations.
//! Binding availability records moves independently of the ledger's live frontier:
//! an alias activates the same root, but never makes the old binding available again.
use super::*;
use calls::CallSite;

#[derive(Debug, Clone)]
pub(super) struct Instance {
    pub(super) head: CheckedSourceInstanceHead,
    pub(super) arguments: Vec<SourceType>,
}

impl Instance {
    pub(super) fn schema(&self) -> usize {
        let CheckedSourceInstanceHead::Nominal { schema } = self.head else {
            unreachable!("nominal type has a nominal instance head")
        };
        schema as usize
    }
}

/// Directive lines seen since the last declaration, awaiting the type they mark.
#[derive(Default)]
struct Markers {
    wrap: Option<SpanId>,
    unrestricted: Option<SpanId>,
}

#[derive(Clone)]
pub(super) struct Owner {
    /// Whether it must still be ended, whether all it held went elsewhere (an array has no
    /// ending of its own until every slot moved), and which slots did.
    pub(super) owed: obligation::Obligation,
    /// Unrestricted values carry no obligation: they are never live and never move.
    pub(super) unrestricted: bool,
    /// How the value was passed in. A `ref` or `mut` borrow leaves responsibility with
    /// its owner, so this owner is never live and cannot be moved, ended or returned.
    pub(super) passing: calls::Passing,
    pub(super) children: Vec<Value>,
    /// Sorted original array slots parallel to children; records remain dense.
    pub(super) slots: Vec<u32>,
    /// The active nominal type is shared by all aliases of this owner.
    pub(super) active: Option<SourceType>,
    /// Empty records and uninspected records must remain distinguishable.
    pub(super) materialized: bool,
    /// Put into a place someone else holds exclusively, which now owes its ending.
    pub(super) stored: bool,
    /// Loans taken on this owner by handles (`loans.rs`). Cloned with the owner, so branch
    /// and loop snapshots carry them.
    pub(super) lent: Vec<loans::Loan>,
    /// A value with nothing to end, which may be dropped but is still moved and not copied: a
    /// borrowing record that owns nothing, or an array of elements that are free to drop.
    pub(super) droppable: bool,
    /// For an array of run-time length: the identity of the number it is as long as.
    pub(super) extent: Option<u32>,
    /// An array of run-time length that is memory its owner has to itself: what a field that owns
    /// its memory holds, or what a cast or a cut made of that (`owned_memory.rs`).
    pub(super) memory: bool,
    /// The address such memory starts at, once it was asked for: asked again, it is the same.
    pub(super) start: Option<Value>,
    /// The claims of the variants a call's result may be (`where` after each written variant), with
    /// the call's argument values: assumed when the variant is the one in play (`apply_claims`),
    /// not at the call, so that an arm that cannot be taken is not checked under them.
    pub(super) claims: Vec<(SourceType, Vec<contracts::Constraint>, Vec<Value>)>,
}

/// An owner, shared between the worlds the checker keeps and copied when one of them writes to it:
/// a branch or a loop pass keeps the whole list of owners, and writes few of them.
#[derive(Clone)]
pub(super) struct SharedOwner(std::rc::Rc<Owner>);

impl SharedOwner {
    /// Whether nothing has written to either since one was kept from the other.
    pub(super) fn is(&self, other: &Self) -> bool {
        std::rc::Rc::ptr_eq(&self.0, &other.0)
    }
}

impl From<Owner> for SharedOwner {
    fn from(owner: Owner) -> Self {
        Self(std::rc::Rc::new(owner))
    }
}

impl std::ops::Deref for SharedOwner {
    type Target = Owner;

    fn deref(&self) -> &Owner {
        &self.0
    }
}

impl std::ops::DerefMut for SharedOwner {
    fn deref_mut(&mut self) -> &mut Owner {
        std::rc::Rc::make_mut(&mut self.0)
    }
}

/// What a `when` takes apart.
#[derive(Debug, Clone, Copy)]
pub(super) struct Subject<'a> {
    pub value: Value,
    /// The local it was read from, which an arm that names a bare type narrows.
    pub local: Option<&'a str>,
}

pub(super) enum EvalTask<'a> {
    Expression(&'a Expression, Option<SourceType>, bool),
    Sequence(usize, Option<SourceType>),
    LoopNext(Box<loops::Frame<'a>>),
    LoopEnd(Box<loops::Iteration<'a>>),
    /// Drop the value of the expression statement at this span.
    Discard(SpanId, SpanId),
    Local(&'a Binding),
    Bind(&'a Binding, Option<SourceType>),
    /// `(name in Domain: value)`: the value, viewed in the domain; the name is not kept.
    BindView(&'a Binding, Option<SourceType>),
    /// The pattern, and the local taken apart when the value is one.
    Destructure(&'a Spanned<DestructurePattern>, Option<&'a str>),
    /// `range is lower to upper`: bind the two ends of the range.
    RangeEnds(&'a DestructureStatement),
    Scope(state::Names<'a>, Vec<&'a str>),
    Arm(&'a MatchArm, Subject<'a>, Option<SourceType>),
    /// A detached check of an arm no world selects: the arm, the variant its pattern names, the
    /// declared result, and the real subject, whose claims for that variant hold in
    /// the hypothetical world.
    ValidateArm(
        &'a MatchArm,
        SpanId,
        SourceType,
        Option<SourceType>,
        Subject<'a>,
    ),
    ValidateIntegerArm(&'a MatchArm, SpanId, Value, I256, Option<SourceType>),
    ValidationEnd(
        super::sums::ValidationState<'a>,
        SpanId,
        Option<SourceType>,
        usize,
    ),
    /// `for i in start to end do body`: both bounds are evaluated; check the body once.
    RangeLoop(Box<loops::RangeFrame<'a>>),
    /// `place :: value`: work out the place's declared type, then evaluate the value to it.
    AssignStart(&'a AssignStatement),
    /// The value of an assignment is ready; fit it to the place's type and store it there.
    Assign(&'a AssignStatement, SourceType),
    /// Lend a local to a `ref` (shared) or `mut` (exclusive) parameter without moving it.
    Borrow(&'a Expression, bool),
    /// The handle given to a `ref` (false) or `mut` (true) field of a borrowing record.
    Handle(&'a Expression, Option<SourceType>, bool),
    /// A value given where a `ref` (false) or `mut` (true) result or binding is declared.
    Lend(&'a Expression, Option<SourceType>, bool),
    /// A value lent where a `ref` (false) or `mut` (true) borrow is declared that is not a place
    /// has been evaluated: it must have been a call whose result is a borrow.
    LentCall(&'a Expression, bool),
    /// An array compared where it lives, not taken from there.
    Look(&'a Expression),
    /// `when c then <block ending in return>` at the start of a function's body: the statement,
    /// its span, the declared result, the length `pending` had when the body began, and whether
    /// which comparison of the condition is next and whether its operands are evaluated.
    Guard(
        &'a WhenStatement,
        SpanId,
        Option<SourceType>,
        usize,
        guards::GuardStage,
    ),
    /// `when c then ...` whose branches fall through: the statement, its span, which comparison of
    /// the condition is next and whether its operands are evaluated.
    Join(&'a WhenStatement, SpanId, guards::GuardStage),
    /// The bounds of the domain after `is in`, pushed lower then upper.
    DomainBounds(&'a Expression),
    /// `when subject is Pattern then ... return`: the statement, its span, the declared result,
    /// the length `pending` had when the function's block began, and whether the subject is
    /// evaluated.
    CaseGuard(&'a WhenIsStatement, SpanId, Option<SourceType>, usize, bool),
    /// The arm of a one-armed case that falls through has run: the subject, narrowed to the member
    /// inside the arm, is what it was before.
    Unnarrow(&'a str, Value),
    /// The then-block has run; the else-block is next.
    JoinThen(Box<joins::JoinFrame<'a>>),
    /// The else-block has run; the two ends are joined.
    JoinElse(Box<joins::JoinFrame<'a>>),
    /// A `return` inside a loop body has computed its value: the path ends here.
    Returned,
    /// The statement runs next: each local holding a loan that neither it nor anything after it
    /// reads ends first (`liveness.rs`).
    Retire(&'a Spanned<Statement>),
    /// A block inside an expression has run: each local holding a loan that nothing after it
    /// reads ends.
    RetireAfter(&'a Block),
    Unit,
    /// Whether the sums evaluated next are related to their operands (see `Leaf::operands`).
    Relate(bool),
    /// Arm `index` of a condition chain, with the earlier conditions assumed false.
    Chain(&'a Expression, usize, Option<SourceType>),
    /// A compound condition, a term at a time.
    Cond(Box<chains::CondFrame<'a>>),
    /// The arms a member can take, the first whose guard holds being the one that runs.
    Candidates(Vec<&'a MatchArm>, Subject<'a>, Option<SourceType>),
}

impl<'a> Checker<'a> {
    pub(super) fn collect(&mut self) -> diagnostics::DiagnosticResult<()> {
        let files = self.files;
        for file in files {
            let mut pending = Markers::default();
            for item in &file.items {
                self.collect_item(item, &mut pending)
                    .map_err(|error| self.failure(error, item.span_id))?;
            }
            if let Some(marker) = pending.wrap {
                let flaw = self.wrap_misplaced();
                return Err(self.failure(flaw, marker));
            }
            if let Some(marker) = pending.unrestricted {
                let flaw = self.unrestricted_misplaced();
                return Err(self.failure(flaw, marker));
            }
        }
        Ok(())
    }

    /// `#wrap` must be followed directly by the integer domain it marks; anything else it
    /// could mark (a record, a sum, a function, nothing) is a `WrapTarget` flaw.
    /// `#unrestricted` must likewise precede a non-generic domain or record, else it is an
    /// `UnrestrictedTarget` flaw. The two markers may appear in either order.
    fn collect_item(&mut self, item: &'a Spanned<Item>, pending: &mut Markers) -> Result<()> {
        let marker = match item.value {
            Item::Wrap => Some(&mut pending.wrap),
            Item::Unrestricted => Some(&mut pending.unrestricted),
            _ => None,
        };
        if let Some(slot) = marker {
            if slot.replace(item.span_id).is_some() {
                let detail = "this attribute is written twice for one type".to_owned();
                let support = explain::Support::Fix("remove one of the two".to_owned());
                return Err(self.explain(
                    SourceCheckError::Duplicate,
                    SourceCheckCode::RepeatedAttribute,
                    detail,
                    support,
                ));
            }
            return Ok(());
        }
        let wrap = pending.wrap.take().is_some();
        let unrestricted = pending.unrestricted.take().is_some();
        let Item::Type(declaration) = &item.value else {
            return if wrap {
                Err(self.wrap_misplaced())
            } else if unrestricted {
                Err(self.unrestricted_misplaced())
            } else {
                Ok(())
            };
        };
        let name = self.name(&declaration.name)?;
        let symbol = self.name_symbol(declaration.name.span_id, name)?;
        let count = self.items_named(symbol)?;
        // A domain or union and the `has` block that gives it methods share one name.
        let members_of = if matches!(declaration.body.value, TypeBody::Has(_)) {
            self.paired_schema(name)
        } else {
            None
        };
        // The domain or union itself may share its name with exactly one `has` block.
        let has_partner = matches!(
            declaration.body.value,
            TypeBody::Domain(_) | TypeBody::Is(_)
        ) && self
            .files
            .iter()
            .flat_map(|file| &file.items)
            .filter(|item| {
                matches!(&item.value, Item::Type(other)
                        if other.name.value == name && matches!(other.body.value, TypeBody::Has(_)))
            })
            .count()
            == 1;
        if self.is_alias(declaration) {
            if count != 1 {
                return Err(self.declared_again(&declaration.name));
            }
            if wrap {
                return Err(self.wrap_misplaced());
            }
            if unrestricted {
                return Err(self.unrestricted_misplaced());
            }
            return self.declare_alias(declaration, item.span_id);
        }
        if count != 1 && !(count == 2 && (members_of.is_some() || has_partner)) {
            return Err(self.declared_again(&declaration.name));
        }
        if let Some(schema) = members_of {
            if wrap || unrestricted {
                return Err(self.unrestricted_misplaced());
            }
            // The `has` block of a generic union or domain names the same parameters.
            let declared = self.module.schemas[schema]
                .parameters
                .as_ref()
                .map(|p| p.value.len());
            if declared != declaration.parameters.as_ref().map(|p| p.value.len()) {
                return Err(self
                    .miswritten(
                        SourceCheckError::Type,
                        SourceCheckCode::WrongTypeArguments,
                        format!("`{name}` and its `has` block take different type parameters"),
                        "write the same parameters after the name in both places",
                    )
                    .at(declaration.name.span_id));
            }
            self.charge(1)?;
            self.module.schema_domain_has[schema] = Some(declaration);
            return Ok(());
        }
        if let TypeBody::Domain(domain) = &declaration.body.value {
            return self.collect_domain(declaration, domain, wrap, unrestricted);
        }
        if wrap {
            return Err(self.wrap_misplaced());
        }
        // The marker applies to records and sums, generic or not. A generic one is
        // unrestricted only for unrestricted arguments, which instantiation enforces.
        if unrestricted && !matches!(declaration.body.value, TypeBody::Has(_) | TypeBody::Is(_)) {
            return Err(self.unrestricted_misplaced());
        }
        if !matches!(declaration.body.value, TypeBody::Has(_) | TypeBody::Is(_)) {
            return Err(Flaw::unexplained(SourceCheckError::Unsupported));
        }
        self.charge(1)?;
        if self.is_trait(declaration) {
            // A trait is a source of members, never a type: no value has it.
            if unrestricted {
                return Err(self.unrestricted_misplaced());
            }
            self.module.traits.push((declaration, item.span_id));
            return Ok(());
        }
        self.module.schemas.push(declaration);
        self.module
            .schema_capability
            .push(Capability::from_marker(unrestricted));
        self.module.schema_wrap.push(false);
        self.module.schema_domain_has.push(None);
        Ok(())
    }

    /// A `has` block containing only methods and trait provisions.
    fn is_trait(&self, declaration: &TypeDeclaration) -> bool {
        let TypeBody::Has(members) = &declaration.body.value else {
            return false;
        };
        let trait_member = |member: &Spanned<TypeMember>| match &member.value {
            TypeMember::Binding(binding) => diagnostics::is_method(binding),
            TypeMember::Provision(_) | TypeMember::ProvisionApplied(_) => true,
            _ => false,
        };
        !members.is_empty() && members.iter().all(trait_member)
    }

    /// Whether the method being checked belongs to a linear domain.
    pub(super) fn receiver_is_domain(&self) -> bool {
        let Some(SourceType::Aggregate { id }) = self.proof.receiver else {
            return false;
        };
        let schema = self.module.instances[id as usize].schema();
        self.module.layouts[schema].schema.kind == AggregateKind::Domain
    }

    /// The schema index of the domain or union called `name`, declared earlier: the type a
    /// `has` block of that name gives methods to.
    pub(super) fn paired_schema(&self, name: &str) -> Option<usize> {
        self.module.schemas.iter().position(|declaration| {
            declaration.name.value == name
                && matches!(
                    declaration.body.value,
                    TypeBody::Domain(_) | TypeBody::Is(_)
                )
        })
    }

    /// `Word is in 0 to 255`: a name for an integer type. Only a plain range with a
    /// written `in` is a domain; refinements and parameters are not supported.
    fn collect_domain(
        &mut self,
        declaration: &'a TypeDeclaration,
        domain: &'a Spanned<TypeDomain>,
        wrap: bool,
        unrestricted: bool,
    ) -> Result<()> {
        // A domain may take type parameters that only tag it (`Count(unit)`): the instances of
        // different arguments are different types of the same range.
        if domain.in_keyword.is_none() {
            {
                let detail = "a range is declared with `is in`".to_owned();
                let support =
                    explain::Support::Fix(format!("write `{} is in ...`", declaration.name.value));
                return Err(self.explain(
                    SourceCheckError::Unsupported,
                    SourceCheckCode::InvalidRange,
                    detail,
                    support,
                ));
            }
        }
        self.charge(1)?;
        // Every named domain is a distinct nominal type of its own, copyable only by
        // `#unrestricted`; `#wrap` decides how an out-of-range value converts into it.
        self.module.schemas.push(declaration);
        self.module
            .schema_capability
            .push(Capability::from_marker(unrestricted));
        self.module.schema_wrap.push(wrap);
        self.module.schema_domain_has.push(None);
        Ok(())
    }

    pub(super) fn validate_layouts(&mut self) -> diagnostics::DiagnosticResult<()> {
        let mut edges = Vec::new();
        for schema in 0..self.module.layouts.len() {
            let count = self.module.layouts[schema].schema.fields.len();
            self.charge(count).map_err(|flaw| self.unplaced(flaw))?;
            let mut dependencies = Vec::new();
            for index in 0..count {
                let ty = self.module.layouts[schema].schema.fields[index].ty;
                self.dependencies(ty, &mut dependencies)
                    .map_err(|flaw| self.unplaced(flaw))?;
            }
            let count = self.module.layouts[schema].schema.variants.len();
            for index in 0..count {
                let ty = self.module.layouts[schema].schema.variants[index];
                self.dependencies(ty, &mut dependencies)
                    .map_err(|flaw| self.unplaced(flaw))?;
            }
            edges.push(dependencies);
        }
        self.check_cycles(&edges)
            .map_err(|flaw| self.unplaced(flaw))?;
        self.validate_sums()
            .map_err(|error| self.failure(error, SpanId::INVALID))
    }

    /// Each record's own claims can hold together: a declaration no value could meet is refused
    /// even when no body builds one.
    pub(super) fn validate_layout_claims(&mut self) -> diagnostics::DiagnosticResult<()> {
        for schema in 0..self.module.schemas.len() {
            self.validate_schema_layout(schema)
                .map_err(|error| self.failure(error, self.module.schemas[schema].body.span_id))?;
        }
        // Types written in the declarations themselves were named before any claim was known.
        for id in 0..self.module.instances.len() {
            self.measures_no_borrow(id)
                .map_err(|flaw| self.unplaced(flaw))?;
        }
        self.claims_known = true;
        self.proof.finish_layout_validation();
        self.replay.finish_layout_validation();
        Ok(())
    }

    fn validate_schema_layout(&mut self, schema: usize) -> Result<()> {
        let scope = self.schema_scope(schema)?;
        self.charge(scope.len())?;
        let arguments = scope.iter().map(|(_, ty)| *ty).collect();
        let ty = self.instance(schema, arguments)?;
        // Declaration contracts are checked even when no body inspects a value.
        // Each schema validates its own immediate fields; no payload expansion
        // or variant selection is needed to validate nested declarations.
        if matches!(ty, SourceType::Aggregate { .. }) {
            let value = self.input_value(ty)?;
            self.materialize_children(value)?;
        }
        Ok(())
    }

    fn check_cycles(&mut self, edges: &[Vec<usize>]) -> Result<()> {
        for root in 0..edges.len() {
            self.charge(edges.len() + 1)?;
            let mut seen = vec![false; edges.len()];
            let mut pending = vec![root];
            while let Some(node) = pending.pop() {
                self.charge(1)?;
                if seen[node] {
                    continue;
                }
                seen[node] = true;
                self.charge(edges[node].len())?;
                for child in &edges[node] {
                    if *child == root {
                        let written = self.module.schemas.get(root);
                        let name = &self.module.layouts[root].schema.name;
                        let detail = format!(
                            "`{name}` holds itself, directly or through other types, so it has no size"
                        );
                        let fix =
                            "hold a number that finds it, such as its place in an array".to_owned();
                        let support = explain::Support::Fix(fix);
                        let flaw = self.explain(
                            SourceCheckError::Type,
                            SourceCheckCode::TypeContainsItself,
                            detail,
                            support,
                        );
                        return Err(match written {
                            Some(declaration) => flaw.at(declaration.name.span_id),
                            None => flaw,
                        });
                    }
                    pending.push(*child);
                }
            }
        }
        Ok(())
    }

    fn dependencies(&mut self, ty: SourceType, output: &mut Vec<usize>) -> Result<()> {
        self.charge(1)?;
        let mut pending = vec![ty];
        while let Some(ty) = pending.pop() {
            self.charge(1)?;
            if let SourceType::Aggregate { id }
            | SourceType::Sum { id }
            | SourceType::Array { id }
            | SourceType::Sequence { id }
            | SourceType::Function { id } = ty
            {
                let instance = &self.module.instances[id as usize];
                let count = instance.arguments.len();
                self.charge(count + 1)?;
                if let CheckedSourceInstanceHead::Nominal { schema } =
                    self.module.instances[id as usize].head
                {
                    output.push(schema as usize);
                    let layout = &self.module.layouts[schema as usize];
                    if layout.schema.kind == AggregateKind::Domain {
                        continue;
                    }
                }
                pending.extend_from_slice(&self.module.instances[id as usize].arguments);
            }
        }
        Ok(())
    }

    /// The types an application of `schema` omitting trailing parameters is given: each
    /// parameter's default, resolved with the parameters before it in scope.
    pub(super) fn parameter_defaults(&mut self, schema: usize) -> Result<Vec<Option<SourceType>>> {
        let Some(parameters) = self.module.schemas[schema].parameters.as_ref() else {
            return Ok(Vec::new());
        };
        if parameters
            .value
            .iter()
            .all(|parameter| parameter.value.default.is_none())
        {
            return Ok(Vec::new());
        }
        let mut defaults = Vec::new();
        let mut scope: Vec<(&'a str, SourceType)> = Vec::new();
        for parameter in &parameters.value {
            defaults.push(match &parameter.value.default {
                Some(default) => Some(self.resolve_type(default, &scope)?),
                None => None,
            });
            scope.push((
                parameter.value.name.value.as_str(),
                SourceType::Generic {
                    index: scope.len() as u32,
                },
            ));
        }
        Ok(defaults)
    }

    /// The bounds of the type parameters of the function being checked, by generic index.
    pub(super) fn checked_type_bounds(&self) -> Vec<Option<String>> {
        if self.proof.bounds.is_empty() {
            return Vec::new();
        }
        // Several bounds on one parameter (the type's, then a method's) are joined by commas.
        (0..self.proof.generics.len())
            .map(|index| {
                let names: Vec<&str> = self
                    .proof
                    .bounds
                    .iter()
                    .filter(|(generic, _)| *generic as usize == index)
                    .filter_map(|(_, bound)| bound_trait_name(bound))
                    .collect();
                (!names.is_empty()).then(|| names.join(","))
            })
            .collect()
    }

    /// Each argument given for a bounded type parameter must provide its trait.
    pub(super) fn check_type_bounds(
        &mut self,
        bounds: &[Option<String>],
        arguments: &[SourceType],
    ) -> Result<()> {
        for (bound, argument) in bounds.iter().zip(arguments) {
            for trait_name in bound.iter().flat_map(|bound| bound.split(',')) {
                if !self.provides(*argument, trait_name)? {
                    let detail = format!("the type given here does not provide `{trait_name}`");
                    return Err(self.explain(
                        SourceCheckError::Type,
                        SourceCheckCode::TraitNotProvided,
                        detail,
                        explain::Support::Fix(format!(
                            "give a type that has `{trait_name}`, or make this one provide it"
                        )),
                    ));
                }
            }
        }
        Ok(())
    }

    pub(super) fn parameter_bounds(&self, schema: usize) -> Vec<Option<String>> {
        let Some(parameters) = self.module.schemas[schema].parameters.as_ref() else {
            return Vec::new();
        };
        let bounds: Vec<Option<String>> = parameters
            .value
            .iter()
            .map(
                |parameter| match parameter.value.annotation.as_ref().map(|a| &a.value) {
                    Some(Annotation::Bound { bound, .. }) => {
                        bound_trait_name(bound).map(str::to_owned)
                    }
                    _ => None,
                },
            )
            .collect();
        if bounds.iter().all(Option::is_none) {
            return Vec::new();
        }
        bounds
    }

    /// All traits a type provides, including composed components. The exported layout keeps
    /// this closure so an importer need not import the trait declarations to check a bound.
    pub(super) fn provided_traits(&mut self, schema: usize) -> Result<Vec<String>> {
        let mut traits = Vec::new();
        let blocks = [
            Some(self.module.schemas[schema]),
            self.module.schema_domain_has[schema],
        ];
        for declaration in blocks.into_iter().flatten() {
            let TypeBody::Has(members) = &declaration.body.value else {
                continue;
            };
            for member in members {
                let Some((name, _)) = Self::provision_parts(member) else {
                    continue;
                };
                let declaration = self.trait_named(name)?.0;
                for provided in self.trait_closure(declaration)? {
                    self.charge(traits.len() + provided.name.value.len() + 1)?;
                    if !traits.contains(&provided.name.value) {
                        traits.push(provided.name.value.clone());
                    }
                }
            }
        }
        Ok(traits)
    }

    /// Whether `ty`, supplied for a parameter bounded by `trait_name`, provides it: a nominal type
    /// listing the trait, or a type parameter of the caller bounded by the same trait.
    pub(super) fn provides(&mut self, ty: SourceType, trait_name: &str) -> Result<bool> {
        self.charge(self.proof.bounds.len() + 1)?;
        match ty {
            // `Self` of a trait's own signature stands for each provider in turn, and the provider is
            // checked against what the signature asks of it (`Copy`'s `CopyResult(Self)` needs `Release`).
            SourceType::Generic { index: 0 } if self.proof.abstract_trait.is_some() => Ok(true),
            SourceType::Generic { index } => {
                let bounds: Vec<_> = self
                    .proof
                    .bounds
                    .iter()
                    .filter(|(generic, _)| *generic == index)
                    .filter_map(|(_, bound)| bound_trait_name(bound))
                    .collect();
                for name in bounds {
                    if name == trait_name {
                        return Ok(true);
                    }
                    if let Some((declaration, _)) = self
                        .module
                        .traits
                        .iter()
                        .find(|(declaration, _)| declaration.name.value == name)
                        .copied()
                        && self
                            .trait_closure(declaration)?
                            .iter()
                            .any(|component| component.name.value == trait_name)
                    {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            SourceType::Aggregate { id } | SourceType::Sum { id } => {
                let schema = self.module.instances[id as usize].schema();
                // A type of this module is read from its declaration: a field of another type
                // can name it before its layout is compiled.
                let provided = if schema < self.module.schemas.len() {
                    self.provided_traits(schema)?
                } else {
                    self.module.layouts[schema].schema.provides.clone()
                };
                self.charge(provided.len())?;
                Ok(provided.iter().any(|provided| provided == trait_name))
            }
            _ => Ok(false),
        }
    }

    /// `arguments` completed with the defaults of `schema`'s trailing parameters.
    pub(super) fn with_defaults(
        &mut self,
        schema: usize,
        mut arguments: Vec<SourceType>,
    ) -> Result<Vec<SourceType>> {
        let count = self.module.layouts[schema].schema.parameters.len();
        if arguments.len() >= count {
            return Ok(arguments);
        }
        let defaults = if schema < self.module.schemas.len() {
            self.parameter_defaults(schema)?
        } else {
            self.module.layouts[schema].schema.defaults.clone()
        };
        self.charge(count)?;
        while arguments.len() < count {
            let at = arguments.len();
            let Some(Some(default)) = defaults.get(at).copied() else {
                return Ok(arguments);
            };
            // A default naming earlier parameters is applied to the arguments given so far.
            arguments.push(self.substitute(default, &arguments.clone())?);
        }
        Ok(arguments)
    }

    pub(super) fn schema_scope(&mut self, schema: usize) -> Result<Vec<(&'a str, SourceType)>> {
        let mut scope = Vec::new();
        self.proof.bounds.clear();
        self.proof.numbers.clear();
        if let Some(parameters) = &self.module.schemas[schema].parameters {
            self.charge(parameters.value.len())?;
            if parameters.value.len() > self.parameters_max as usize {
                return Err(Flaw::unexplained(SourceCheckError::Budget));
            }
            for parameter in &parameters.value {
                let name = self.name(&parameter.name)?;
                // `element has Release` is allowed: the bound is read where methods use it.
                let bounded = matches!(
                    parameter.annotation.as_ref().map(|a| &a.value),
                    Some(Annotation::Bound { .. })
                );
                let number = parameter
                    .annotation
                    .as_ref()
                    .is_some_and(|a| Self::number_shaped(&a.value));
                if (parameter.annotation.is_some() && !bounded && !number)
                    || parameter.convention.is_some()
                {
                    return Err(self
                        .miswritten(
                            SourceCheckError::Unsupported,
                            SourceCheckCode::UnknownType,
                            format!("`{name}` is not declared as a type parameter"),
                            format!(
                                "write `{name}` for a type, or `{name} in 0 to 9` for a number"
                            ),
                        )
                        .at(parameter.name.span_id));
                }
                if number {
                    self.proof.numbers.push(numbers::NumberParam {
                        index: scope.len() as u32,
                        lower: I256::ZERO,
                        upper: I256::ZERO,
                        value: None,
                    });
                }
                // Inside the declaration the parameter provides what it is bounded by.
                if let Some(Annotation::Bound { bound, .. }) =
                    parameter.annotation.as_ref().map(|a| &a.value)
                {
                    self.proof.bounds.push((scope.len() as u32, bound));
                }
                self.charge_product(scope.len(), name.len() + 1)?;
                if scope.iter().any(|(other, _)| *other == name) {
                    return Err(self.declared_twice(&parameter.name, None));
                }
                scope.push((
                    name,
                    SourceType::Generic {
                        index: scope.len() as u32,
                    },
                ));
            }
        }
        Ok(scope)
    }

    pub(super) fn metatype(&mut self, annotation: &'a Spanned<Annotation>) -> Result<bool> {
        let Annotation::Expression(expression) = &annotation.value else {
            return Ok(false);
        };
        let Expr::Name(name) = &expression.value else {
            return Ok(false);
        };
        if name != "Type" {
            return Ok(false);
        }
        self.charge(self.proof.names.len() + self.proof.generics.len())?;
        let shadowed = self.proof.names.contains("Type")
            || self.proof.generics.contains(&"Type")
            || self.lookup_symbol("Type", false)?.is_some()
            || self.lookup_symbol("Type", true)?.is_some();
        Ok(!shadowed)
    }

    pub(super) fn annotation_type(
        &mut self,
        annotation: &'a Spanned<Annotation>,
    ) -> Result<SourceType> {
        // Domain bounds can read scalar aliases whose values vary by world.
        // Their source pointer alone is not a semantic cache key.
        let cacheable = matches!(annotation.value, Annotation::Expression(_));
        let key = (annotation as *const _ as usize, false);
        if cacheable && let Some(ty) = self.cached_source_type(key)? {
            return Ok(ty);
        }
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
        let ty = self.resolve_annotation(annotation, &scope)?;
        if cacheable {
            self.cache_source_type(key, ty)?;
        }
        Ok(ty)
    }

    pub(super) fn resolve_annotation(
        &mut self,
        annotation: &'a Spanned<Annotation>,
        scope: &[(&'a str, SourceType)],
    ) -> Result<SourceType> {
        match &annotation.value {
            Annotation::Expression(expression) => match self.resolve_type(expression, scope) {
                Err(flaw) => Err(self.unknown_type(flaw, expression)),
                other => other,
            },
            Annotation::Domain { .. } => Ok(self.bounds(annotation)?.ty),
            Annotation::Refined {
                base: Some(base), ..
            } => match self.resolve_type(base, scope) {
                Err(flaw) => Err(self.unknown_type(flaw, base)),
                other => other,
            },
            _ => Err(self.type_wanted(SourceCheckError::Unsupported, annotation.span_id)),
        }
    }

    pub(super) fn resolve_type(
        &mut self,
        root: &'a Expression,
        scope: &[(&'a str, SourceType)],
    ) -> Result<SourceType> {
        let key = (root as *const _ as usize, true);
        if let Some(ty) = self.cached_source_type(key)? {
            return Ok(ty);
        }
        self.charge(1)?;
        let mut tasks = vec![(root, false, 0)];
        let mut values = Vec::new();
        while let Some((expression, visited, depth)) = tasks.pop() {
            self.charge(1)?;
            if depth > 64 {
                return Err(Flaw::unexplained(SourceCheckError::Budget));
            }
            match &expression.value {
                Expr::Group(child) => {
                    self.charge(1)?;
                    tasks.push((child, false, depth + 1));
                }
                Expr::Sequence(sequence) => {
                    let count = sequence.elements.len();
                    if visited {
                        if values.len() < count {
                            return Err(Flaw::unexplained(SourceCheckError::Malformed));
                        }
                        let elements = values.split_off(values.len() - count);
                        values.push(self.sequence_type(elements)?);
                    } else {
                        self.charge(count + 1)?;
                        tasks.push((expression, true, depth));
                        for element in sequence.elements.iter().rev() {
                            tasks.push((element, false, depth + 1));
                        }
                    }
                }
                Expr::FunctionType { parameters, result } => {
                    values.push(self.function_type(parameters, result.as_deref(), scope)?);
                }
                Expr::Array(array) if self.symbolic_extent(array, scope)?.is_some() => {
                    // `[element; capacity]` with `capacity` a number parameter.
                    let number = self
                        .symbolic_extent(array, scope)?
                        .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
                    if visited {
                        let element = values
                            .pop()
                            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
                        values.push(self.sized_array(element, number)?);
                    } else {
                        self.charge(2)?;
                        tasks.push((expression, true, depth));
                        tasks.push((&array.elements[0], false, depth + 1));
                    }
                }
                Expr::Array(array) => {
                    let extent = self.array_type_extent(array)?;
                    if visited {
                        let element = values
                            .pop()
                            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
                        values.push(self.array_type(element, extent)?);
                    } else {
                        self.charge(2)?;
                        tasks.push((expression, true, depth));
                        tasks.push((&array.elements[0], false, depth + 1));
                    }
                }
                Expr::Name(name) => {
                    self.charge_product(scope.len(), name.len() + 1)?;
                    if let Some((_, ty)) = scope.iter().find(|(other, _)| *other == name) {
                        values.push(*ty);
                    } else if name == "Self"
                        && let Some(receiver) = self.proof.receiver
                    {
                        // Inside a type's methods, `Self` is the receiver type.
                        values.push(receiver);
                    } else if let Some(alias) = self.alias_type(name)? {
                        values.push(alias);
                    } else if let Some(schema) = self.lookup_symbol(name, false)? {
                        let args = self.with_defaults(schema, Vec::new())?;
                        values.push(self.instance(schema, args)?);
                    } else if self.lookup_symbol(name, true)?.is_some()
                        || self.constant_exists(name)?
                    {
                        // A constant where a type argument goes: `ArrayView(Byte, size)`.
                        values.push(self.number_argument(expression)?);
                    } else {
                        return Err(self.unknown(name).at(expression.span_id));
                    }
                }
                Expr::Member {
                    base,
                    name: variant,
                } => {
                    // `Union.Variant`: the variant a union declared or references.
                    // `Maybe(Point).None`: the case of that instance of the union.
                    if matches!(base.value, Expr::Call { .. }) {
                        let variant = self.name(variant)?;
                        let union = self.resolve_type(base, scope)?;
                        values.push(self.instance_case(union, variant)?);
                        continue;
                    }
                    let Expr::Name(union) = &base.value else {
                        {
                            let detail = "only a union has cases to name in a type".to_owned();
                            let support = explain::Support::Fix(
                                "write the name of a union before the dot".to_owned(),
                            );
                            return Err(self.explain(
                                SourceCheckError::Unsupported,
                                SourceCheckCode::NotAUnion,
                                detail,
                                support,
                            ));
                        }
                    };
                    let variant = self.name(variant)?;
                    let schema = self.schema(union)?;
                    values.push(self.qualified_variant(schema, variant)?);
                }
                Expr::Call { callee, arguments } => {
                    let Expr::Name(name) = &callee.value else {
                        return Err(self
                            .miswritten(
                                SourceCheckError::Type,
                                SourceCheckCode::WrongTypeArguments,
                                "only a name takes type arguments",
                                "write it as `Name(Type)`",
                            )
                            .at(callee.span_id));
                    };
                    self.charge_product(scope.len(), name.len() + 1)?;
                    if scope.iter().any(|(other, _)| *other == name) {
                        let detail =
                            format!("`{name}` is a type parameter, which takes no arguments");
                        let fix = format!("write it as `{name}` alone");
                        let support = explain::Support::Fix(fix);
                        return Err(self.explain(
                            SourceCheckError::Type,
                            SourceCheckCode::WrongTypeArguments,
                            detail,
                            support,
                        ));
                    }
                    let schema = self.schema(name)?;
                    self.type_arguments(expression, arguments, visited, depth, &mut tasks)?;
                    if visited {
                        let count = arguments.value.len();
                        if values.len() < count {
                            return Err(Flaw::unexplained(SourceCheckError::Malformed));
                        }
                        let args = values.split_off(values.len() - count);
                        let args = self.with_defaults(schema, args)?;
                        self.check_number_arguments(schema, &args)?;
                        let bounds = if schema < self.module.schemas.len() {
                            self.parameter_bounds(schema)
                        } else {
                            self.module.layouts[schema].schema.bounds.clone()
                        };
                        self.check_type_bounds(&bounds, &args)?;
                        values.push(self.instance(schema, args)?);
                    }
                }
                // A range where a type argument goes: `Range(domain of Byte)`, `Range(1 to 9)`.
                Expr::Unary { operator, operand } if operator.value == UnaryOperator::DomainOf => {
                    if visited {
                        let ty = values
                            .pop()
                            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
                        values.push(self.domain_type(ty)?);
                    } else {
                        self.charge(2)?;
                        tasks.push((expression, true, depth));
                        tasks.push((operand, false, depth + 1));
                    }
                }
                Expr::Range { start, end, .. } => values.push(self.range_type(start, end)?),
                // A number where a type argument goes: `ArrayView(Byte, 16)`.
                Expr::Literal(LiteralKind::Integer, _) | Expr::Unary { .. } => {
                    values.push(self.number_argument(expression)?);
                }
                // TODO(array-of-loans): `xs [mut T; n]: [y, ...]` lends each element's place as
                // the declared element type says, as a field or a binding declared `mut T` does,
                // and a borrow type is then a type argument like any other.
                Expr::PrefixedType(prefix) if Self::is_borrow_prefix(prefix) => {
                    return Err(self.bracketed_borrow(prefix, scope));
                }
                _ => {
                    return Err(self.type_wanted(SourceCheckError::Unsupported, expression.span_id));
                }
            }
        }
        if values.len() != 1 {
            return Err(Flaw::unexplained(SourceCheckError::Malformed));
        }
        self.cache_source_type(key, values[0])?;
        Ok(values[0])
    }

    fn type_arguments(
        &mut self,
        expression: &'a Expression,
        arguments: &'a Spanned<Vec<Spanned<Argument>>>,
        visited: bool,
        depth: u32,
        tasks: &mut Vec<(&'a Expression, bool, u32)>,
    ) -> Result<()> {
        if visited {
            return Ok(());
        }
        self.charge(arguments.value.len() + 1)?;
        tasks.push((expression, true, depth));
        for argument in arguments.value.iter().rev() {
            let Argument::Positional(value) = &argument.value else {
                return Err(self.type_argument_wanted(SourceCheckError::Type, argument.span_id));
            };
            tasks.push((value, false, depth + 1));
        }
        Ok(())
    }

    pub(super) fn schema(&mut self, name: &'a str) -> Result<usize> {
        let found = self.lookup_symbol(name, false)?;
        found.ok_or_else(|| self.unknown(name))
    }

    pub(super) fn instance(
        &mut self,
        schema: usize,
        arguments: Vec<SourceType>,
    ) -> Result<SourceType> {
        self.intern_instance(
            CheckedSourceInstanceHead::Nominal {
                schema: schema as u32,
            },
            arguments,
        )
    }

    pub(super) fn intern_instance(
        &mut self,
        head: CheckedSourceInstanceHead,
        arguments: Vec<SourceType>,
    ) -> Result<SourceType> {
        let count = match head {
            CheckedSourceInstanceHead::Nominal { schema } => {
                self.module.layouts[schema as usize].schema.parameters.len()
            }
            CheckedSourceInstanceHead::Array { .. } | CheckedSourceInstanceHead::Slice => 1,
            CheckedSourceInstanceHead::Sized => 2,
            CheckedSourceInstanceHead::Sequence => {
                if arguments.is_empty() {
                    return Ok(SourceType::Unit);
                }
                arguments.len()
            }
            CheckedSourceInstanceHead::Function => arguments.len().max(1),
        };
        if count != arguments.len() {
            return Err(self.wrong_type_arguments(head, count, arguments.len()));
        }
        if head == CheckedSourceInstanceHead::Sized
            && let Some(applied) = self.apply_sized(&arguments)?
        {
            return Ok(applied);
        }
        // An `#unrestricted` generic type may hold only unrestricted things, so a linear
        // type cannot be passed where a field holds it. A parameter no field mentions only
        // names what the value is about (`Pointer(element)` holds an address, not an element),
        // so anything may be passed there. An argument still generic here is checked when the
        // enclosing signature is instantiated with concrete types.
        let linear = arguments.iter().any(|argument| {
            !matches!(argument, SourceType::Generic { .. })
                && self.capability_of(*argument) != Capability::Unrestricted
        });
        let mut held = Vec::new();
        if linear
            && let CheckedSourceInstanceHead::Nominal { schema } = head
            && self.module.layouts[schema as usize].schema.capability == Capability::Unrestricted
        {
            let mut pending: Vec<SourceType> = self.module.layouts[schema as usize]
                .schema
                .fields
                .iter()
                .map(|field| field.ty)
                .collect();
            while let Some(ty) = pending.pop() {
                self.charge(1)?;
                match ty {
                    SourceType::Generic { index } => held.push(index),
                    SourceType::Aggregate { id }
                    | SourceType::Sum { id }
                    | SourceType::Array { id }
                    | SourceType::Sequence { id }
                    | SourceType::Function { id } => match self.module.instances.get(id as usize) {
                        Some(instance) => pending.extend_from_slice(&instance.arguments),
                        // A field not laid out yet: take every parameter to be held.
                        None => held.extend(0..arguments.len() as u32),
                    },
                    SourceType::Integer { .. } | SourceType::Unit => {}
                }
            }
        }
        if let CheckedSourceInstanceHead::Nominal { schema } = head
            && let Some((_, offender)) = arguments.iter().enumerate().find(|(index, argument)| {
                held.contains(&(*index as u32))
                    && !matches!(argument, SourceType::Generic { .. })
                    && self.capability_of(**argument) != Capability::Unrestricted
            })
        {
            let detail = format!(
                "type argument `{}` cannot be passed to `{}`: it is `#unrestricted`, so everything it holds must be unrestricted too",
                self.type_label(*offender),
                self.module.layouts[schema as usize].schema.name,
            );
            return Err(self.explain(
                SourceCheckError::UnrestrictedArgument,
                SourceCheckCode::LinearTypeArgument,
                detail,
                explain::Support::Fix("pass an `#unrestricted` type".to_owned()),
            ));
        }
        self.charge_product(
            (usize::BITS - self.module.instance_index.len().leading_zeros()) as usize + 1,
            arguments.len() + 1,
        )?;
        let found = self.module.instance_index.binary_search_by(|id| {
            let instance = &self.module.instances[*id];
            instance
                .head
                .cmp(&head)
                .then_with(|| instance.arguments.cmp(&arguments))
        });
        match found {
            Ok(index) => Ok(self.head_type(head, self.module.instance_index[index] as u32)),
            Err(index) => {
                self.charge(self.module.instance_index.len() + 1)?;
                let id = self.module.instances.len();
                self.module.instances.push(Instance { head, arguments });
                self.module.instance_index.insert(index, id);
                if self.claims_known
                    && let Err(flaw) = self.measures_no_borrow(id)
                {
                    // Forgotten, so that naming the type again is refused again.
                    self.module.instance_index.retain(|known| *known != id);
                    return Err(flaw);
                }
                Ok(self.head_type(head, id as u32))
            }
        }
    }

    /// Refuses a type whose claims, or those of a type in it, take the size of one that borrows
    /// (`Empty(Lent)`): it stands for memory where the checker cannot follow the borrow.
    fn measures_no_borrow(&mut self, id: usize) -> Result<()> {
        let instance = &self.module.instances[id];
        let CheckedSourceInstanceHead::Nominal { schema } = instance.head else {
            return Ok(());
        };
        let arguments = instance.arguments.clone();
        let layout = &self.module.layouts[schema as usize];
        let keeps_memory = layout
            .schema
            .fields
            .iter()
            .any(CheckedSourceField::owns_memory);
        if !keeps_memory && !arguments.iter().any(|argument| self.may_borrow(*argument)) {
            return Ok(());
        }
        self.charge(arguments.len() + 1)?;
        let layout = &self.module.layouts[schema as usize];
        let mut measured = Vec::new();
        for constraint in &layout.constraints {
            constraint.right.measured(&mut measured);
            if let Some(term) = &constraint.left_term {
                term.measured(&mut measured);
            }
        }
        let inside: Vec<SourceType> = (layout.schema.fields.iter().map(|field| field.ty))
            .chain(layout.schema.variants.iter().copied())
            .collect();
        let kept = layout
            .schema
            .fields
            .iter()
            .filter(|field| field.owns_memory());
        for field in kept {
            if let SourceType::Array { id } = field.ty {
                measured.extend_from_slice(&self.module.instances[id as usize].arguments);
            }
        }
        for ty in measured {
            let ty = self.substitute(ty, &arguments)?;
            self.layout_query(ty, false)?;
        }
        for ty in inside {
            self.substitute(ty, &arguments)?;
        }
        Ok(())
    }

    pub(super) fn instance_fields(&mut self, id: u32) -> Result<Vec<SourceType>> {
        let schema = self.module.instances[id as usize].schema();
        let count = self.module.layouts[schema].schema.fields.len();
        self.charge(count + self.module.instances[id as usize].arguments.len())?;
        let arguments = self.module.instances[id as usize].arguments.clone();
        let mut output = Vec::new();
        for index in 0..count {
            let template = self.module.layouts[schema].schema.fields[index].ty;
            output.push(self.substitute(template, &arguments)?);
        }
        Ok(output)
    }

    pub(super) fn compatible(&mut self, expected: SourceType, actual: SourceType) -> Result<()> {
        let mut pending = vec![(expected, actual)];
        while let Some((expected, actual)) = pending.pop() {
            self.charge(1)?;
            if expected == actual {
                continue;
            }
            match (expected, actual) {
                (SourceType::Array { .. }, SourceType::Array { .. }) => {
                    let (left, count_left) = self.array_layout(expected)?;
                    let (right, count_right) = self.array_layout(actual)?;
                    if count_left != count_right || self.sized_mismatch(expected, actual) {
                        return Err(Flaw::unexplained(SourceCheckError::Type));
                    }
                    pending.push((left, right));
                }
                (SourceType::Sequence { id: left }, SourceType::Sequence { id: right }) => {
                    let left = &self.module.instances[left as usize].arguments;
                    let right = &self.module.instances[right as usize].arguments;
                    prepay(&mut self.remaining, left.len())?;
                    if left.len() != right.len() {
                        return Err(Flaw::unexplained(SourceCheckError::Type));
                    }
                    pending.extend(left.iter().copied().zip(right.iter().copied()));
                }
                _ => self.compatible_leaf(expected, actual)?,
            }
        }
        Ok(())
    }

    fn compatible_leaf(&mut self, expected: SourceType, actual: SourceType) -> Result<()> {
        if let SourceType::Sum { id } = expected {
            let variants = self.sum_variants(id)?;
            if let SourceType::Sum { id } = actual {
                let actual = self.sum_variants(id)?;
                self.charge_product(actual.len(), variants.len())?;
                if actual
                    .iter()
                    .all(|variant| self.case_fits(*variant, &variants))
                {
                    return Ok(());
                }
            } else if self.case_fits(actual, &variants) {
                return Ok(());
            }
        }
        if let (SourceType::Integer { lower, upper }, SourceType::Integer { lower: a, upper: b }) =
            (expected, actual)
            && a >= lower
            && b <= upper
        {
            return Ok(());
        }
        Err(self.another_type(expected, actual))
    }

    pub(super) fn scalar(&mut self, value: Value) -> Result<()> {
        if matches!(value.ty, SourceType::Integer { .. }) {
            Ok(())
        } else {
            let found = self.value_phrase(value);
            let here = explain::Support::Here(format!("this is {found}"));
            Err(self.explain_type(
                SourceCheckCode::TypeMismatch,
                "a number is expected here".to_owned(),
                here,
            ))
        }
    }

    pub(super) fn fresh_value(&mut self, ty: SourceType) -> Result<Value> {
        self.charge(1)?;
        let identity = self.proof.next_identity;
        self.proof.next_identity = identity
            .checked_add(1)
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Budget))?;
        let (lower, upper) = match ty {
            SourceType::Integer { lower, upper } => (lower, upper),
            _ => (I256::ZERO, I256::ZERO),
        };
        if matches!(ty, SourceType::Integer { .. }) {
            self.charge(1)?;
            self.proof.scalars.insert(identity, lower, upper);
        }
        let owner = if matches!(
            ty,
            SourceType::Generic { .. }
                | SourceType::Aggregate { .. }
                | SourceType::Sum { .. }
                | SourceType::Array { .. }
                | SourceType::Sequence { .. }
        ) {
            self.charge_flow()?;
            let owner = self.proof.owners.len();
            let unrestricted = self.capability_of(ty) == Capability::Unrestricted;
            let droppable = self.is_view(ty) || self.is_plain_array(ty) || self.is_plain_memory(ty);
            self.proof.owners.push(
                Owner {
                    owed: obligation::Obligation::default(),
                    unrestricted,
                    passing: calls::Passing::Owner,
                    children: Vec::new(),
                    slots: Vec::new(),
                    active: None,
                    materialized: false,
                    stored: false,
                    lent: Vec::new(),
                    droppable,
                    extent: None,
                    memory: false,
                    start: None,
                    claims: Vec::new(),
                }
                .into(),
            );
            self.bind_sized_extent(owner, ty);
            Some(owner)
        } else {
            None
        };
        Ok(Value {
            lower,
            upper,
            identity: Some(identity),
            ty,
            owner,
            available: true,
            sum: None,
            structural: match ty {
                SourceType::Array { .. } | SourceType::Sequence { .. } => Some(ty),
                _ => None,
            },
            integer_domain: match ty {
                SourceType::Integer { lower, upper } => Some((lower, upper)),
                _ => None,
            },
            affine: matches!(ty, SourceType::Integer { .. }).then_some((identity, I256::ZERO)),
            borrow: None,
        })
    }

    pub(super) fn input_value(&mut self, ty: SourceType) -> Result<Value> {
        self.fresh_value(ty)
    }

    /// Reveal only this place, retaining the owner's original identity.
    pub(super) fn inspect_value(&mut self, value: Value) -> Result<Value> {
        let mut value = self.owner_view(value)?;
        if let SourceType::Sum { id } = value.ty {
            let variants = self.sum_variants(id)?;
            let selected = self.choose(variants.len())?;
            let owner = value
                .owner
                .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
            assert!(self.proof.owners[owner].active.is_none());
            self.proof.owners[owner].active = Some(variants[selected]);
            value.ty = variants[selected];
            value.sum = value.sum.or(Some(id));
            // Known to be a member that may be dropped (`Lost` of `Held or Lost`), the value
            // owes nothing in this world.
            // A union whose variants all carry nothing has no member to relax: it is linear
            // unless marked `#unrestricted`, whichever variant is held.
            let carries = variants.iter().any(|variant| {
                matches!(variant, SourceType::Aggregate { id }
                    if !self.module.layouts[self.module.instances[*id as usize].schema()].schema.fields.is_empty())
            });
            if carries && self.capability_of(variants[selected]) == Capability::Unrestricted {
                self.proof.owners[owner].unrestricted = true;
                self.proof.owners[owner].owed.live = false;
            }
        }
        Ok(value)
    }

    pub(super) fn owner_view(&mut self, mut value: Value) -> Result<Value> {
        self.charge(1)?;
        if let Some(owner) = value.owner
            && let Some(active) = self.proof.owners[owner].active
        {
            if let SourceType::Sum { id } = value.ty {
                value.sum = value.sum.or(Some(id));
            }
            value.ty = active;
        }
        Ok(value)
    }

    /// Allocate one level of stable child origins, never alternative payloads.
    pub(super) fn materialize_children(&mut self, value: Value) -> Result<()> {
        let owner = value
            .owner
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
        self.charge(1)?;
        if self.proof.owners[owner].materialized {
            return Ok(());
        }
        let SourceType::Aggregate { id } = value.ty else {
            return Err(Flaw::unexplained(SourceCheckError::Type));
        };
        let fields = self.instance_fields(id)?;
        self.charge(fields.len())?;
        let mut children = Vec::new();
        for ty in fields {
            children.push(self.input_value(ty)?);
        }
        self.field_requirements(id, &mut children, true)?;
        // What a borrowed record holds is borrowed with it, never owned by the borrower.
        let passing = self.proof.owners[owner].passing;
        if passing.borrows() {
            for child in &children {
                if let Some(child_owner) = child.owner {
                    self.proof.owners[child_owner].passing = passing;
                }
            }
        }
        self.mark_borrowed_children(id, &children);
        self.set_input_extents(id, &children)?;
        self.proof.owners[owner].children = children;
        self.proof.owners[owner].materialized = true;
        Ok(())
    }

    /// Start an ownership obligation; unrestricted owners never have one.
    pub(super) fn obligate(&mut self, owner: usize) {
        let owner = &mut self.proof.owners[owner];
        owner.owed.live = !owner.unrestricted && !owner.passing.borrows() && !owner.droppable;
    }

    /// A short name for `ty` in a message: the nominal type's name, else its general kind.
    pub(super) fn type_label(&self, ty: SourceType) -> String {
        match ty {
            SourceType::Aggregate { id } | SourceType::Sum { id } => self
                .module
                .instances
                .get(id as usize)
                .and_then(|instance| self.module.layouts.get(instance.schema()))
                .map_or_else(|| "a type".to_owned(), |layout| layout.schema.name.clone()),
            SourceType::Integer { .. } => "an integer".to_owned(),
            SourceType::Unit => "unit".to_owned(),
            SourceType::Generic { .. } => "a generic type".to_owned(),
            SourceType::Array { .. } => "an array".to_owned(),
            SourceType::Sequence { .. } => "a sequence".to_owned(),
            SourceType::Function { .. } => "a function".to_owned(),
        }
    }

    /// `ty` as a message names it: a nominal type by name, an integer by its range.
    pub(super) fn type_phrase(&self, ty: SourceType) -> String {
        match ty {
            SourceType::Aggregate { .. } | SourceType::Sum { .. } => {
                format!("`{}`", self.type_label(ty))
            }
            SourceType::Integer { lower, upper } if lower == upper => format!("the number {lower}"),
            SourceType::Integer { lower, upper } => format!("a number in {lower} to {upper}"),
            SourceType::Unit => "nothing (`()`)".to_owned(),
            other => self.type_label(other),
        }
    }

    /// `value` as a message names it: a case of a union is named with the union it came in,
    /// since the other cases are why it is not what is expected.
    pub(super) fn value_phrase(&self, value: Value) -> String {
        let Some(id) = value.sum else {
            return match self.known_fields(value) {
                Some(fields) => format!("`{}({fields})`", self.type_label(value.ty)),
                None => self.type_phrase(value.ty),
            };
        };
        let schema = self.module.instances[id as usize].schema();
        let cases: Vec<String> = self.module.layouts[schema]
            .schema
            .variants
            .iter()
            .map(|case| self.case_phrase(*case))
            .collect();
        format!(
            "a union ({}), whose cases a `when` tells apart",
            cases.join(" or ")
        )
    }

    /// The numbers the fields of `value` are, as a program writes them, when each is known.
    fn known_fields(&self, value: Value) -> Option<String> {
        let SourceType::Aggregate { id } = value.ty else {
            return None;
        };
        let schema = self.module.instances.get(id as usize)?.schema();
        let layout = self.module.layouts.get(schema)?;
        let children = &self.proof.owners.get(value.owner?)?.children;
        let fields = &layout.schema.fields;
        if children.is_empty() || children.len() != fields.len() {
            return None;
        }
        let written = children.iter().zip(fields).map(|(child, field)| {
            let held = match child.ty {
                SourceType::Integer { .. } => *child,
                ty => {
                    self.domain_bounds_of(ty)?;
                    *self.proof.owners.get(child.owner?)?.children.first()?
                }
            };
            if held.lower != held.upper {
                return None;
            }
            Some(match layout.is_case {
                true => held.lower.to_string(),
                false => format!("{}: {}", field.name, held.lower),
            })
        });
        Some(written.collect::<Option<Vec<_>>>()?.join(", "))
    }

    /// A case of a union as a message names it: the number case by the numbers it holds.
    fn case_phrase(&self, case: SourceType) -> String {
        let label = self.type_label(case);
        match label.strip_suffix(super::sums::NUMBER_SUFFIX) {
            Some(_) => self.number_range_of(case).map_or_else(
                || "a number".to_owned(),
                |(lower, upper)| format!("a number in {lower} to {upper}"),
            ),
            None => format!("`{label}`"),
        }
    }

    /// What a value of `ty` may do. This is the single place that decides: a type is linear
    /// unless it is a scalar or a nominal type that opted in with `#unrestricted`. Anything
    /// not positively known to be unrestricted stays linear.
    pub(super) fn capability_of(&self, ty: SourceType) -> Capability {
        match ty {
            SourceType::Integer { .. } | SourceType::Unit | SourceType::Function { .. } => {
                Capability::Unrestricted
            }
            SourceType::Aggregate { id } | SourceType::Sum { id } => self
                .module
                .instances
                .get(id as usize)
                .and_then(|instance| self.module.layouts.get(instance.schema()))
                .map_or(Capability::Linear, |layout| layout.schema.capability),
            // Arrays, sequences and generic values would need conditional rules not defined
            // yet.
            SourceType::Generic { .. } | SourceType::Array { .. } | SourceType::Sequence { .. } => {
                Capability::Linear
            }
        }
    }

    /// An unrestricted record is a plain value: it may be copied and discarded, so every
    /// field must be unrestricted too.
    pub(super) fn validate_unrestricted(&mut self) -> diagnostics::DiagnosticResult<()> {
        // Only marked schemas are charged: an unmarked module does no extra work here.
        for schema in 0..self.module.schemas.len() {
            if self.module.layouts[schema].schema.capability != Capability::Unrestricted {
                continue;
            }
            let context = self.module.schemas[schema].body.span_id;
            self.charge(self.module.layouts[schema].schema.fields.len() + 1)
                .map_err(|error| self.failure(error, context))?;
            if let Some(error) = self.exclusive_field_offender(schema) {
                return Err(self.failure(error, context));
            }
            let generic = !self.module.layouts[schema].schema.parameters.is_empty();
            let holds = |ty: SourceType| {
                // A generic field is as unrestricted as its argument, which every
                // instantiation of an `#unrestricted` type is required to be.
                (generic && matches!(ty, SourceType::Generic { .. }))
                    || self.capability_of(ty) == Capability::Unrestricted
            };
            let layout = &self.module.layouts[schema].schema;
            let offender = layout
                .fields
                .iter()
                // A `ref` field holds no value, so it never stops its record being unrestricted.
                .map(|field| {
                    let ty = if field.borrow.is_some() {
                        SourceType::Unit
                    } else {
                        field.ty
                    };
                    (format!("`{}`", field.name), ty)
                })
                .chain(
                    layout
                        .variants
                        .iter()
                        .map(|variant| ("one of its variants".to_owned(), *variant)),
                )
                .find(|(_, ty)| !holds(*ty));
            // A variant the union declared itself holds its payload: an `#unrestricted` union
            // may not carry a linear one.
            let offender = offender.or_else(|| {
                let layout = &self.module.layouts[schema].schema;
                layout.variants.iter().find_map(|variant| {
                    let SourceType::Aggregate { id } = *variant else {
                        return None;
                    };
                    let variant_schema = self.module.instances.get(id as usize)?.schema();
                    if !self.is_declared_variant(variant_schema) {
                        return None;
                    }
                    let variant_layout = &self.module.layouts[variant_schema].schema;
                    variant_layout
                        .fields
                        .iter()
                        .find(|field| !holds(field.ty))
                        .map(|field| {
                            (
                                format!("the payload of `{}`", variant_layout.name),
                                field.ty,
                            )
                        })
                })
            });
            if let Some((name, ty)) = offender {
                let detail = format!(
                    "`{}` is `#unrestricted` but {name} holds {}, which is not unrestricted",
                    layout.name,
                    self.type_label(ty),
                );
                let error = self.explain(
                    SourceCheckError::UnrestrictedField,
                    SourceCheckCode::LinearField,
                    detail,
                    explain::Support::Fix(
                        "remove `#unrestricted`, or hold something that has it".to_owned(),
                    ),
                );
                return Err(self.failure(error, context));
            }
        }
        Ok(())
    }

    pub(super) fn release(&mut self, value: Value) -> Result<()> {
        self.charge(1)?;
        if let Some(owner) = value.owner {
            self.charge_flow()?;
            self.proof.owners[owner].owed.live = false;
        }
        Ok(())
    }

    pub(super) fn assume(
        &mut self,
        operator: BinaryOperator,
        left: Value,
        right: Value,
    ) -> Result<()> {
        self.scalar(left)?;
        self.scalar(right)?;
        let possible = match operator {
            BinaryOperator::Equal => left.lower <= right.upper && right.lower <= left.upper,
            BinaryOperator::GreaterOrEqual => left.upper >= right.lower,
            BinaryOperator::Greater => left.upper > right.lower,
            BinaryOperator::LessOrEqual => left.lower <= right.upper,
            BinaryOperator::Less => left.lower < right.upper,
            _ => return Err(Flaw::unexplained(SourceCheckError::Unsupported)),
        };
        if !possible {
            {
                let detail = format!(
                    "nothing meets `{}` here, so this can never hold",
                    operator.symbol()
                );
                let support = explain::Support::Here(format!(
                    "{} to {} against {} to {}",
                    left.lower, left.upper, right.lower, right.upper
                ));
                return Err(self.explain(
                    SourceCheckError::Type,
                    SourceCheckCode::ImpossibleClaim,
                    detail,
                    support,
                ));
            }
        }
        let left = left
            .identity
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
        let right = right
            .identity
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
        self.charge(1)?;
        self.proof.facts.push((left, operator, right));
        self.settle(&[left, right])?;
        Ok(())
    }

    pub(super) fn field_requirements(
        &mut self,
        id: u32,
        values: &mut [Value],
        assume: bool,
    ) -> Result<()> {
        let schema = self.module.instances[id as usize].schema();
        self.charge(self.module.layouts[schema].constraints.len())?;
        let mut constraints = self.module.layouts[schema].constraints.clone();
        // A claim about the size of a parameter is about the size of the argument given.
        let arguments = self.module.instances[id as usize].arguments.clone();
        if !arguments.is_empty() {
            for constraint in &mut constraints {
                constraint.right = self.substitute_term(&constraint.right, &arguments)?;
                if let Some(term) = constraint.left_term.take() {
                    constraint.left_term = Some(self.substitute_term(&term, &arguments)?);
                }
            }
        }
        if assume {
            return self.constraints(&constraints, values, true);
        }
        for constraint in &constraints {
            self.constraints(std::slice::from_ref(constraint), values, false)
                .map_err(|error| self.unmet_claim(error, schema, constraint, values))?;
        }
        Ok(())
    }

    pub(super) fn destructure_tasks(
        &mut self,
        pattern: &'a DestructureStatement,
        pending: &mut Vec<EvalTask<'a>>,
    ) -> Result<()> {
        let range = match &pattern.subject().value {
            Expr::Unary { operator, .. } => operator.value == UnaryOperator::DomainOf,
            Expr::Range { .. } => true,
            // `r` of `Range(r)`: a type parameter, never a value.
            Expr::Name(name) => self.proof.generics.contains(&name.as_str()),
            _ => false,
        };
        if range {
            let detail = "a range has two ends and no fields".to_owned();
            return Err(self.explain(
                SourceCheckError::Unsupported,
                SourceCheckCode::InvalidRange,
                detail,
                explain::Support::Fix("take it apart as `lower to upper`".to_owned()),
            ));
        }
        let source = match &pattern.subject().value {
            Expr::Name(name) => Some(name.as_str()),
            _ => None,
        };
        pending.push(EvalTask::Destructure(&pattern.pattern, source));
        pending.push(EvalTask::Expression(&pattern.value, None, false));
        Ok(())
    }

    /// `when condition then A else B`. Each world takes one feasible branch, with the condition
    /// (or its negation) assumed for the rest of that world, so a bound proved by the condition is
    /// available inside the branch and after it on that path. The condition is one relation of
    /// numbers, with `not` and `is 0` seen through, or one variant test.
    fn conditional_tasks(
        &mut self,
        expression: &'a Expression,
        case: &'a ConditionalExpression,
        expected: Option<SourceType>,
        visited: bool,
        pending: &mut Vec<EvalTask<'a>>,
        values: &mut Vec<Value>,
    ) -> Result<()> {
        // A condition of several comparisons (`a < 0 or a >= b`) is tried term by term.
        let several =
            guards::conditions(&case.condition).is_some_and(|(_, leaves)| leaves.len() > 1);
        if guards::variant_test(&case.condition).is_none()
            && (several || chains::mentions_variant(&case.condition))
        {
            return self.compound_conditional(case, expected, pending);
        }
        if let Some((negated, test)) = guards::variant_test(&case.condition) {
            return self.variant_conditional(
                expression, case, negated, test, expected, visited, pending, values,
            );
        }
        let (_, leaves) = guards::conditions(&case.condition)
            .ok_or_else(|| self.not_a_condition(&case.condition))?;
        let [leaf] = leaves[..] else {
            return Err(Flaw::unexplained(SourceCheckError::Unsupported));
        };
        let relation = leaf.relation;
        if !visited {
            self.condition_syntax(&case.condition)?;
            self.charge(3)?;
            pending.push(EvalTask::Expression(expression, expected, true));
            leaf.operands(self, pending);
            return Ok(());
        }
        if let [.., left, right] = values[..]
            && self.is_number_array(left)
            && self.is_number_array(right)
        {
            return self.arrays_conditional(case, relation, expected, pending, values);
        }
        let right = self.pop_operand(relation, values)?;
        let left = values
            .pop()
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
        // An unrestricted domain compares as the number it holds.
        let left = self.condition_number(left)?;
        self.scalar(left)
            .map_err(|error| error.at(leaf.left.span_id))?;
        let left = self.ensure_identity(left)?;
        let then_possible = relation.possible(left, right);
        let else_possible = relation.negate().possible(left, right);
        // A branch the condition rules out never runs, but is still checked and reported.
        for (possible, branch, label) in [
            (then_possible, &case.then_branch, "this is never true"),
            (else_possible, &case.else_branch, "this is always true"),
        ] {
            if !possible {
                let said = self.never_runs("this branch", &case.condition, label);
                self.check_unreachable(branch.span_id, said, |this| {
                    this.evaluate(branch, expected)
                })?;
            }
        }
        let mut branches = Vec::new();
        if then_possible {
            branches.push(true);
        }
        if else_possible {
            branches.push(false);
        }
        let selected = self.choose(branches.len())?;
        if branches[selected] {
            self.reach(case.then_branch.span_id);
            self.assume_relation(relation, left, right)?;
            pending.push(EvalTask::Expression(&case.then_branch, expected, false));
        } else {
            self.reach(case.else_branch.span_id);
            self.assume_relation(relation.negate(), left, right)?;
            pending.push(EvalTask::Expression(&case.else_branch, expected, false));
        }
        Ok(())
    }

    /// `when a = b` (or `not a = b`) of two arrays of numbers. A world does not know what they
    /// hold, so either branch may run and nothing is learned.
    fn arrays_conditional(
        &mut self,
        case: &'a ConditionalExpression,
        relation: guards::Relation,
        expected: Option<SourceType>,
        pending: &mut Vec<EvalTask<'a>>,
        values: &mut Vec<Value>,
    ) -> Result<()> {
        self.compare_arrays(relation, values)?;
        let branch = match self.choose(2)? {
            0 => &case.then_branch,
            _ => &case.else_branch,
        };
        self.reach(branch.span_id);
        pending.push(EvalTask::Expression(branch, expected, false));
        Ok(())
    }

    /// The two arrays last evaluated, compared: they are the same or not, and have no order.
    pub(super) fn compare_arrays(
        &mut self,
        relation: guards::Relation,
        values: &mut Vec<Value>,
    ) -> Result<()> {
        if !matches!(
            relation,
            guards::Relation::Equal | guards::Relation::NotEqual
        ) {
            let detail = "arrays are the same or not (`a = b`); they have no order".to_owned();
            return Err(self.explain(
                SourceCheckError::Type,
                SourceCheckCode::MissingOperator,
                detail,
                explain::Support::Fix("compare them with `=`".to_owned()),
            ));
        }
        for _ in 0..2 {
            let value = values
                .pop()
                .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
            self.release(value)?;
        }
        Ok(())
    }

    pub(super) fn comparison_possible(operator: BinaryOperator, left: Value, right: Value) -> bool {
        match operator {
            BinaryOperator::Equal => left.lower <= right.upper && right.lower <= left.upper,
            BinaryOperator::GreaterOrEqual => left.upper >= right.lower,
            BinaryOperator::Greater => left.upper > right.lower,
            BinaryOperator::LessOrEqual => left.lower <= right.upper,
            BinaryOperator::Less => left.lower < right.upper,
            _ => false,
        }
    }

    /// A number the facts can talk about needs an identity; a literal or computed interval
    /// gets one standing for exactly the numbers it may be.
    pub(super) fn ensure_identity(&mut self, value: Value) -> Result<Value> {
        if value.identity.is_some() {
            return Ok(value);
        }
        let fresh = self.fresh_value(SourceType::Integer {
            lower: value.lower,
            upper: value.upper,
        })?;
        Ok(Value {
            identity: fresh.identity,
            ..value
        })
    }

    pub(super) fn evaluate(
        &mut self,
        root: &'a Expression,
        expected: Option<SourceType>,
    ) -> Result<Value> {
        self.evaluate_from(EvalTask::Expression(root, expected, false), expected)
    }

    /// A literal lends and moves nothing, so a long list of them need not look at the values
    /// before it.
    fn is_literal(task: &EvalTask<'a>) -> bool {
        matches!(task, EvalTask::Expression(expression, _, _)
            if matches!(expression.value, Expr::Literal(..)))
    }

    /// The value `root` leaves once it and everything it schedules have run.
    pub(super) fn evaluate_from(
        &mut self,
        root: EvalTask<'a>,
        expected: Option<SourceType>,
    ) -> Result<Value> {
        let outer = self.proof.unnamed.len();
        // Tasks set `relate_always` for the ones after them, which a failure may keep from running.
        let relate = self.proof.relate_always;
        let value = self.relating(relate, |checker| {
            checker.evaluate_within(outer, root, expected)
        });
        self.proof.unnamed.truncate(outer);
        value
    }

    /// [`Self::evaluate_from`] inside expressions that hold the first `outer` unnamed values.
    fn evaluate_within(
        &mut self,
        outer: usize,
        root: EvalTask<'a>,
        expected: Option<SourceType>,
    ) -> Result<Value> {
        self.charge(1)?;
        let mut pending = vec![root];
        let mut values = Vec::new();
        while let Some(task) = pending.pop() {
            self.charge(1)?;
            if !Self::is_literal(&task) {
                self.hold_unnamed(outer, &values)?;
            }
            if self.proof.returned {
                // A `return` ran: the path ends with its value. Tasks are dropped down to the
                // end of a hypothetical check, if one is open: that check is a detached world
                // for an arm no real path takes, and its `return` ends only itself.
                let value = values
                    .pop()
                    .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
                pending.push(task);
                let mut boundary = None;
                while let Some(next) = pending.pop() {
                    if matches!(next, EvalTask::ValidationEnd(..)) {
                        boundary = Some(next);
                        break;
                    }
                }
                match boundary {
                    Some(end) => {
                        self.proof.returned = false;
                        values.push(value);
                        pending.push(end);
                        continue;
                    }
                    None => {
                        values.clear();
                        values.push(value);
                        break;
                    }
                }
            }
            let (expression, expected, visited) = match task {
                EvalTask::Expression(expression, expected, visited) => {
                    (expression, expected, visited)
                }
                other => {
                    self.evaluate_action(other, &mut pending, &mut values)?;
                    continue;
                }
            };
            self.visiting = Some(expression.span_id);
            if let Expr::PrefixedType(prefix) = &expression.value
                && Self::is_borrow_prefix(prefix)
            {
                let scope = self.generic_scope();
                return Err(self.bracketed_borrow(prefix, &scope));
            }
            if !visited
                && let Some(exclusive) = self.lent_leaf(expression.span_id)
                && self.lend_leaf(expression, expected, exclusive, &mut pending, &mut values)?
            {
                continue;
            }
            match &expression.value {
                _ if extents::is_text(expression)
                    && !matches!(
                        expected,
                        Some(SourceType::Aggregate { .. } | SourceType::Sum { .. })
                    ) =>
                {
                    let ty = self.text_type(expression, expected)?;
                    values.push(self.text_elements(expression, ty)?);
                }
                Expr::Query { .. } => {
                    return Err(self.query_wanted(SourceCheckError::Unsupported, expression));
                }
                Expr::Call { .. } if is_unchecked(expression) => {
                    let detail = "`#unchecked` marks a function, not an expression".to_owned();
                    return Err(self
                        .explain(
                            SourceCheckError::Type,
                            SourceCheckCode::MisplacedAttribute,
                            detail,
                            explain::Support::Fix(
                                "write `#unchecked` on the line before the function that does this"
                                    .to_owned(),
                            ),
                        )
                        .at(expression.span_id));
                }
                Expr::Call { callee, arguments } if matches!(&callee.value, Expr::Query { name, .. } if matches!(name.value.as_str(), "size" | "alignment")) =>
                {
                    let value = self.bound_query(callee, arguments)?;
                    // A query that is one number is a constant to whoever records the body. One
                    // over a type parameter (`#size(element)` in `List(element)`) is one number only in the
                    // world checked here, not in every instance, so it is not.
                    let generic = arguments.value.iter().any(|argument| {
                        matches!(&argument.value, Argument::Positional(Spanned { value: Expr::Name(name), .. })
                            if self.proof.generics.contains(&name.as_str()))
                    });
                    if value.lower == value.upper && !generic {
                        self.query_values.push((expression.span_id, value.lower));
                    }
                    values.push(value);
                }
                Expr::Call { callee, .. } if matches!(callee.value, Expr::Query { .. }) => {
                    let detail = "this query is not called with arguments here".to_owned();
                    let support = explain::Support::Fix(
                        "the queries that take a type here are `#size` and `#alignment`".to_owned(),
                    );
                    return Err(self.explain(
                        SourceCheckError::Unsupported,
                        SourceCheckCode::InvalidQuery,
                        detail,
                        support,
                    ));
                }
                // No query has members.
                Expr::Member { base, .. } if matches!(base.value, Expr::Query { .. }) => {
                    let detail = "a query gives one value, which has no fields".to_owned();
                    let support = explain::Support::Fix("remove what follows the dot".to_owned());
                    return Err(self.explain(
                        SourceCheckError::Unsupported,
                        SourceCheckCode::InvalidQuery,
                        detail,
                        support,
                    ));
                }
                Expr::Cast { value, target, .. }
                    if matches!(target.value, Expr::FunctionType { .. }) =>
                {
                    if visited {
                        let code = values
                            .pop()
                            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
                        values.push(self.code_value(code, target)?);
                    } else {
                        self.require_acceptance(expression.span_id, "running bytes as a function")?;
                        self.charge(2)?;
                        pending.push(EvalTask::Expression(expression, expected, true));
                        pending.push(EvalTask::Expression(value, None, false));
                    }
                }
                Expr::Cast { value, target, .. } => {
                    if visited {
                        let value = values
                            .pop()
                            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
                        if let Some(made) = self.memory_cast(expression.span_id, value, target)? {
                            values.push(made);
                            continue;
                        }
                        let target = self.cast_target(target)?;
                        values.push(self.reconstruct(value, target)?);
                    } else if let Some(joined) = self.join_memory(value, target)? {
                        values.push(joined);
                    } else if let Some(emptied) = self.emptied_memory(value, target)? {
                        pending.push(EvalTask::Expression(expression, expected, true));
                        values.push(emptied);
                    } else if let Some(view) = self.view_cast(expression, value, target)? {
                        values.push(view);
                    } else if let Some(address) = self.array_address(value, target)? {
                        values.push(address);
                    } else {
                        self.charge(2)?;
                        pending.push(EvalTask::Expression(expression, expected, true));
                        pending.push(EvalTask::Expression(value, None, false));
                    }
                }
                Expr::Loop(loop_expression) => {
                    self.loop_tasks(
                        expression,
                        loop_expression,
                        expected,
                        visited,
                        &mut pending,
                        &mut values,
                    )?;
                }
                Expr::Sequence(sequence) => {
                    self.sequence_tasks(&sequence.elements, expected, &mut pending)?;
                }
                Expr::Array(array) => {
                    self.array_tasks(
                        expression,
                        array,
                        expected,
                        visited,
                        &mut pending,
                        &mut values,
                    )?;
                }
                Expr::Call { .. } => {
                    self.evaluate_call(expression, expected, visited, &mut pending, &mut values)?;
                }
                Expr::Binary {
                    left,
                    operator,
                    right,
                } if self.dispatches(left, operator.value)? => {
                    let infix =
                        InfixOperator::from_binary(operator.value).expect("guarded infix operator");
                    let plan = self.operator_plan(left, infix)?;
                    if visited {
                        let right_value = values
                            .pop()
                            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
                        let left_value = values
                            .pop()
                            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
                        if let Some((_, passing)) = &plan {
                            self.give_arguments(
                                &[(left, SourceType::Unit), (right, SourceType::Unit)],
                                passing,
                                &[],
                                &[left_value, right_value],
                            )?;
                        }
                        // An open domain with no operator of its own is the number it holds.
                        let open = (infix.arithmetic().is_some() || infix.is_integer_operation())
                            && matches!(left_value.ty, SourceType::Aggregate { .. })
                            && self.is_open_domain(left_value.ty)
                            && self.find_infix(left_value.ty, infix)?.is_none();
                        let (left_value, right_value) = if open {
                            (
                                self.open_number(left_value)?,
                                self.open_number(right_value)?,
                            )
                        } else {
                            (left_value, right_value)
                        };
                        if matches!(left_value.ty, SourceType::Aggregate { .. }) {
                            // A nominal left operand has no built-in arithmetic: its type
                            // must define the operator with `#infix`.
                            let function = self
                                .find_infix(left_value.ty, infix)?
                                .ok_or_else(|| self.no_operator(left_value.ty, infix))?;
                            // An operand the method only borrows must have been a place we
                            // could lend; a computed linear one would simply be lost.
                            if let Some((_, passing)) = &plan {
                                for (operand, value, passing) in [
                                    (left, left_value, passing[0]),
                                    (right, right_value, passing[1]),
                                ] {
                                    let linear = value.owner.is_some_and(|owner| {
                                        !self.proof.owners[owner].unrestricted
                                    });
                                    if passing.borrows()
                                        && linear
                                        && !self.is_lent(operand, passing)?
                                    {
                                        let detail = "this operand is only lent to the operator, so nothing would end it".to_owned();
                                        let support = explain::Support::Fix(
                                            "bind it to a name first, and end it after".to_owned(),
                                        );
                                        return Err(self.explain(
                                            SourceCheckError::Unsupported,
                                            SourceCheckCode::Unconsumed,
                                            detail,
                                            support,
                                        ));
                                    }
                                }
                            }
                            let borrow = self.function_interface(function)?.result_borrow;
                            self.note_lent_call(expression.span_id, borrow)?;
                            values.push(self.apply_call(function, vec![left_value, right_value])?);
                            if let Some((_, passing)) = &plan {
                                for (operand, passing) in [(left, passing[0]), (right, passing[1])]
                                {
                                    if passing == calls::Passing::Mut && self.is_place(operand)? {
                                        self.havoc_place(operand)?;
                                    }
                                }
                            }
                            continue;
                        }
                        // On integers the checker computes only `+ - *` itself.
                        let exact = match infix.arithmetic() {
                            Some(arithmetic) => {
                                self.arithmetic(arithmetic, left_value, right_value)?
                            }
                            // `/ % & | ^ << >>`: checked for their result domain, not recorded.
                            None => {
                                self.integer_operation(infix, left_value, right_value, right)?
                            }
                        };
                        values.push(exact);
                    } else {
                        self.charge(3)?;
                        let mut lend = [false, false];
                        let mut exclusive = [false, false];
                        if let Some((_, passing)) = &plan {
                            self.check_call_borrows(
                                &[(left, SourceType::Unit), (right, SourceType::Unit)],
                                passing,
                            )?;
                            for (index, operand) in [left, right].into_iter().enumerate() {
                                lend[index] = self.is_lent(operand, passing[index])?;
                                exclusive[index] = passing[index] == calls::Passing::Mut;
                            }
                        }
                        pending.push(EvalTask::Expression(expression, expected, true));
                        pending.push(if lend[1] {
                            EvalTask::Borrow(right, exclusive[1])
                        } else {
                            EvalTask::Expression(right, None, false)
                        });
                        pending.push(if lend[0] {
                            EvalTask::Borrow(left, exclusive[0])
                        } else {
                            EvalTask::Expression(left, None, false)
                        });
                    }
                }
                // `'active'` where a union of text cases is expected: that case.
                Expr::Literal(LiteralKind::String, _)
                    if let Some(ty) = self.text_case(expression, expected)? =>
                {
                    self.note_construct(expression, ty);
                    values.push(self.fresh_value(ty)?);
                }
                _ if extents::is_text(expression) => {
                    let ty = self.text_type(expression, None)?;
                    values.push(self.text_elements(expression, ty)?);
                }
                // `.Name`: a case of the expected type, never a name in scope.
                Expr::Case { name, .. } => {
                    let value = self.dotted(|checker| checker.bare_value(name, expected))?;
                    values.push(value);
                }
                Expr::Name(name)
                    if matches!(expected, Some(SourceType::Integer { .. }))
                        && self.is_borrowed_domain_read(name)? =>
                {
                    // Inside a domain's method, a borrowed receiver read as an integer is a
                    // copy of its hidden number, so nothing is moved.
                    values.push(self.borrow_place(expression, false)?);
                }
                Expr::Name(name) if self.number_value(name).is_some() => {
                    // A number type parameter read as a value, inside a method of its type.
                    let number = self
                        .number_value(name)
                        .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
                    values.push(self.scalar_facts(number)?);
                }
                Expr::Name(name) if self.constant_in_scope(name)? => {
                    // A module constant read as a value: the number it evaluated to.
                    let number = self.local(name, expression.span_id)?;
                    values.push(number);
                }
                Expr::Name(name) if !self.proof.names.contains(name) => {
                    values.push(self.bare_value(expression, expected)?);
                }
                Expr::Chain(_) => {
                    self.chain_tasks(expression, 0, expected, &mut pending)?;
                }
                Expr::Conditional(case) => {
                    self.conditional_tasks(
                        expression,
                        case,
                        expected,
                        visited,
                        &mut pending,
                        &mut values,
                    )?;
                }
                Expr::Match(case) => {
                    if visited {
                        let subject = values
                            .pop()
                            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
                        self.match_tasks(case, subject, expected, &mut pending)?;
                    } else {
                        self.charge(2)?;
                        pending.push(EvalTask::Expression(expression, expected, true));
                        pending.push(self.look(&case.subject));
                    }
                }
                Expr::Block(block) => {
                    self.block_tasks(block, expected, &mut pending)?;
                }
                Expr::Group(child) => {
                    self.charge(1)?;
                    pending.push(EvalTask::Expression(child, expected, false));
                }
                Expr::Bind(binding) => {
                    let (declared, loan) = self.local_type(binding)?;
                    self.charge(1)?;
                    let value = &binding
                        .value
                        .as_ref()
                        .ok_or_else(|| self.without_value(binding))?
                        .expression;
                    pending.push(EvalTask::BindView(binding, declared));
                    pending.push(Self::lend_task(value, declared, loan));
                }
                // `level.value` on a union whose variants have values: derived, see `sums.rs`.
                Expr::Member { base, name }
                    if name.value == "value" && self.discriminant_union(base).is_some() =>
                {
                    values.push(self.discriminant_value(base, name)?);
                }
                Expr::Member { .. } if self.bound_target(expression)?.is_some() => {
                    // `value.release` on a value of a bounded type parameter.
                    let (function, types, receiver) = self
                        .bound_target(expression)?
                        .expect("guarded bound target");
                    let site = CallSite {
                        expression,
                        function,
                        receiver,
                        arguments: None,
                        types: Some(types),
                        expected: None,
                    };
                    self.call_tasks(site, visited, &mut pending, &mut values)?;
                }
                // `rest.origin` with `origin(self ref) T: return self.base`: reading the accessor
                // is reading the field, so the number keeps its identity and what is known of it.
                Expr::Member { base, name }
                    if !visited && self.plain_accessor_read(expression, base, name)?.is_some() =>
                {
                    let value = self
                        .plain_accessor_read(expression, base, name)?
                        .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
                    values.push(value);
                }
                Expr::Member { .. } if self.method_target(expression)?.is_some() => {
                    // `p.sum` without parentheses calls a method that takes only `self`.
                    let (function, receiver) = self
                        .method_target(expression)?
                        .expect("guarded method target");
                    let site = CallSite {
                        expression,
                        function,
                        receiver,
                        arguments: None,
                        types: None,
                        expected: None,
                    };
                    self.call_tasks(site, visited, &mut pending, &mut values)?;
                }
                Expr::Member { base, .. } if self.names_union(base)? => {
                    values.push(self.bare_value(expression, expected)?);
                }
                Expr::Member { base, name } if !self.is_place(expression)? => {
                    // The base is computed, not a place: its field cannot be named safely
                    // yet, but a field nobody may name is reported as private first.
                    self.name(name)?;
                    if visited {
                        let base = values
                            .pop()
                            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
                        values.push(self.computed_projection(base, name)?);
                        continue;
                    }
                    if let Some(field) = self.element_field(expression)? {
                        values.push(field);
                        continue;
                    }
                    self.charge(2)?;
                    pending.push(EvalTask::Expression(expression, expected, true));
                    pending.push(EvalTask::Expression(base, None, false));
                }
                Expr::Member { .. } => {
                    // A field read copies; a linear field can only be lent (as an argument
                    // or receiver) or taken out by destructuring its record.
                    let field = self.project_place(expression)?;
                    if field
                        .owner
                        .is_some_and(|owner| !self.proof.owners[owner].unrestricted)
                    {
                        return Err(self.linear_field(expression, field));
                    }
                    values.push(field);
                }
                // `values.[n % 4]`: an index is any number, worked out before the element is read.
                Expr::Select(select) if select.length.is_none() => {
                    if visited {
                        let index = values
                            .pop()
                            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
                        values.push(self.array_select(select, index)?);
                    } else {
                        self.charge(2)?;
                        self.work_out_indexes(&select.base)?;
                        pending.push(EvalTask::Expression(expression, expected, true));
                        pending.push(EvalTask::Expression(&select.index, None, false));
                    }
                }
                Expr::Select(select) if let Some(part) = self.cut_memory(select)? => {
                    values.push(part);
                }
                _ => values.push(self.expression(expression)?),
            }
        }
        if values.len() != 1 {
            return Err(Flaw::unexplained(SourceCheckError::Malformed));
        }
        if let Some(expected) = expected {
            values[0] = self.view_as(values[0], expected)?;
        }
        // A handle is a borrow of an owner someone else holds: it owes nothing itself.
        if let Some(owner) = values[0].owner
            && values[0].borrow.is_none()
        {
            self.obligate(owner);
        }
        Ok(values[0])
    }

    fn evaluate_call(
        &mut self,
        expression: &'a Expression,
        expected: Option<SourceType>,
        visited: bool,
        pending: &mut Vec<EvalTask<'a>>,
        values: &mut Vec<Value>,
    ) -> Result<()> {
        let Expr::Call { callee, arguments } = &expression.value else {
            unreachable!("evaluate_call is scheduled only for calls");
        };
        // `.Name(...)`: a case of the expected type built with its payload, never a call.
        if let Expr::Case { name, .. } = &callee.value {
            return self.dotted(|checker| {
                checker.construct_tasks(
                    expression, name, arguments, expected, visited, pending, values,
                )
            });
        }
        if let Some(id) = self.local_function(callee)? {
            return self.indirect_call_tasks(expression, id, arguments, visited, pending, values);
        }
        let target = if let Some(function) = self.call_target(callee)? {
            Some((function, None, None))
        } else if let Some((function, types, receiver)) = self.bound_target(callee)? {
            Some((function, Some(types), receiver))
        } else if let Some((function, types)) = self.applied_target(callee)? {
            Some((function, Some(types), None))
        } else {
            let method = self.method_target(callee)?;
            method.map(|(function, receiver)| (function, None, receiver))
        };
        if let Some((function, types, receiver)) = target {
            let site = CallSite {
                expression,
                function,
                receiver,
                arguments: Some(arguments),
                types,
                expected,
            };
            return self.call_tasks(site, visited, pending, values);
        }
        self.require_method(callee)?;
        self.construct_tasks(
            expression, callee, arguments, expected, visited, pending, values,
        )
    }

    /// `Type(...)`, `Union.Variant(...)` or a case of the expected type built with its payload.
    #[allow(clippy::too_many_arguments)]
    fn construct_tasks(
        &mut self,
        expression: &'a Expression,
        callee: &'a Expression,
        arguments: &'a Spanned<Vec<Spanned<Argument>>>,
        expected: Option<SourceType>,
        visited: bool,
        pending: &mut Vec<EvalTask<'a>>,
        values: &mut Vec<Value>,
    ) -> Result<()> {
        let (schema, context) = self.constructor_type(callee, expected)?;
        // `Union.Variant` with no fields is a value, not something to call.
        if matches!(callee.value, Expr::Member { .. })
            && self.module.layouts[schema].schema.fields.is_empty()
        {
            let detail = format!(
                "`{}` has no fields, so it is not called",
                self.module.layouts[schema].schema.name
            );
            let support = explain::Support::Fix("write it without the parentheses".to_owned());
            return Err(self.explain(
                SourceCheckError::Type,
                SourceCheckCode::NotCallable,
                detail,
                support,
            ));
        }
        self.schema_access(schema)?;
        if visited {
            let count = arguments.value.len();
            if values.len() < count {
                return Err(Flaw::unexplained(SourceCheckError::Malformed));
            }
            let actual = values.split_off(values.len() - count);
            let packed = self.pack(schema, context, arguments, actual)?;
            self.note_construct(expression, packed.ty);
            values.push(packed);
        } else {
            self.constructor_tasks(expression, schema, context, arguments, pending)?;
        }
        Ok(())
    }

    /// `element.release(value)` where `element` is a type parameter bound to a trait that
    /// declares `release`: the call's function, and the types it is generic over (`Self` first).
    fn bound_target(
        &mut self,
        callee: &'a Expression,
    ) -> Result<Option<(usize, Vec<SourceType>, Option<&'a Expression>)>> {
        let Expr::Member { base, name } = &callee.value else {
            return Ok(None);
        };
        if self.proof.bounds.is_empty() {
            return Ok(None);
        }
        // `element.release(value)` names the type; `value.release()` is a value of that type;
        // `self.inner.release` is a field whose type is the parameter.
        let (index, receiver) = match &base.value {
            Expr::Name(head) => match self.local_position(head)? {
                Some(position) => {
                    let SourceType::Generic { index } = self.proof.names[position].1.ty else {
                        return Ok(None);
                    };
                    (index as usize, Some(&**base))
                }
                None => {
                    let Some(index) = self
                        .proof
                        .generics
                        .iter()
                        .position(|name| *name == head.as_str())
                    else {
                        return Ok(None);
                    };
                    (index, None)
                }
            },
            Expr::Member { base: owner, .. }
                if !self.names_union(owner)? && self.is_place(base)? =>
            {
                let field = match self.project_place(base) {
                    Ok(field) => field,
                    Err(Flaw {
                        kind: SourceCheckError::UnknownName,
                        ..
                    }) => return Ok(None),
                    Err(error) => return Err(error),
                };
                let SourceType::Generic { index } = field.ty else {
                    return Ok(None);
                };
                (index as usize, Some(&**base))
            }
            _ => return Ok(None),
        };
        self.charge(self.proof.bounds.len())?;
        for (generic, bound) in self.proof.bounds.clone() {
            if generic as usize != index {
                continue;
            }
            let (trait_name, arguments): (&str, &[Spanned<Argument>]) = match &bound.value {
                Expr::Name(trait_name) => (trait_name.as_str(), &[]),
                Expr::Call { callee, arguments } => match &callee.value {
                    Expr::Name(trait_name) => (trait_name.as_str(), arguments.value.as_slice()),
                    _ => continue,
                },
                _ => continue,
            };
            let Some(function) = self.named_method(trait_name, name)? else {
                continue;
            };
            self.name(name)?;
            let scope: Vec<_> = self
                .proof
                .generics
                .iter()
                .enumerate()
                .map(|(position, name)| {
                    (
                        *name,
                        SourceType::Generic {
                            index: position as u32,
                        },
                    )
                })
                .collect();
            let mut types = vec![SourceType::Generic {
                index: index as u32,
            }];
            for argument in arguments {
                let Argument::Positional(written) = &argument.value else {
                    return Err(self.type_argument_wanted(SourceCheckError::Type, argument.span_id));
                };
                types.push(self.resolve_type(written, &scope)?);
            }
            return Ok(Some((function, types, receiver)));
        }
        Ok(None)
    }

    pub(super) fn constructor_type(
        &mut self,
        callee: &'a Expression,
        expected: Option<SourceType>,
    ) -> Result<(usize, Option<SourceType>)> {
        let Expr::Name(name) = &callee.value else {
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
            let ty = self.resolve_type(callee, &scope)?;
            let SourceType::Aggregate { id } = ty else {
                return Err(self
                    .miswritten(
                        SourceCheckError::Type,
                        SourceCheckCode::NotCallable,
                        "this is neither a function nor a type, so it is not called",
                        "remove the `(...)`, or call something by its name",
                    )
                    .at(callee.span_id));
            };
            let schema = self.module.instances[id as usize].schema();
            // `Slot.Full(x)` on a generic union: the variant of the expected `Slot(Scalar)`.
            if !self.module.layouts[schema].schema.parameters.is_empty() {
                let found = match expected {
                    // `Maybe(Point).None` names its instance; `Slot.Full` leaves it to the sum.
                    Some(SourceType::Sum { id: sum }) => {
                        let variants = self.sum_variants(sum)?;
                        let exact = qualified_instance(callee) && variants.contains(&ty);
                        if exact {
                            Some(ty)
                        } else {
                            variants.into_iter().find(|variant| {
                                matches!(variant, SourceType::Aggregate { id } if self.module.instances[*id as usize].schema() == schema)
                            })
                        }
                    }
                    Some(variant) if qualified_instance(callee) && variant == ty => Some(ty),
                    // The second visit is given the variant itself.
                    Some(variant @ SourceType::Aggregate { id })
                        if self.module.instances[id as usize].schema() == schema =>
                    {
                        Some(variant)
                    }
                    _ => None,
                };
                let Some(variant) = found else {
                    let written = self.module.layouts[schema].schema.name.clone();
                    let detail = format!(
                        "`{written}` is a variant of a generic union and nothing says which instance is meant"
                    );
                    let fix = format!(
                        "write the expected type (a typed binding or a result type such as `{}(...)`)",
                        written.split('.').next().unwrap_or(&written)
                    );
                    let support = explain::Support::Fix(fix);
                    return Err(self.explain(
                        SourceCheckError::Type,
                        SourceCheckCode::CannotInferType,
                        detail,
                        support,
                    ));
                };
                return Ok((schema, Some(variant)));
            }
            return Ok((schema, Some(ty)));
        };
        self.check_constructor_scope(name)?;
        // Inside a type's methods, `Self(...)` builds the receiver type itself.
        if name == "Self"
            && let Some(receiver @ SourceType::Aggregate { id }) = self.proof.receiver
        {
            return Ok((self.module.instances[id as usize].schema(), Some(receiver)));
        }
        // Where a sum is expected, a bare name is that sum's variant of the name.
        let alternatives = match expected {
            Some(SourceType::Sum { id }) => Some(self.sum_variants(id)?),
            _ => None,
        };
        // The second visit of a call is given the variant itself as the expected type.
        let named_by_expected = match expected {
            Some(SourceType::Aggregate { id }) => {
                let schema = self.module.instances[id as usize].schema();
                let written = self.module.layouts[schema].schema.name.as_str();
                (written.contains('.') && written.rsplit('.').next() == Some(name.as_str()))
                    .then_some(schema)
            }
            _ => None,
        };
        let schema = match (&alternatives, named_by_expected) {
            (_, Some(schema)) => schema,
            (Some(variants), None) => {
                let schema = self.resolve_variant(variants, name)?;
                let dotted = self.dotted_use;
                self.dotted_case(schema, dotted, name)?;
                schema
            }
            (None, None) => match self.schema(name) {
                Err(Flaw {
                    kind: SourceCheckError::UnknownName,
                    ..
                }) if self
                    .module
                    .union_variants
                    .iter()
                    .any(|(_, variant, _)| variant == name) =>
                {
                    let unions: Vec<String> = self
                        .module
                        .union_variants
                        .iter()
                        .filter(|(_, variant, _)| variant == name)
                        .map(|(owner, _, _)| self.module.schemas[*owner].name.value.clone())
                        .collect();
                    let detail = format!(
                        "`{name}` is a variant of `{}`, not a name of the module, and nothing says which union is expected here",
                        unions.join("` or `"),
                    );
                    let fix = format!(
                        "write the expected type (a typed binding, a parameter or a result type) or `{}.{name}`",
                        unions[0]
                    );
                    let support = explain::Support::Fix(fix);
                    return Err(self.explain(
                        SourceCheckError::UnknownName,
                        SourceCheckCode::CannotInferType,
                        detail,
                        support,
                    ));
                }
                Err(Flaw {
                    kind: SourceCheckError::UnknownName,
                    ..
                }) => {
                    return Err(self.unknown(name).at(callee.span_id));
                }
                other => other?,
            },
        };
        if !self.module.layouts[schema].schema.variants.is_empty() {
            let detail = format!(
                "`{}` is a union, which is made as one of its cases",
                self.module.layouts[schema].schema.name
            );
            let support = explain::Support::Fix("write the case, as in `.Case(...)`".to_owned());
            return Err(self.explain(
                SourceCheckError::Type,
                SourceCheckCode::NotAValue,
                detail,
                support,
            ));
        }
        // Of several instances of the case (a union made of an instance of itself), the union's
        // own: the one made with the union's own arguments.
        let own_arguments = match expected {
            Some(SourceType::Sum { id }) => self.module.instances[id as usize].arguments.clone(),
            _ => Vec::new(),
        };
        let expected = match alternatives {
            Some(variants) => {
                let named: Vec<SourceType> = variants
                    .into_iter()
                    .filter(|ty| {
                        matches!(ty, SourceType::Aggregate { id } if self.module.instances[*id as usize].schema() == schema)
                    })
                    .collect();
                named
                    .iter()
                    .find(|ty| matches!(ty, SourceType::Aggregate { id } if self.module.instances[*id as usize].arguments == own_arguments))
                    .or(named.first())
                    .copied()
            }
            None => expected,
        };
        let context = match expected {
            Some(SourceType::Aggregate { id })
                if self.module.instances[id as usize].schema() == schema =>
            {
                expected
            }
            _ => None,
        };
        Ok((schema, context))
    }

    fn constructor_tasks(
        &mut self,
        expression: &'a Expression,
        schema: usize,
        context: Option<SourceType>,
        arguments: &'a Spanned<Vec<Spanned<Argument>>>,
        pending: &mut Vec<EvalTask<'a>>,
    ) -> Result<()> {
        let resolved = self
            .constructor_arguments(schema, arguments)
            .map_err(|error| self.wrong_fields(error, schema, arguments))?;
        // A record without type parameters has one instance, so its field domains are
        // known where no type is expected: a wrapping field needs to know it is one.
        let context = match context {
            None if self.module.layouts[schema].schema.parameters.is_empty() => {
                Some(self.instance(schema, Vec::new())?)
            }
            // A generic record with no expected type: its arguments may be read from the payload
            // of a variant given to one of its fields (`Buffer(target: Full(n), rest: Empty)`).
            None if !self.is_declared_variant(schema) => {
                self.infer_from_variant_payloads(schema, &resolved)?
            }
            other => other,
        };
        let types = match context {
            Some(SourceType::Aggregate { id }) => Some(self.instance_fields(id)?),
            _ => None,
        };
        self.charge(resolved.len() + 1)?;
        pending.push(EvalTask::Expression(expression, context, true));
        // Resolve fields by name, but evaluate values in their written order.
        for (index, value) in resolved.into_iter().rev() {
            let expected = types.as_ref().map(|types| types[index]);
            // A `ref`/`mut` field is given a handle, never a value.
            if let Some(kind) = self.module.layouts[schema].schema.fields[index].borrow {
                pending.push(EvalTask::Handle(
                    value,
                    expected,
                    kind == BorrowKind::Exclusive,
                ));
                continue;
            }
            pending.push(EvalTask::Expression(value, expected, false));
        }
        Ok(())
    }

    /// The instance of the generic record `schema` that the variants given to its fields imply:
    /// a field `target Slot(element)` given `Full(n)` binds `element` to the type of the local `n`.
    /// `None` unless every parameter is bound this way.
    fn infer_from_variant_payloads(
        &mut self,
        schema: usize,
        resolved: &[(usize, &'a Expression)],
    ) -> Result<Option<SourceType>> {
        let count = self.module.layouts[schema].schema.parameters.len();
        let mut bound: Vec<Option<SourceType>> = vec![None; count];
        for (index, value) in resolved {
            let Expr::Call { callee, arguments } = &value.value else {
                continue;
            };
            let variant = match &callee.value {
                Expr::Name(variant) => variant,
                Expr::Case { name, .. } => match &name.value {
                    Expr::Name(variant) => variant,
                    _ => continue,
                },
                _ => continue,
            };
            let [first] = arguments.value.as_slice() else {
                continue;
            };
            let Argument::Positional(payload) = &first.value else {
                continue;
            };
            let Expr::Name(local) = &payload.value else {
                continue;
            };
            let SourceType::Sum { id } = self.module.layouts[schema].schema.fields[*index].ty
            else {
                continue;
            };
            let union = self.module.instances[id as usize].schema();
            let union_arguments = self.module.instances[id as usize].arguments.clone();
            let Some(layout) = self
                .module
                .union_variants
                .iter()
                .find(|(owner, name, _)| {
                    self.module.layouts[*owner].schema.name
                        == self.module.layouts[union].schema.name
                        && name == variant
                })
                .map(|(_, _, layout)| *layout)
            else {
                continue;
            };
            let Some(field) = self.module.layouts[layout].schema.fields.first() else {
                continue;
            };
            let SourceType::Generic { index: parameter } = field.ty else {
                continue;
            };
            let Some(SourceType::Generic { index: slot }) =
                union_arguments.get(parameter as usize).copied()
            else {
                continue;
            };
            let Some(position) = self.local_position(local)? else {
                continue;
            };
            let ty = self.proof.names[position].1.ty;
            if let Some(entry) = bound.get_mut(slot as usize) {
                entry.get_or_insert(ty);
            }
        }
        let Some(arguments) = bound.into_iter().collect::<Option<Vec<_>>>() else {
            return Ok(None);
        };
        Ok(Some(self.instance(schema, arguments)?))
    }

    fn constructor_arguments(
        &mut self,
        schema: usize,
        arguments: &'a Spanned<Vec<Spanned<Argument>>>,
    ) -> Result<Vec<(usize, &'a Expression)>> {
        let count = self.module.layouts[schema].schema.fields.len();
        let given = arguments.value.len();
        if count != given {
            let owner = &self.module.layouts[schema].schema.name;
            let holds = explain::counted(count, "value");
            let message = format!("`{owner}` holds {holds}, and {given} are given");
            let fix = format!("give it {holds}");
            return Err(self.miswritten(
                SourceCheckError::Type,
                SourceCheckCode::WrongFields,
                message,
                fix,
            ));
        }
        self.charge_product(count, 2)?;
        let mut seen = vec![false; count];
        let mut resolved = Vec::new();
        for (position, argument) in arguments.value.iter().enumerate() {
            let (index, value) = self.constructor_argument(schema, argument, position)?;
            if seen[index] {
                return Err(Flaw::unexplained(SourceCheckError::Type));
            }
            seen[index] = true;
            resolved.push((index, value));
        }
        Ok(resolved)
    }

    fn constructor_argument(
        &mut self,
        schema: usize,
        argument: &'a Spanned<Argument>,
        position: usize,
    ) -> Result<(usize, &'a Expression)> {
        let (name, value) = match &argument.value {
            Argument::Named { name, value } => (self.name(name)?, value),
            // `name Type` declares a field; it is not a value.
            Argument::Typed { .. } => {
                return Err(self
                    .miswritten(
                        SourceCheckError::Type,
                        SourceCheckCode::WrongFields,
                        "this declares a field, and a value is wanted here",
                        "write the value as `field: value`",
                    )
                    .at(argument.span_id));
            }
            Argument::Positional(value) => {
                // The one payload of a variant a union declares needs no label.
                let fields = &self.module.layouts[schema].schema.fields;
                if fields.len() == 1 && fields[0].name.is_empty() {
                    return Ok((0, value));
                }
                let names: Vec<&str> = fields.iter().map(|field| field.name.as_str()).collect();
                if position == 0
                    && self.is_declared_variant(schema)
                    && super::sums::leads_payload(&names, &value.value)
                {
                    return Ok((0, value));
                }
                let Expr::Name(name) = &value.value else {
                    return Err(self
                        .miswritten(
                            SourceCheckError::Type,
                            SourceCheckCode::WrongFields,
                            "a value is given to a field by its name",
                            "write it as `field: value`",
                        )
                        .at(argument.span_id));
                };
                (name.as_str(), value)
            }
        };
        self.charge_product(
            self.module.layouts[schema].schema.fields.len(),
            name.len() + 1,
        )?;
        let index = self.module.layouts[schema]
            .schema
            .fields
            .iter()
            .position(|field| field.name == name)
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
        Ok((index, value))
    }

    fn pack(
        &mut self,
        schema: usize,
        context: Option<SourceType>,
        arguments: &'a Spanned<Vec<Spanned<Argument>>>,
        actual: Vec<Value>,
    ) -> Result<Value> {
        let resolved = self.constructor_arguments(schema, arguments)?;
        let indices = resolved.iter().map(|(index, _)| *index).collect();
        self.pack_indexed(schema, context, indices, actual)
            .map_err(|error| self.field_misfit(error, schema, &resolved))
    }

    /// Build the record `schema` from `actual`, the value of field `indices[i]` being `actual[i]`.
    pub(super) fn pack_indexed(
        &mut self,
        schema: usize,
        context: Option<SourceType>,
        indices: Vec<usize>,
        actual: Vec<Value>,
    ) -> Result<Value> {
        let count = self.module.layouts[schema].schema.fields.len();
        if actual.len() != indices.len() {
            return Err(Flaw::unexplained(SourceCheckError::Malformed));
        }
        self.charge(count)?;
        let mut ordered = vec![None; count];
        for (index, value) in indices.into_iter().zip(actual) {
            if ordered[index].replace(value).is_some() {
                return Err(Flaw::unexplained(SourceCheckError::Type));
            }
        }
        self.charge(ordered.len())?;
        let mut children = ordered
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
        let ty = self.infer_instance(schema, context, &children)?;
        let SourceType::Aggregate { id } = ty else {
            return Err(Flaw::unexplained(SourceCheckError::Type));
        };
        let typed = self.instance_fields(id)?;
        for (index, (expected, value)) in typed.iter().zip(&mut children).enumerate() {
            *value = self
                .view_as(*value, *expected)
                .map_err(|flaw| flaw.of_field(index))?;
        }
        self.owns_its_memory(schema, &children)?;
        self.lengths_agree(schema, &children)?;
        self.field_requirements(id, &mut children, false)?;
        for value in &children {
            // A handle moves into the view; the place it borrows is not consumed with it.
            if value.borrow.is_none() {
                self.release(*value)?;
            }
        }
        let value = self.fresh_value(ty)?;
        let owner = value
            .owner
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
        self.proof.owners[owner].children = children;
        self.proof.owners[owner].materialized = true;
        self.obligate(owner);
        Ok(value)
    }

    fn infer_instance(
        &mut self,
        schema: usize,
        context: Option<SourceType>,
        children: &[Value],
    ) -> Result<SourceType> {
        if let Some(ty) = context {
            return Ok(ty);
        }
        let count = self.module.layouts[schema].schema.parameters.len();
        self.charge(count + children.len())?;
        let mut arguments = vec![None; count];
        for (index, value) in children.iter().enumerate() {
            let template = self.module.layouts[schema].schema.fields[index].ty;
            // Closed fields need no inference. Packing validates their active
            // values afterward, just as it does with an explicit type context.
            if self.needs_inference(template)? {
                let actual = value
                    .sum
                    .map(|id| SourceType::Sum { id })
                    .or(value.structural)
                    .unwrap_or(value.ty);
                self.infer_argument(template, actual, &mut arguments)?;
            }
        }
        self.charge(arguments.len())?;
        let arguments = arguments
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| {
                self.miswritten(
                    SourceCheckError::Type,
                    SourceCheckCode::CannotInferType,
                    format!(
                        "the fields given do not say which `{}` this is",
                        self.module.layouts[schema].schema.name
                    ),
                    "write the type where the value is bound or returned",
                )
            })?;
        self.instance(schema, arguments)
    }

    fn needs_inference(&mut self, root: SourceType) -> Result<bool> {
        self.charge(1)?;
        let mut pending = vec![root];
        while let Some(ty) = pending.pop() {
            self.charge(1)?;
            match ty {
                SourceType::Generic { .. } => return Ok(true),
                SourceType::Aggregate { id }
                | SourceType::Sum { id }
                | SourceType::Array { id }
                | SourceType::Sequence { id }
                | SourceType::Function { id } => {
                    self.charge(self.module.instances[id as usize].arguments.len())?;
                    pending.extend_from_slice(&self.module.instances[id as usize].arguments);
                }
                SourceType::Integer { .. } | SourceType::Unit => {}
            }
        }
        Ok(false)
    }

    pub(super) fn infer_argument(
        &mut self,
        template: SourceType,
        actual: SourceType,
        arguments: &mut [Option<SourceType>],
    ) -> Result<()> {
        self.charge(1)?;
        let mut pending = vec![(template, actual)];
        while let Some((template, actual)) = pending.pop() {
            self.charge(1)?;
            match (template, actual) {
                (SourceType::Generic { index }, actual) => {
                    let slot = arguments
                        .get_mut(index as usize)
                        .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
                    if let Some(previous) = slot {
                        if *previous != actual {
                            return Err(self.miswritten(
                                SourceCheckError::Type,
                                SourceCheckCode::CannotInferType,
                                format!(
                                    "one type parameter is {} in one field and {} in another",
                                    self.type_phrase(*previous),
                                    self.type_phrase(actual)
                                ),
                                "give both the same type",
                            ));
                        }
                    } else {
                        *slot = Some(actual);
                    }
                }
                // `[element; capacity]` against a constant-extent array: the number is its length.
                (SourceType::Array { id: left }, SourceType::Array { id: right })
                    if self.module.instances[left as usize].head
                        == CheckedSourceInstanceHead::Sized
                        && matches!(
                            self.module.instances[right as usize].head,
                            CheckedSourceInstanceHead::Array { .. }
                        ) =>
                {
                    let CheckedSourceInstanceHead::Array { extent } =
                        self.module.instances[right as usize].head
                    else {
                        unreachable!("guarded constant-extent head");
                    };
                    let number = SourceType::Integer {
                        lower: I256::from(extent),
                        upper: I256::from(extent),
                    };
                    let template_arguments = self.module.instances[left as usize].arguments.clone();
                    let element = self.module.instances[right as usize].arguments[0];
                    pending.push((template_arguments[1], number));
                    pending.push((template_arguments[0], element));
                }
                (SourceType::Aggregate { id: left }, SourceType::Aggregate { id: right })
                | (SourceType::Sum { id: left }, SourceType::Sum { id: right })
                | (SourceType::Array { id: left }, SourceType::Array { id: right })
                | (SourceType::Sequence { id: left }, SourceType::Sequence { id: right })
                | (SourceType::Function { id: left }, SourceType::Function { id: right }) => {
                    let left = left as usize;
                    let right = right as usize;
                    if self.module.instances[left].head != self.module.instances[right].head {
                        if matches!(template, SourceType::Sum { .. })
                            && matches!(actual, SourceType::Sum { .. })
                        {
                            for variant in self.sum_variants(right as u32)? {
                                pending.push((template, variant));
                            }
                            continue;
                        }
                        return Err(Flaw::unexplained(SourceCheckError::Type));
                    }
                    let count = self.module.instances[left].arguments.len();
                    if count != self.module.instances[right].arguments.len() {
                        return Err(Flaw::unexplained(SourceCheckError::Type));
                    }
                    self.charge(count)?;
                    pending.extend(
                        self.module.instances[left]
                            .arguments
                            .iter()
                            .copied()
                            .zip(self.module.instances[right].arguments.iter().copied()),
                    );
                }
                (SourceType::Sum { id }, SourceType::Aggregate { id: actual_id }) => {
                    let head = self.module.instances[actual_id as usize].schema();
                    let variant = self.sum_variants(id)?.into_iter().find(|ty| {
                        matches!(ty, SourceType::Aggregate { id } if self.module.instances[*id as usize].schema() == head)
                    }).ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
                    pending.push((variant, actual));
                }
                _ => self.compatible(template, actual)?,
            }
        }
        Ok(())
    }
}

impl<'a> Checker<'a> {
    pub(super) fn schema_access(&mut self, schema: usize) -> Result<()> {
        let fields = &self.module.layouts[schema].schema.fields;
        self.charge(fields.len())?;
        if schema >= self.module.schemas.len() {
            let fields = &self.module.layouts[schema].schema.fields;
            if let Some(field) = fields.iter().find(|field| field.private) {
                return Err(self.private(schema, &field.name));
            }
        }
        Ok(())
    }

    /// Whether `base` is the name of a union rather than a value in scope, so that
    /// `base.Variant` is a variant and not a field.
    pub(super) fn names_union(&mut self, base: &'a Expression) -> Result<bool> {
        // `Maybe(Point)`: an instance of a union.
        let base = match &base.value {
            Expr::Call { callee, .. } => callee,
            _ => base,
        };
        let Expr::Name(name) = &base.value else {
            return Ok(false);
        };
        if self.local_position(name)?.is_some() || self.proof.generics.contains(&name.as_str()) {
            return Ok(false);
        }
        let Some(schema) = self.lookup_symbol(name, false)? else {
            return Ok(false);
        };
        let layout = &self.module.layouts[schema].schema;
        Ok(!layout.variants.is_empty()
            || self
                .module
                .union_variants
                .iter()
                .any(|(u, _, _)| *u == schema))
    }

    pub(super) fn check_constructor_scope(&mut self, name: &str) -> Result<()> {
        self.charge(self.proof.generics.len())?;
        let what = if self.local_position(name)?.is_some() {
            "value"
        } else if self.proof.generics.contains(&name) {
            "type parameter"
        } else {
            return Ok(());
        };
        let detail = format!("`{name}` is a {what} here, not a function or a type");
        let support = self.declared_at(name);
        Err(self.explain_type(SourceCheckCode::NotCallable, detail, support))
    }

    /// A method of a generic type that takes `self` is generic over the type's parameters:
    /// they come first, ahead of the written ones, and are read from the receiver at a call.
    pub(super) fn implicit_type_parameters(&mut self, binding: &'a Binding) -> Result<()> {
        // A trait's bodiless method is generic over `Self` and the trait's own parameters.
        if let Some(declaration) = self.proof.abstract_trait {
            self.proof.generics.push("Self");
            self.proof.parameter_roles.push(calls::Parameter::Type);
            self.proof.parameter_passing.push(calls::Passing::Owner);
            if let Some(parameters) = declaration.parameters.as_ref() {
                self.charge(parameters.value.len())?;
                for parameter in &parameters.value {
                    self.proof
                        .generics
                        .push(parameter.value.name.value.as_str());
                    self.proof.parameter_roles.push(calls::Parameter::Type);
                    self.proof.parameter_passing.push(calls::Passing::Owner);
                }
            }
            return Ok(());
        }
        let Some(schema) = self.proof.receiver_schema else {
            return Ok(());
        };
        if !declarations::takes_self(binding) && numbers::writes_type_parameters(binding) {
            return Ok(());
        }
        // Method bodies use the names the `has` block of the type writes.
        let declaration =
            self.module.schema_domain_has[schema].unwrap_or(self.module.schemas[schema]);
        let Some(parameters) = declaration.parameters.as_ref() else {
            return Ok(());
        };
        self.charge(parameters.value.len())?;
        let first = self.proof.generics.len();
        for parameter in &parameters.value {
            let index = self.proof.generics.len() as u32;
            // `Copied(element has Release)`: calls on `element` need the trait it names.
            if let Some(Spanned {
                value: Annotation::Bound { bound, .. },
                ..
            }) = &parameter.value.annotation
            {
                self.proof.bounds.push((index, bound));
            }
            self.proof
                .generics
                .push(parameter.value.name.value.as_str());
            self.proof.parameter_roles.push(calls::Parameter::Type);
            self.proof.parameter_passing.push(calls::Passing::Owner);
        }
        self.declare_numbers(schema, first)?;
        Ok(())
    }

    pub(super) fn checked_type_parameters(&mut self) -> Result<Vec<String>> {
        self.charge(self.proof.generics.len())?;
        let mut output = Vec::new();
        for index in 0..self.proof.generics.len() {
            self.charge(self.proof.generics[index].len())?;
            output.push(self.proof.generics[index].to_owned());
        }
        Ok(output)
    }
}

/// The trait a bound names: `Release`, or `Add` in `Add(Result)`.
pub(super) fn bound_trait_name(bound: &Expression) -> Option<&str> {
    match &bound.value {
        Expr::Name(name) => Some(name.as_str()),
        Expr::Call { callee, .. } => match &callee.value {
            Expr::Name(name) => Some(name.as_str()),
            _ => None,
        },
        _ => None,
    }
}

impl<'a> Checker<'a> {
    /// The field a plain accessor of a local type returns, read from the place `base`, when
    /// `base.name` is such an accessor and the field is a number or unrestricted. `None` leaves
    /// the expression to the ordinary call.
    pub(super) fn plain_accessor_read(
        &mut self,
        expression: &'a Expression,
        base: &'a Expression,
        name: &'a Name,
    ) -> Result<Option<Value>> {
        if self.plain_accessors.is_empty() || !self.is_place(base)? {
            return Ok(None);
        }
        let Some((function, _)) = self.method_target(expression)? else {
            return Ok(None);
        };
        self.charge(self.module.function_names.len() + self.plain_accessors.len())?;
        let Some((qualified, _)) = self
            .module
            .function_names
            .iter()
            .find(|(_, index)| *index == function)
            .cloned()
        else {
            return Ok(None);
        };
        let Some((owner, _)) = qualified.rsplit_once('.') else {
            return Ok(None);
        };
        if !self
            .plain_accessors
            .iter()
            .any(|(type_name, method)| type_name == owner && *method == name.value)
        {
            return Ok(None);
        }
        let parent = self.project_place(base)?;
        // By the accessor's name: the projection reads the field it returns, private or not.
        // Anything that does not resolve that way stays an ordinary call.
        let child = match self.projection_value(parent, name) {
            Ok(child) => child,
            Err(Flaw {
                kind: SourceCheckError::Budget,
                ..
            }) => return Err(Flaw::unexplained(SourceCheckError::Budget)),
            Err(_) => return Ok(None),
        };
        let copyable = matches!(child.ty, SourceType::Integer { .. })
            || child
                .owner
                .is_some_and(|owner| self.proof.owners[owner].unrestricted);
        if !copyable {
            return Ok(None);
        }
        Ok(Some(self.scalar_facts(child)?))
    }
}

/// Whether `callee` names a case of one instance of its union (`Maybe(Point).None`).
fn qualified_instance(callee: &Expression) -> bool {
    matches!(&callee.value, Expr::Member { base, .. } if matches!(base.value, Expr::Call { .. }))
}
