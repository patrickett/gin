//! The type instances a module keeps: those its interface names first, then those only its
//! bodies use. Types, functions and bodies are renumbered from one module's instances to
//! another's.
use super::*;

impl<'a> Checker<'a> {
    /// Keep the instances this module's interface names, then after them those only its bodies
    /// name; returns how many the interface has. Every other instance is dropped.
    pub(super) fn compact_instances(&mut self) -> Result<usize> {
        let mut pending = self.interface_types()?;
        pending.extend(self.module.aliases.iter().filter_map(|alias| alias.ty));
        self.charge_product(self.module.instances.len(), 3)?;
        let mut interface = vec![false; self.module.instances.len()];
        self.mark_instances(pending, &mut interface)?;
        let mut used = interface.clone();
        let pending = self.body_types()?;
        self.mark_instances(pending, &mut used)?;
        interface.resize(used.len(), false);
        // Each type was held to its claims when it was named; until the layouts are renumbered
        // too, they speak of other types.
        self.claims_known = false;
        // Instances are interned after their argument instances. This is an
        // iterative topological remap, not a recursive clone of a type tree.
        let mut types = vec![SourceType::Unit; self.module.instances.len()];
        self.module.instance_index.clear();
        self.module.substitutions.clear();
        let instances = std::mem::take(&mut self.module.instances);
        let mut interface_count = 0;
        for in_interface in [true, false] {
            for (index, instance) in instances.iter().enumerate() {
                if !used[index] || interface[index] != in_interface {
                    continue;
                }
                self.charge(instance.arguments.len() + 1)?;
                let arguments = instance
                    .arguments
                    .iter()
                    .map(|argument| remap_type(*argument, &types))
                    .collect();
                types[index] = self.intern_instance(instance.head, arguments)?;
            }
            if in_interface {
                interface_count = self.module.instances.len();
            }
        }
        for alias in &mut self.module.aliases {
            alias.ty = alias.ty.map(|ty| remap_type(ty, &types));
        }
        for layout in &mut self.module.layouts {
            prepay(&mut self.remaining, layout.schema.fields.len())?;
            for field in &mut layout.schema.fields {
                field.ty = remap_type(field.ty, &types);
            }
            prepay(&mut self.remaining, layout.schema.variants.len())?;
            for variant in &mut layout.schema.variants {
                *variant = remap_type(*variant, &types);
            }
        }
        for function in self.module.functions.iter_mut().flatten() {
            prepay_function_types(function, &mut self.remaining)?;
            let function = Rc::get_mut(function)
                .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
            remap_function(function, &types, None);
        }
        Ok(interface_count)
    }

    /// Mark in `used` every instance `pending` reaches through arguments and own cases.
    fn mark_instances(&mut self, mut pending: Vec<SourceType>, used: &mut Vec<bool>) -> Result<()> {
        while let Some(ty) = pending.pop() {
            self.charge(1)?;
            let (SourceType::Aggregate { id }
            | SourceType::Sum { id }
            | SourceType::Array { id }
            | SourceType::Sequence { id }
            | SourceType::Function { id }) = ty
            else {
                continue;
            };
            if used[id as usize] {
                continue;
            }
            used[id as usize] = true;
            let count = self.module.instances[id as usize].arguments.len();
            self.charge(count)?;
            pending.extend_from_slice(&self.module.instances[id as usize].arguments);
            // A union instance's own cases are part of it, though no argument names them; a
            // union made with no arguments has its cases as declared types already.
            if let SourceType::Sum { .. } = ty
                && count > 0
            {
                pending.extend(self.instance_own_cases(ty)?);
                used.resize(self.module.instances.len(), false);
            }
        }
        Ok(())
    }

    /// The types this module's own bodies give their nodes and arms. An imported body is
    /// lowered against its own module's instances, so its types are not counted here.
    fn body_types(&mut self) -> Result<Vec<SourceType>> {
        let own = self.module.functions.len() - self.module.imported.len();
        let mut types = Vec::new();
        for function in self.module.functions[..own].iter().flatten() {
            let Some(body) = &function.body else {
                continue;
            };
            prepay(&mut self.remaining, body.expressions.len())?;
            types.extend(generic_arguments(body));
            for expr in body.expressions.iter() {
                types.push(expr.ty);
                if let CheckedSourceBodyKind::Match { arms, .. } = &expr.kind {
                    types.extend(arms.iter().map(|arm| arm.case));
                }
            }
        }
        Ok(types)
    }

