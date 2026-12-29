//! How one function and its symbols lower: the signature and the body's nodes in order.

use super::*;

impl Context<'_> {
    pub(crate) fn lower_function(
        &self,
        function: &CheckedSourceFunction,
        body: &CheckedSourceBody,
        declarations: &mut Vec<Declaration>,
    ) -> Result<String, LowerError> {
        let unsupported = || LowerError::Unsupported {
            function: function.name.clone(),
        };
        if body
            .expressions
            .iter()
            .any(|expr| matches!(expr.kind, CheckedSourceBodyKind::Hole))
        {
            return Err(LowerError::Hole(function.name.clone()));
        }
        // A value too wide for the registers is named as such, not as an unsupported construct.
        for ty in function
            .parameters
            .iter()
            .chain(std::iter::once(&function.result))
        {
            if self.register_width(ty).is_none()
                && let Some(need) = self.flat_width(ty, 0)
                && need > REGISTER_LIMIT
            {
                return Err(LowerError::Generic(format!(
                    "`{}` passes a value of {need} registers and only {REGISTER_LIMIT} are passed (a record over the limit needs the by-address class, which is not built)",
                    function.name
                )));
            }
        }
        let at = self
            .file
            .functions
            .iter()
            .position(|other| std::ptr::eq(other, function));
        let passed = |ty: &SourceType| self.passed_registers(ty).ok_or_else(unsupported);
        let mut parameters = Vec::new();
        let mut taken = Vec::new();
        for (index, ty) in function.parameters.iter().enumerate() {
            let registers = passed(ty)?;
            match registers[..] {
                [one] => parameters.push(format!("%arg{index}: {}", signature_type(one))),
                _ => parameters.extend(
                    registers
                        .iter()
                        .enumerate()
                        .map(|(k, kind)| format!("%arg{index}_{k}: {}", signature_type(*kind))),
                ),
            }
            taken.push(registers);
        }
        *self.passed.borrow_mut() = taken;
        // An owned array in the result is given back in a slot of the caller's, whose address
        // comes after the parameters: the function's own slot ends with it.
        let result_slots = if function.result_borrow.is_some() {
            Vec::new()
        } else {
            self.array_slots(&function.result).ok_or_else(unsupported)?
        };
        for k in 0..result_slots.len() {
            parameters.push(format!("%sret{k}: i64"));
        }
        self.slots.borrow_mut().clear();
        // What a function gives back: its result, then the value each `mut` parameter holds
        // when it returns. Which class a value passes in is decided here, by its type alone,
        // so a caller and a callee always agree: numbers go by register.
        let returned_passed = match function.result_borrow {
            Some(_) => vec![None],
            None => passed(&function.result)?,
        };
        let result_width = returned_passed.len();
        let mut results = returned_passed.clone();
        let mut outputs_passed = Vec::new();
        for &index in &function.mutated {
            let ty = function
                .parameters
                .get(index as usize)
                .ok_or_else(unsupported)?;
            let registers = passed(ty)?;
            results.extend(registers.iter().copied());
            outputs_passed.push(registers);
        }
        let result = signature_result(&results);
        let results: Vec<String> = results.iter().map(|passed| passed_type(*passed)).collect();
        let returned = returned_value(body).ok_or_else(unsupported)?;
        let mut ops = Vec::new();
        *self.scopes.borrow_mut() = Scopes::of(self, function, body);
        ops.extend(self.scopes.borrow().declarations());
        let values = self.lower_nodes(body, &mut ops, declarations);
        *self.scopes.borrow_mut() = Scopes::default();
        let values = values.ok_or_else(unsupported)?;
        let mut returning = Vec::new();
        if function.result != SourceType::Unit {
            let value = values[returned as usize].clone().ok_or_else(unsupported)?;
            let given = &body.expressions[returned as usize].ty;
            let value = if function.result_borrow.is_some() {
                value
            } else if self.wide_number(&function.result) {
                let value = self.as_wide(&value, given, "r", &mut ops);
                split_wide(&value, body.expressions.len(), &mut ops)
            } else if self.held(given).is_some() && self.held(&function.result).is_some() {
                self.to_passed(&value, given, &returned_passed, "zret", &mut ops)
                    .ok_or_else(unsupported)?
            } else {
                let value = self
                    .coerce(
                        &value,
                        given,
                        &function.result,
                        body.expressions.len(),
                        &mut ops,
                    )
                    .ok_or_else(unsupported)?;
                self.to_passed(&value, &function.result, &returned_passed, "zret", &mut ops)
                    .ok_or_else(unsupported)?
            };
            returning.push(value);
        }
        for (k, output) in body.outputs.iter().enumerate() {
            let value = values[*output as usize].clone().ok_or_else(unsupported)?;
            let ty = &body.expressions[*output as usize].ty;
            let passed = outputs_passed.get(k).ok_or_else(unsupported)?;
            returning.push(
                self.to_passed(&value, ty, passed, &format!("zout{k}"), &mut ops)
                    .ok_or_else(unsupported)?,
            );
        }
        // A record is several registers: flatten them into the list.
        let returning: Vec<String> = returning
            .iter()
            .flat_map(|value| value.split(", ").map(str::to_owned))
            .collect();
        if returning.len() != results.len() {
            return Err(unsupported());
        }
        let mut returning = returning;
        for (k, (register, bytes)) in result_slots.iter().enumerate() {
            let source = returning.get(*register).cloned().ok_or_else(unsupported)?;
            copy_bytes(
                &format!("r{k}"),
                &source,
                &format!("%sret{k}"),
                *bytes,
                &mut ops,
            );
            returning[*register] = format!("%sret{k}");
        }
        // A `mut` parameter hands back the array it was given, written in place: an array put in
        // its place by the body is copied into the given one (its own slot ends here).
        let mut position = result_width;
        let mut copies = Vec::new();
        let mut written = BTreeSet::new();
        for (at, &index) in function.mutated.iter().enumerate() {
            let ty = function
                .parameters
                .get(index as usize)
                .ok_or_else(unsupported)?;
            let width = self.register_width(ty).ok_or_else(unsupported)?;
            let output = *body.outputs.get(at).ok_or_else(unsupported)?;
            for (k, (register, bytes)) in self
                .array_slots(ty)
                .ok_or_else(unsupported)?
                .into_iter()
                .enumerate()
            {
                let given = if width == 1 {
                    format!("%arg{index}")
                } else {
                    format!("%arg{index}_{register}")
                };
                let now = returning
                    .get_mut(position + register)
                    .ok_or_else(unsupported)?;
                if *now == given {
                    continue;
                }
                let mut source = std::mem::replace(now, given.clone());
                // An array copied into before this one is copied out of is read first: two
                // parameters may have traded arrays.
                let overwritten = match self.given_places(body, output) {
                    Some(places) => places
                        .iter()
                        .any(|place| *place != index && written.contains(place)),
                    None => !written.is_empty(),
                };
                if overwritten {
                    let kept = format!("%keep{index}_{k}");
                    self.slots.borrow_mut().extend([
                        format!("    {kept}_n = llvm.mlir.constant({bytes} : i64) : i64"),
                        format!("    {kept}_p = llvm.alloca {kept}_n x i8 : (i64) -> !llvm.ptr"),
                        format!("    {kept} = llvm.ptrtoint {kept}_p : !llvm.ptr to i64"),
                    ]);
                    copy_bytes(&format!("k{index}_{k}"), &source, &kept, bytes, &mut ops);
                    source = kept;
                }
                copies.push((format!("m{index}_{k}"), source, given, bytes));
                written.insert(index);
            }
            position += width;
        }
        for (name, source, given, bytes) in copies {
            copy_bytes(&name, &source, &given, bytes, &mut ops);
        }
        if returning.is_empty() {
            ops.push("    return".to_string());
        } else {
            ops.push(format!(
                "    return {} : {}",
                returning.join(", "),
                results.join(", ")
            ));
        }
        // An instance is emitted by every module that needs it, under one symbol.
        let linkage = match function.name.starts_with(mono::ABSOLUTE) {
            true => "llvm.linkage = #llvm.linkage<linkonce_odr>, ",
            false => "",
        };
        let purity = at.map_or(Purity::NONE, |index| {
            self.purity(CheckedSourceCallee::Local {
                function: index as u32,
            })
        });
        let linkage = format!(" attributes {{{linkage}{}}}", function_attributes(purity));
        let mut slots = self.slots.borrow_mut();
        slots.extend(ops);
        let ops = std::mem::take(&mut *slots);
        Ok(format!(
            "  func.func {}({}){}{linkage} {{\n{}\n  }}\n",
            self.symbol(&function.name),
            parameters.join(", "),
            result,
            ops.join("\n")
        ))
    }

    /// The parameters whose places the arrays of `output` may be at, `None` when that is not
    /// known. An array made in this function or by a call is at none of them.
    fn given_places(&self, body: &CheckedSourceBody, output: u32) -> Option<BTreeSet<u32>> {
        use CheckedSourceBodyKind as Kind;
        let lent = |callee, output: u32| {
            let target = self.callee(callee)?.1;
            target.mutated.get(output as usize).copied()
        };
        let mut places = BTreeSet::new();
        for origin in typecheck::origins(&body.expressions, output, &lent) {
            match &body.expressions[origin as usize].kind {
                Kind::Parameter { index } => {
                    places.insert(*index);
                }
                Kind::ArrayLiteral { .. } | Kind::StaticArray { .. } | Kind::RepeatArray { .. } => {
                }
                Kind::Call { callee, .. } if self.callee(*callee)?.1.result_borrow.is_none() => {}
                _ => return None,
            }
        }
        Some(places)
    }

    /// The arena is postorder, so one forward pass sees every operand before its user.
    /// Entry `i` of the result names the SSA value of node `i`, or `None` for unit.
    pub(crate) fn lower_nodes(
        &self,
        body: &CheckedSourceBody,
        ops: &mut Vec<String>,
        declarations: &mut Vec<Declaration>,
    ) -> Option<Vec<Option<String>>> {
        // Loop bodies, and the arms of a choice, are regions of their own: one definition, shared
        // with the evaluator. Every arm that is its own run of nodes is a branch.
        *self.kept.borrow_mut() = kept_numbers(body);
        let nesting = typecheck::regions::nesting_by(body, &|id| branch_arms(body, id));
        let mut values = vec![None; body.expressions.len()];
        let all = 0..body.expressions.len();
        self.lower_range(body, all, 0, &nesting, &mut values, ops, declarations)?;
        Some(values)
    }

    pub(crate) fn symbol(&self, name: &str) -> String {
        match name.strip_prefix(mono::ABSOLUTE) {
            Some(absolute) => format!("@\"{absolute}\""),
            None => qualified(self.module, name),
        }
    }

    /// An instance whose signature does not travel in registers cannot be lowered: say which
    /// instance and who asked for it, not only that a construct is unsupported.
    pub(crate) fn check_instance_fits(
        &self,
        world: &mono::World<'_>,
        index: usize,
    ) -> Result<(), LowerError> {
        let function = world.function(index);
        let mut types: Vec<(&str, SourceType)> = vec![("result", function.result)];
        types.extend(function.parameters.iter().map(|ty| ("a parameter", *ty)));
        for (what, ty) in types {
            if self.register_width(&ty).is_some() {
                continue;
            }
            let need = world.flat_width(ty);
            let detail = match need {
                Some(need) if need > REGISTER_LIMIT => {
                    format!("{what} needs {need} registers and only {REGISTER_LIMIT} are passed")
                }
                _ => format!("{what} has no register form"),
            };
            return Err(LowerError::Generic(format!(
                "the instance `{}` cannot be lowered: {detail} (requested by {})",
                function.name.trim_start_matches(mono::ABSOLUTE),
                world.chain(index)
            )));
        }
        Ok(())
    }
}

