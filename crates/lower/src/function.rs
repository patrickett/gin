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
            return Err(LowerError::Generic(format!(
                "`{}` contains a `#todo` hole; a program with a hole can be run by the interpreter but not compiled",
                function.name
            )));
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
        let narrow = at.is_some_and(|index| self.passes_narrow(index));
        let passed = |ty: &SourceType| narrow.then(|| self.passed_number(ty)).flatten();
        let mut parameters = Vec::new();
        for (index, ty) in function.parameters.iter().enumerate() {
            match self.passing_width(ty).ok_or_else(unsupported)? {
                1 => parameters.push(format!("%arg{index}: {}", signature_type(passed(ty)))),
                width => parameters.extend((0..width).map(|k| format!("%arg{index}_{k}: i64"))),
            }
        }
        *self.passed.borrow_mut() = function.parameters.iter().map(passed).collect();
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
        let result_width = if function.result_borrow.is_some() {
            1
        } else {
            self.passing_width(&function.result)
                .ok_or_else(unsupported)?
        };
        let returned_passed = match function.result_borrow {
            Some(_) => None,
            None => passed(&function.result),
        };
        let mut results = match returned_passed {
            Some(_) => vec![returned_passed],
            None => vec![None; result_width],
        };
        let mut outputs_passed = Vec::new();
        for &index in &function.mutated {
            let ty = function
                .parameters
                .get(index as usize)
                .ok_or_else(unsupported)?;
            let passed = passed(ty);
            outputs_passed.push(passed);
            match passed {
                Some(_) => results.push(passed),
                None => results.extend(std::iter::repeat_n(
                    None,
                    self.register_width(ty).ok_or_else(unsupported)?,
                )),
            }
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
                self.to_passed(&value, given, returned_passed, "zret", &mut ops)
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
                self.to_passed(&value, &function.result, returned_passed, "zret", &mut ops)
            };
            returning.push(value);
        }
        for (k, output) in body.outputs.iter().enumerate() {
            let value = values[*output as usize].clone().ok_or_else(unsupported)?;
            let ty = &body.expressions[*output as usize].ty;
            let passed = outputs_passed.get(k).copied().flatten();
            returning.push(self.to_passed(&value, ty, passed, &format!("zout{k}"), &mut ops));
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
        for &index in &function.mutated {
            let ty = function
                .parameters
                .get(index as usize)
                .ok_or_else(unsupported)?;
            let width = self.register_width(ty).ok_or_else(unsupported)?;
            for (k, (register, bytes)) in self
                .array_slots(ty)
                .ok_or_else(unsupported)?
                .iter()
                .enumerate()
            {
                let given = if width == 1 {
                    format!("%arg{index}")
                } else {
                    format!("%arg{index}_{register}")
                };
                let now = returning
                    .get(position + register)
                    .cloned()
                    .ok_or_else(unsupported)?;
                if now != given {
                    copy_bytes(&format!("m{index}_{k}"), &now, &given, *bytes, &mut ops);
                    returning[position + register] = given;
                }
            }
            position += width;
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

/// The MLIR type of a register passed as `passed` says (see [`Facts::passed_number`]).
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

/// Whether `function` takes or returns text, or a record that holds text, which exists only
/// while compiling.
pub(crate) fn compile_time_only(
    file: &typecheck::CheckedSourceFile,
    function: &CheckedSourceFunction,
) -> bool {
    if function.is_code_source() || function.code.is_some() {
        return true;
    }
    let holds_text = |ty: &SourceType| match ty {
        SourceType::Text => true,
        SourceType::Aggregate { id } => file
            .instances
            .get(*id as usize)
            .and_then(|instance| match instance.head {
                typecheck::CheckedSourceInstanceHead::Nominal { schema } => {
                    file.aggregates.get(schema as usize)
                }
                _ => None,
            })
            .is_some_and(|aggregate| {
                aggregate
                    .fields
                    .iter()
                    .any(|field| field.ty == SourceType::Text)
            }),
        _ => false,
    };
    holds_text(&function.result) || function.parameters.iter().any(holds_text)
}