    fn interface_types(&mut self) -> Result<Vec<SourceType>> {
        self.charge(self.module.layouts.len() + self.module.functions.len())?;
        let mut types = Vec::new();
        for layout in &self.module.layouts {
            prepay(&mut self.remaining, layout.schema.fields.len())?;
            types.extend(layout.schema.fields.iter().map(|field| field.ty));
            types.extend_from_slice(&layout.schema.variants);
        }
        for function in self.module.functions.iter().flatten() {
            prepay_function_types(function, &mut self.remaining)?;
            types.extend_from_slice(&function.signature.parameters);
            types.push(function.signature.result);
            // A caller matches the member of each claimed variant by its type.
            types.extend(
                function
                    .variant_postconditions
                    .iter()
                    .map(|(member, _)| *member),
            );
            types.extend(function.variant_effects.iter().map(|(member, _)| *member));
            // Lowering reads the registers of an instruction from its body's node types.
            if let Some(body) = function.body.as_ref().filter(|body| body.effects) {
                types.extend(body.expressions.iter().map(|expr| expr.ty));
            }
            // A template, or a body that applies one, is instantiated from these types.
            if let Some(body) = function
                .body
                .as_ref()
                .filter(|body| !body.effects && body_is_generic(&function.signature, body))
            {
                types.extend(body.expressions.iter().map(|expr| expr.ty));
            }
            if let Some(body) = &function.body {
                types.extend(generic_arguments(body));
                // A bundle's sequence type is made by the recorder and named nowhere else. A case
                // is told from its twin (`Maybe(Point).None` beside `Maybe(Maybe(Point)).None`)
                // by the instance it is built as and the instance an arm takes.
                for expr in body.expressions.iter() {
                    match &expr.kind {
                        CheckedSourceBodyKind::Bundle { .. } => types.push(expr.ty),
                        CheckedSourceBodyKind::Construct { schema, .. }
                            if self.generic_case(*schema, expr.ty) =>
                        {
                            types.push(expr.ty)
                        }
                        CheckedSourceBodyKind::Match { arms, .. } => {
                            types.extend(arms.iter().map(|arm| arm.case))
                        }
                        _ => {}
                    }
                }
            }
            for summary in &function.summaries {
                types.extend(summary.inputs.iter().map(|input| input.ty));
                types.extend(summary.outputs.iter().map(|output| output.ty));
                types.extend(
                    summary
                        .outputs
                        .iter()
                        .filter_map(|output| output.sum.map(|id| SourceType::Sum { id })),
                );
                types.extend(
                    summary
                        .outputs
                        .iter()
                        .filter_map(|output| output.structural),
                );
            }
        }
        Ok(types)
    }

    /// Whether `ty`, built as the layout `schema`, is a case of one instance of a generic union.
    fn generic_case(&self, schema: u32, ty: SourceType) -> bool {
        let SourceType::Aggregate { id } = ty else {
            return false;
        };
        let Some(instance) = self.module.instances.get(id as usize) else {
            return false;
        };
        !instance.arguments.is_empty()
            && self
                .module
                .layouts
                .get(schema as usize)
                .is_some_and(|layout| layout.schema.name.contains('.'))
    }
}

pub(super) fn remap_type(ty: SourceType, instances: &[SourceType]) -> SourceType {
    match ty {
        SourceType::Aggregate { id }
        | SourceType::Sum { id }
        | SourceType::Array { id }
        // An instance only the exporter's bodies name is no type the importer knows.
        | SourceType::Sequence { id } | SourceType::Function { id } => instances
            .get(id as usize)
            .copied()
            .unwrap_or(SourceType::Unit),
        _ => ty,
    }
}

/// Type traversal does not copy names, guards, dispositions, or child vectors.
/// Import still reserves the full deep-copy cost through `Function::prepay`.
fn prepay_function_types(function: &calls::Function, remaining: &mut u32) -> Result<()> {
    prepay(
        remaining,
        function.signature.parameters.len() + function.parameters.len() + 1,
    )?;
    for summary in &function.summaries {
        prepay(
            remaining,
            summary.inputs.len() + summary.outputs.len() * 3 + 1,
        )?;
    }
    Ok(())
}