/// What LLVM is told of every function: it does not unwind, and it is free-standing, so no call
/// to a C library is made up for it from a loop.
pub(crate) fn function_attributes(purity: Purity) -> String {
    let mut attributes = vec!["\"nounwind\"", "\"no-builtins\""];
    if purity.memory_free {
        attributes.push("[\"memory\", \"0\"]");
        if purity.returns {
            attributes.push("\"willreturn\"");
        }
    }
    format!("llvm.passthrough = [{}]", attributes.join(", "))
}

/// The MLIR type of a register passed as `passed` says (see [`Facts::passed_registers`]).
pub(crate) fn passed_type(passed: Option<(u32, bool)>) -> String {
    match passed {
        Some((bits, _)) => format!("i{bits}"),
        None => "i64".to_owned(),
    }
}

/// [`passed_type`] as a signature gives it: a number narrower than a register is extended to a
/// whole one as the platform's calling convention says, by its sign when its range goes below
/// zero.
pub(crate) fn signature_type(passed: Option<(u32, bool)>) -> String {
    match passed {
        Some((bits, true)) => format!("i{bits} {{llvm.signext}}"),
        Some((bits, false)) => format!("i{bits} {{llvm.zeroext}}"),
        None => "i64".to_owned(),
    }
}

/// The types of registers passed as `passed` says, as a signature gives them.
pub(crate) fn signature_types(passed: &[Option<(u32, bool)>]) -> String {
    passed
        .iter()
        .map(|passed| signature_type(*passed))
        .collect::<Vec<_>>()
        .join(", ")
}

