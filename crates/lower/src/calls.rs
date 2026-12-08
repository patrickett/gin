//! Calls, within a module and across modules, and converting a value to the type a callee takes.

use super::*;

impl Context<'_> {
    pub(crate) fn lower_call(
        &self,
        callee: CheckedSourceCallee,
        operands: &[String],
        results: Option<(&str, usize)>,
        ops: &mut Vec<String>,
        declarations: &mut Vec<Declaration>,
    ) -> Option<()> {
        let (symbol, target) = self.callee(callee)?;
        // A record is several registers, written joined: pass each on its own.
        let operands: Vec<String> = operands
            .iter()
            .flat_map(|operand| operand.split(", ").map(str::to_owned))
            .collect();
        let mut operands = operands;
        let expected = self.callee_parameter_width(callee, target.parameters.iter().copied())?;
        if expected != operands.len() {
            return None;
        }
        if let Some(code) = &target.code
            && !code.is_whole_function()
        {
            return lower_code(code, &operands, results, ops);
        }
        // A result holding owned arrays is given back in slots of this function's.
        let slots_wanted = if target.result_borrow.is_some() {
            Vec::new()
        } else {
            match callee {
                CheckedSourceCallee::Dependency { dependency, .. }
                    if self.module_world_differs() =>
                {
                    self.dependency(dependency)?.array_slots(&target.result)?
                }
                _ => self.array_slots(&target.result)?,
            }
        };
        for (_, bytes) in &slots_wanted {
            let mut slots = self.slots.borrow_mut();
            let n = slots.len();
            slots.push(format!(
                "    %rsn{n} = llvm.mlir.constant({bytes} : i64) : i64"
            ));
            slots.push(format!(
                "    %rsp{n} = llvm.alloca %rsn{n} x i8 : (i64) -> !llvm.ptr"
            ));
            drop(slots);
            ops.push(format!(
                "    %rsa{n} = llvm.ptrtoint %rsp{n} : !llvm.ptr to i64"
            ));
            operands.push(format!("%rsa{n}"));
        }
        let operands = &operands[..];
        let foreign = match callee {
            CheckedSourceCallee::Dependency { .. } => true,
            CheckedSourceCallee::Local { function } => {
                self.externals.contains(&(function as usize))
            }
        };
        if foreign && !declarations.iter().any(|known| known.symbol == symbol) {
            declarations.push(Declaration {
                symbol: symbol.clone(),
                attributes: function_attributes(self.purity(callee)),
                parameters: operands.len(),
                results: results.map_or(0, |(_, count)| count),
                external: false,
            });
        }
        let types = vec!["i64"; operands.len()].join(", ");
        let (prefix, result) = match results {
            Some((name, 1)) => (format!("{name} = "), " -> i64".to_string()),
            Some((name, count)) => (
                format!("{name}:{count} = "),
                format!(" -> ({})", vec!["i64"; count].join(", ")),
            ),
            None => (String::new(), " -> ()".to_string()),
        };
        ops.push(format!(
            "    {prefix}func.call {symbol}({}) : ({types}){result}",
            operands.join(", ")
        ));
        Some(())
    }

    pub(crate) fn callee(
        &self,
        callee: CheckedSourceCallee,
    ) -> Option<(String, &CheckedSourceFunction)> {
        match callee {
            CheckedSourceCallee::Local { function } => {
                let target = self.file.functions.get(function as usize)?;
                Some((self.symbol(&target.name), target))
            }
            CheckedSourceCallee::Dependency {
                dependency,
                function,
            } => {
                let module = self.dependencies.get(dependency as usize)?;
                let target = module.checked().functions.get(function as usize)?;
                Some((qualified(module.name(), &target.name), target))
            }
        }
    }

    /// [`Self::coerce`] for an argument of `callee`. A parameter of another module's function is
    /// typed in that module's instance table, not this file's, so its type is read only through
    /// that module's facts: an id of that table names some other type in this one. (The importer
    /// interns each dependency's instances in `use` order, so the first dependency's ids often
    /// match this table's by accident and every later one's are offset.) A sum going there is
    /// passed as it is when both modules give it the same registers and re-encoded otherwise; a
    /// member is placed by that module's view of the sum, found through the member's name.
    pub(crate) fn coerce_argument(
        &self,
        callee: CheckedSourceCallee,
        value: &str,
        given: &SourceType,
        expected: &SourceType,
        id: usize,
        ops: &mut Vec<String>,
    ) -> Option<String> {
        let CheckedSourceCallee::Dependency { dependency, .. } = callee else {
            return self.coerce(value, given, expected, id, ops);
        };
        if !self.module_world_differs() {
            return self.coerce(value, given, expected, id, ops);
        }
        if !matches!(expected, SourceType::Sum { .. }) {
            // Anything but a sum is passed in its registers as it is.
            return Some(value.to_owned());
        }
        let there = self.dependency_context(dependency)?;
        if matches!(given, SourceType::Integer { .. }) {
            return there.into_number_case(value, given, expected, id, ops);
        }
        if matches!(given, SourceType::Sum { .. }) {
            if self.same_form_there(callee, given, expected)? {
                return Some(value.to_owned());
            }
            let targets = there.sum_cases(expected)?;
            let target = |case: &SourceType| {
                let tag = self.case_identity(case)?;
                targets
                    .iter()
                    .find(|member| there.case_identity(member) == Some(tag))
                    .copied()
            };
            return self.reencode_into(value, given, &there, expected, target, id, ops);
        }
        let local = self.schema_of(given)?;
        let member_name = &self.file.aggregates.get(local as usize)?.name;
        let foreign = there.file;
        let member = foreign
            .aggregates
            .iter()
            .position(|aggregate| &aggregate.name == member_name)? as u32;
        let from = foreign.instances.iter().position(|instance| {
            matches!(instance.head, CheckedSourceInstanceHead::Nominal { schema } if schema == member)
                && instance.arguments.is_empty()
        })?;
        there.coerce(
            value,
            &SourceType::Aggregate { id: from as u32 },
            expected,
            id,
            ops,
        )
    }

    /// `value`, held as a `from`, in the shape a `to` is passed in. A member going where its
    /// sum is expected becomes tag, payload and zero padding; anything else must already be so.
    pub(crate) fn coerce(
        &self,
        value: &str,
        from: &SourceType,
        to: &SourceType,
        id: usize,
        ops: &mut Vec<String>,
    ) -> Option<String> {
        if from == to {
            return Some(value.to_owned());
        }
        if let (SourceType::Sum { .. }, SourceType::Sum { .. }) = (from, to) {
            return self.widen_sum(value, from, to, id, ops);
        }
        if let Some(placed) = self.into_number_case(value, from, to, id, ops) {
            return Some(placed);
        }
        if !matches!(to, SourceType::Sum { .. }) || !matches!(from, SourceType::Aggregate { .. }) {
            return Some(value.to_owned());
        }
        let member = self.schema_of(from)?;
        let holds = self
            .sum_cases(to)?
            .iter()
            .any(|variant| self.schema_of(variant) == Some(member));
        if !holds {
            return None;
        }
        // A member with nothing in it is held as its tag alone, which `to` may not use.
        let payload = if self.nullary(member) { "" } else { value };
        self.encode_member(payload, from, to, id, ops)
    }

    /// The registers a call gives back for the places it was lent `mut`.
    pub(crate) fn mutated_width(&self, callee: CheckedSourceCallee) -> Option<usize> {
        let target = self.callee(callee)?.1;
        let mut chosen = Vec::new();
        for &parameter in &target.mutated {
            chosen.push(*target.parameters.get(parameter as usize)?);
        }
        self.callee_parameter_width(callee, chosen.into_iter())
    }

    /// A copy of the definition of `declaration`, a function of another module, for LLVM to
    /// inline, when [`Facts::copyable`], and the functions of that module the copy calls, which
    /// are copyable too. Its linkage is `available_externally`, so the copy is never emitted
    /// itself, and a call LLVM keeps still goes to the module that defines it.
    pub(crate) fn inline_copy(
        &self,
        declaration: &Declaration,
    ) -> Option<(String, Vec<Declaration>)> {
        if declaration.external {
            return None;
        }
        let (dependency, function) =
            self.dependencies
                .iter()
                .enumerate()
                .find_map(|(dependency, module)| {
                    let function = module.checked().functions.iter().position(|function| {
                        qualified(module.name(), &function.name) == declaration.symbol
                    })?;
                    Some((dependency as u32, function))
                })?;
        if !self.copyable(dependency, function) {
            return None;
        }
        let module = self.dependencies.get(dependency as usize)?;
        // Every function the copy calls is defined in its module, not in this one.
        let defined_there: BTreeSet<usize> = (0..module.checked().functions.len()).collect();
        let there = Context {
            module: module.name(),
            facts: self.dependency(dependency)?,
            externals: &defined_there,
            texts: std::cell::RefCell::new(Vec::new()),
            slots: std::cell::RefCell::new(Vec::new()),
            scopes: std::cell::RefCell::new(Scopes::default()),
        };
        let signature = there.file.functions.get(function)?;
        let body = there.file.bodies.get(function)?.as_ref()?;
        let mut needed = Vec::new();
        let text = there.lower_function(signature, body, &mut needed).ok()?;
        if !there.texts.borrow().is_empty() {
            return None;
        }
        let (header, rest) = text.split_once(" attributes {")?;
        Some((
            format!(
                "{header} attributes {{llvm.linkage = #llvm.linkage<available_externally>, {rest}"
            ),
            needed,
        ))
    }

    /// The module `dependency` of this one, lowered as its own file.
    pub(crate) fn dependency_context(&self, dependency: u32) -> Option<Context<'_>> {
        let module = self.dependencies.get(dependency as usize)?;
        Some(Context {
            module: module.name(),
            facts: self.dependency(dependency)?,
            externals: self.externals,
            texts: std::cell::RefCell::new(Vec::new()),
            slots: std::cell::RefCell::new(Vec::new()),
            scopes: std::cell::RefCell::new(Scopes::default()),
        })
    }

    /// The attributes a function of another module named `@"module.name"` is declared with.
    pub(crate) fn imported_attributes(&self, target: &str) -> String {
        let found =
            self.dependencies
                .iter()
                .enumerate()
                .find_map(|(dependency, module)| {
                    let function =
                        module.checked().functions.iter().position(|function| {
                            qualified(module.name(), &function.name) == target
                        })?;
                    Some(CheckedSourceCallee::Dependency {
                        dependency: dependency as u32,
                        function: function as u32,
                    })
                });
        function_attributes(found.map_or(Purity::NONE, |callee| self.purity(callee)))
    }
}