/// Rewrites a function from the numbering of the module that defined it to the importer's.
/// `instances` maps type instances. `layouts`, when the function is being imported, maps the
/// layout numbers a body names in `Construct`, `VariantField` and the arms of a `Match`: a body folded in
/// the importer compares those with the importer's own, so an unmapped number would select
/// whichever variant happens to carry it there.
pub(super) fn remap_function(
    function: &mut calls::Function,
    instances: &[SourceType],
    layouts: Option<&[usize]>,
) {
    for ty in &mut function.signature.parameters {
        *ty = remap_type(*ty, instances);
    }
    function.signature.result = remap_type(function.signature.result, instances);
    for (member, _) in &mut function.variant_effects {
        *member = remap_type(*member, instances);
    }
    for (member, post) in &mut function.variant_postconditions {
        *member = remap_type(*member, instances);
        for constraint in post {
            remap_term(&mut constraint.right, instances);
            if let Some(term) = &mut constraint.left_term {
                remap_term(term, instances);
            }
        }
    }
    for constraint in &mut function.postconditions {
        remap_term(&mut constraint.right, instances);
        if let Some(term) = &mut constraint.left_term {
            remap_term(term, instances);
        }
    }
    // Only nominal and structural types name importer-relative instances; integer and
    // unit bodies stay shared with the capsule instead of being copied per importer.
    if let Some(body) = &mut function.body {
        let names_layouts = layouts.is_some()
            && body.expressions.iter().any(|expr| {
                matches!(
                    expr.kind,
                    CheckedSourceBodyKind::Construct { .. }
                        | CheckedSourceBodyKind::VariantField { .. }
                        | CheckedSourceBodyKind::Match { .. }
                )
            });
        let names_instances = body.expressions.iter().any(|expr| {
            !matches!(expr.ty, SourceType::Integer { .. } | SourceType::Unit)
                || !generic_arguments_of(&expr.kind).is_empty()
        });
        if names_instances || names_layouts {
            for expr in &mut std::sync::Arc::make_mut(body).expressions {
                expr.ty = remap_type(expr.ty, instances);
                remap_generic_arguments(&mut expr.kind, instances);
                if let CheckedSourceBodyKind::Match { arms, .. } = &mut expr.kind {
                    for arm in arms {
                        arm.case = remap_type(arm.case, instances);
                    }
                }
                let Some(layouts) = layouts else {
                    continue;
                };
                match &mut expr.kind {
                    CheckedSourceBodyKind::Construct { schema, .. }
                    | CheckedSourceBodyKind::VariantField { schema, .. } => {
                        *schema = layouts[*schema as usize] as u32;
                    }
                    CheckedSourceBodyKind::Match { arms, .. } => {
                        for arm in arms {
                            arm.schema = layouts[arm.schema as usize] as u32;
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    for parameter in &mut function.parameters {
        if let calls::Parameter::Value(ty) = parameter {
            *ty = remap_type(*ty, instances);
        }
    }
    for summary in &mut function.summaries {
        for input in &mut summary.inputs {
            input.ty = remap_type(input.ty, instances);
        }
        for output in &mut summary.outputs {
            output.ty = remap_type(output.ty, instances);
            if let Some(id) = output.sum {
                let SourceType::Sum { id } = remap_type(SourceType::Sum { id }, instances) else {
                    unreachable!("sum instances retain their kind");
                };
                output.sum = Some(id);
            }
            if let Some(ty) = output.structural {
                output.structural = Some(remap_type(ty, instances));
            }
        }
    }
}

/// The types a claim term names (`#size(T)` of a type), as the importer's instances.
fn remap_term(term: &mut contracts::Term, instances: &[SourceType]) {
    match term {
        contracts::Term::Layout { ty, .. } => *ty = remap_type(*ty, instances),
        contracts::Term::Arithmetic(_, left, right) => {
            remap_term(left, instances);
            remap_term(right, instances);
        }
        _ => {}
    }
}

/// Whether a body is a template (its function has type parameters) or applies one.
fn body_is_generic(signature: &CheckedSourceFunction, body: &CheckedSourceBody) -> bool {
    !signature.type_parameters.is_empty() || !generic_arguments(body).is_empty()
}

/// The types a body's calls apply their callees to.
fn generic_arguments(body: &CheckedSourceBody) -> Vec<SourceType> {
    body.expressions
        .iter()
        .flat_map(|expr| generic_arguments_of(&expr.kind).iter().copied())
        .collect()
}

fn generic_arguments_of(kind: &CheckedSourceBodyKind) -> &[SourceType] {
    match kind {
        CheckedSourceBodyKind::Call { type_arguments, .. } => type_arguments,
        CheckedSourceBodyKind::BoundCall {
            trait_arguments, ..
        } => trait_arguments,
        _ => &[],
    }
}

fn remap_generic_arguments(kind: &mut CheckedSourceBodyKind, instances: &[SourceType]) {
    let (CheckedSourceBodyKind::Call {
        type_arguments: arguments,
        ..
    }
    | CheckedSourceBodyKind::BoundCall {
        trait_arguments: arguments,
        ..
    }) = kind
    else {
        return;
    };
    for ty in arguments {
        *ty = remap_type(*ty, instances);
    }
}
