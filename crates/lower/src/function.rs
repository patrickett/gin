//! How one function and its symbols lower: the signature, the body's nodes in order, the entry shim.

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
        let mut parameters = Vec::new();
        for (index, ty) in function.parameters.iter().enumerate() {
            match self.passing_width(ty).ok_or_else(unsupported)? {
                1 => parameters.push(format!("%arg{index}: i64")),
                width => parameters.extend((0..width).map(|k| format!("%arg{index}_{k}: i64"))),
            }
        }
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
        let mut results: Vec<&str> = Vec::new();
        results.extend(std::iter::repeat_n("i64", result_width));
        for &index in &function.mutated {
            let ty = function
                .parameters
                .get(index as usize)
                .ok_or_else(unsupported)?;
            results.extend(std::iter::repeat_n(
                "i64",
                self.register_width(ty).ok_or_else(unsupported)?,
            ));
        }
        let result = match results.len() {
            0 => String::new(),
            1 => format!(" -> {}", results[0]),
            _ => format!(" -> ({})", results.join(", ")),
        };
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
            } else {
                self.coerce(
                    &value,
                    given,
                    &function.result,
                    body.expressions.len(),
                    &mut ops,
                )
                .ok_or_else(unsupported)?
            };
            returning.push(value);
        }
        for output in &body.outputs {
            returning.push(values[*output as usize].clone().ok_or_else(unsupported)?);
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
        let purity = self
            .file
            .functions
            .iter()
            .position(|other| std::ptr::eq(other, function))
            .map_or(Purity::NONE, |index| {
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

    /// The C `main` the linker needs: call the entry and return its exit status.
    pub(crate) fn entry_shim(&self, entry: u32) -> Result<String, LowerError> {
        let function = self
            .file
            .functions
            .get(entry as usize)
            .ok_or_else(|| LowerError::MissingBody("`#entry`".to_owned()))?;
        let symbol = self.symbol(&function.name);
        let unsupported = || LowerError::Unsupported {
            function: function.name.clone(),
        };
        let body = match &function.result {
            SourceType::Unit => format!(
                "    func.call {symbol}() : () -> ()\n    %status = arith.constant 0 : i32\n"
            ),
            ty => {
                integer_type(ty).ok_or_else(unsupported)?;
                format!(
                    "    %value = func.call {symbol}() : () -> i64\n\
                     \x20   %status = arith.trunci %value : i64 to i32\n"
                )
            }
        };
        assert!(function.parameters.is_empty());
        Ok(format!(
            "  func.func @main() -> i32 {{\n{body}    return %status : i32\n  }}\n"
        ))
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

    /// The name a function of this module has at link level, without `@`.
    pub(crate) fn defined_name(&self, name: &str) -> String {
        match self.module.is_empty() {
            true => name.to_owned(),
            false => format!("{}.{name}", self.module),
        }
    }
}

/// The LLVM attributes of a function of `purity`. No Gin function unwinds.
impl Context<'_> {
    /// Machine code that is a whole function: a function with no prologue whose body is the
    /// bytes. Its signature is the one any Gin function of its type has, so every caller agrees.
    pub(crate) fn lower_whole_code(
        &self,
        function: &CheckedSourceFunction,
        code: &typecheck::MachineCode,
    ) -> Result<String, LowerError> {
        let unsupported = || LowerError::Unsupported {
            function: function.name.clone(),
        };
        let mut parameters = Vec::new();
        for (index, ty) in function.parameters.iter().enumerate() {
            match self.passing_width(ty).ok_or_else(unsupported)? {
                1 => parameters.push(format!("%arg{index}: i64")),
                width => parameters.extend((0..width).map(|k| format!("%arg{index}_{k}: i64"))),
            }
        }
        let results = self.passing_width(&function.result).ok_or_else(unsupported)?;
        let result = match results {
            0 => String::new(),
            1 => " -> i64".to_owned(),
            count => format!(" -> ({})", vec!["i64"; count].join(", ")),
        };
        let bytes: Vec<String> = code.bytes.iter().map(u8::to_string).collect();
        Ok(format!(
            "  func.func {}({}){result} attributes {{llvm.passthrough = [\"naked\", \"noinline\", \"nounwind\"]}} {{\n    llvm.inline_asm has_side_effects \".byte {}\", \"\" : () -> ()\n    llvm.unreachable\n  }}\n",
            self.symbol(&function.name),
            parameters.join(", "),
            bytes.join(", "),
        ))
    }
}

pub(crate) fn function_attributes(purity: Purity) -> String {
    let mut attributes = vec!["\"nounwind\""];
    if purity.memory_free {
        attributes.push("[\"memory\", \"0\"]");
        if purity.returns {
            attributes.push("\"willreturn\"");
        }
    }
    format!("llvm.passthrough = [{}]", attributes.join(", "))
}

/// `@name` for a bare single-file symbol, `@"module.name"` otherwise.
pub(crate) fn qualified(module: &str, name: &str) -> String {
    match module.is_empty() {
        true => format!("@{name}"),
        false => format!("@\"{module}.{name}\""),
    }
}

pub(crate) fn declare(declaration: &Declaration) -> String {
    if declaration.external {
        return format!("  llvm.func {}()\n", declaration.symbol);
    }
    let types = vec!["i64"; declaration.parameters].join(", ");
    let result = match declaration.results {
        0 => String::new(),
        1 => " -> i64".to_owned(),
        count => format!(" -> ({})", vec!["i64"; count].join(", ")),
    };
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

/// `text` with each `$name` replaced by the number of that name's operand, which follow the
/// `outputs` results. A name that is not given a symbol makes it `None`.
pub(crate) fn place_symbols(
    text: &str,
    outputs: usize,
    symbols: &[(String, String)],
) -> Option<String> {
    let mut placed = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('$') {
        placed.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        let end = rest
            .bytes()
            .position(|byte| !(byte.is_ascii_alphanumeric() || byte == b'_'))
            .unwrap_or(rest.len());
        let index = symbols.iter().position(|(name, _)| name == &rest[..end])?;
        placed.push_str(&format!("${{{}}}", outputs + index));
        rest = &rest[end..];
    }
    placed.push_str(rest);
    Some(placed)
}

/// `@name`, quoted when it holds more than letters, digits and `_`.
pub(crate) fn mlir_symbol(name: &str) -> String {
    let plain = !name.starts_with(|first: char| first.is_ascii_digit())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
    match plain {
        true => format!("@{name}"),
        false => format!("@\"{name}\""),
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