/// What a signature says a function gives back, in registers passed as `passed` says.
pub(crate) fn signature_result(passed: &[Option<(u32, bool)>]) -> String {
    match passed {
        [] => String::new(),
        [None] => " -> i64".to_owned(),
        _ => format!(" -> ({})", signature_types(passed)),
    }
}

/// `@name` for a bare single-file symbol, `@"module.name"` otherwise.
pub(crate) fn qualified(module: &str, name: &str) -> String {
    match module.is_empty() {
        true => format!("@{name}"),
        false => format!("@\"{module}.{name}\""),
    }
}

pub(crate) fn declare(declaration: &Declaration) -> String {
    let types = signature_types(&declaration.parameters);
    let result = signature_result(&declaration.results);
    format!(
        "  func.func private {}({types}){result} attributes {{{}}}\n",
        declaration.symbol, declaration.attributes
    )
}

/// The node the single `return` statement yields, when the body is that one shape.
pub(crate) fn returned_value(body: &CheckedSourceBody) -> Option<u32> {
    let root = body.expressions.get(body.root as usize)?;
    let CheckedSourceBodyKind::Block { statements, result } = &root.kind else {
        // A body written as one expression returns that expression.
        return Some(body.root);
    };
    if statements.len() != 1 || *result != statements[0] {
        return None;
    }
    let last = statements[0];
    match body.expressions.get(last as usize)?.kind {
        CheckedSourceBodyKind::Return { value } => Some(value),
        _ => None,
    }
}

/// The nodes that make up the elements of the arrays `body` keeps in read-only memory.
fn kept_numbers(body: &CheckedSourceBody) -> BTreeSet<usize> {
    let mut kept = BTreeSet::new();
    let mut pending = Vec::new();
    for expr in &body.expressions {
        if let CheckedSourceBodyKind::StaticArray { elements } = &expr.kind {
            pending.extend(elements);
        }
    }
    while let Some(id) = pending.pop() {
        if kept.insert(id as usize) {
            match &body.expressions[id as usize].kind {
                CheckedSourceBodyKind::Widen { operand } => pending.push(*operand),
                CheckedSourceBodyKind::Construct { fields, .. } => pending.extend(fields),
                _ => {}
            }
        }
    }
    kept
}