/// A call of machine code: its bytes, run in place by one `llvm.inline_asm`. Each number of the
/// arguments goes in the register its code names for it, the result comes from the first of its
/// result registers, and every register it may change is an output, never a clobber.
fn lower_code(
    code: &typecheck::MachineCode,
    operands: &[String],
    results: Option<(&str, usize)>,
    ops: &mut Vec<String>,
) -> Option<()> {
    let wanted = results.map_or(0, |(_, count)| count);
    if operands.len() > code.arguments.len() || wanted > code.results.len().min(1) {
        return None;
    }
    let mut outputs: Vec<&str> = code.results[..wanted].iter().map(String::as_str).collect();
    for register in &code.destroyed {
        if !outputs.contains(&register.as_str()) {
            outputs.push(register);
        }
    }
    let mut constraints: Vec<String> = outputs.iter().map(|name| format!("={{{name}}}")).collect();
    constraints.extend(
        code.arguments[..operands.len()]
            .iter()
            .map(|name| format!("{{{name}}}")),
    );
    constraints.push("~{memory}".to_owned());
    let template = format!(
        ".byte {}",
        code.bytes
            .iter()
            .map(u8::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    );
    let id = ops.len();
    let result = match outputs.len() {
        0 => "()".to_owned(),
        1 => "i64".to_owned(),
        count => register_struct(count),
    };
    let name = match (outputs.len(), results) {
        (0, _) => String::new(),
        (1, Some((name, _))) => format!("{name} = "),
        _ => format!("%code{id} = "),
    };
    ops.push(format!(
        "    {name}llvm.inline_asm has_side_effects \"{template}\", \"{}\" {} : ({}) -> {result}",
        constraints.join(","),
        operands.join(", "),
        vec!["i64"; operands.len()].join(", "),
    ));
    if let Some((name, 1)) = results
        && outputs.len() > 1
    {
        ops.push(format!(
            "    {name} = llvm.extractvalue %code{id}[0] : {result}"
        ));
    }
    Some(())
}
