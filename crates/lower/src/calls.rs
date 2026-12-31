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
        let mut taken = Vec::new();
        for ty in &target.parameters {
            taken.extend(self.callee_registers(callee, ty)?);
        }
        if taken.len() != operands.len() {
            return None;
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
            taken.push(None);
        }
        let operands = &operands[..];
        let mut given_back = match target.result_borrow {
            Some(_) => vec![None],
            None => self.callee_registers(callee, &target.result)?,
        };
        if target.code.is_none() {
            for &parameter in &target.mutated {
                let ty = target.parameters.get(parameter as usize)?;
                given_back.extend(self.callee_registers(callee, ty)?);
            }
        }
        if given_back.len() != results.map_or(0, |(_, count)| count) {
            return None;
        }
        let foreign = target.code.is_some() || self.defined_elsewhere(callee);
        self.reach(callee, foreign, &symbol, &taken, &given_back, declarations);
        let types = |passed: &[Option<Held>]| {
            passed
                .iter()
                .map(|passed| passed_type(*passed))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let (prefix, result) = match results {
            Some((name, 1)) => (format!("{name} = "), format!(" -> {}", types(&given_back))),
            Some((name, count)) => (
                format!("{name}:{count} = "),
                format!(" -> ({})", types(&given_back)),
            ),
            None => (String::new(), " -> ()".to_string()),
        };
        let types = types(&taken);
        ops.push(format!(
            "    {prefix}func.call {symbol}({}) : ({types}){result}",
            operands.join(", ")
        ));
        Some(())
    }

    fn defined_elsewhere(&self, callee: CheckedSourceCallee) -> bool {
        match callee {
            CheckedSourceCallee::Dependency { .. } => true,
            CheckedSourceCallee::Local { function } => {
                self.externals.contains(&(function as usize))
            }
        }
    }

    /// Records that `callee` is used: one of this module is lowered too, another is declared.
    fn reach(
        &self,
        callee: CheckedSourceCallee,
        foreign: bool,
        symbol: &str,
        parameters: &[Option<Held>],
        results: &[Option<Held>],
        declarations: &mut Vec<Declaration>,
    ) {
        if let CheckedSourceCallee::Local { function } = callee
            && !foreign
        {
            self.called.borrow_mut().insert(function as usize);
        }
        if foreign && !declarations.iter().any(|known| known.symbol == symbol) {
            declarations.push(Declaration {
                symbol: symbol.to_owned(),
                attributes: function_attributes(self.purity(callee)),
                parameters: parameters.to_vec(),
                results: results.to_vec(),
            });
        }
    }

    /// The address of `callee`, held as a number, so it is passed like one.
    pub(crate) fn function_address(
        &self,
        callee: CheckedSourceCallee,
        id: usize,
        ops: &mut Vec<String>,
        declarations: &mut Vec<Declaration>,
    ) -> Option<String> {
        let (symbol, target) = self.callee(callee)?;
        let mut taken = Vec::new();
        for ty in &target.parameters {
            taken.extend(self.callee_registers(callee, ty)?);
        }
        let given_back = self.callee_registers(callee, &target.result)?;
        let foreign = self.defined_elsewhere(callee);
        self.reach(callee, foreign, &symbol, &taken, &given_back, declarations);
        let types = |passed: &[Option<Held>]| {
            passed
                .iter()
                .map(|passed| passed_type(*passed))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let signature = format!("({}) -> {}", types(&taken), types(&given_back));
        ops.push(format!(
            "    %fr{id} = func.constant {symbol} : {signature}"
        ));
        ops.push(format!(
            "    %fp{id} = builtin.unrealized_conversion_cast %fr{id} : {signature} to !llvm.ptr"
        ));
        ops.push(format!(
            "    %fa{id} = llvm.ptrtoint %fp{id} : !llvm.ptr to i64"
        ));
        Some(format!("%fa{id}"))
    }

    /// A call of the function whose address is `target`, of the function type `signature`: numbers
    /// are passed and given back as a direct call of such a function passes them.
    pub(crate) fn indirect_call(
        &self,
        signature: u32,
        target: &str,
        arguments: &[String],
        id: usize,
        ops: &mut Vec<String>,
    ) -> Option<String> {
        let parts = &self.file.instances.get(signature as usize)?.arguments;
        let (result, parameters) = parts.split_last()?;
        if parameters.len() != arguments.len() {
            return None;
        }
        let mut passed = Vec::with_capacity(parts.len());
        for part in parts {
            let [register] = self.passed_registers(part)?[..] else {
                return None;
            };
            passed.push(register);
        }
        let result_passed = passed.pop()?;
        let taken = passed
            .iter()
            .map(|passed| signature_type(*passed))
            .collect::<Vec<_>>()
            .join(", ");
        let mut operands = Vec::with_capacity(arguments.len());
        for (at, (argument, (parameter, register))) in arguments
            .iter()
            .zip(parameters.iter().zip(&passed))
            .enumerate()
        {
            let held = self.held(parameter)?.0;
            let bits = register.map_or(64, |register| register.0);
            operands.push(convert(
                argument,
                (held, self.held(parameter)?.1),
                bits,
                &format!("ic{id}_{at}"),
                ops,
            ));
        }
        ops.push(format!(
            "    %ip{id} = llvm.inttoptr {target} : i64 to !llvm.ptr"
        ));
        let back = signature_type(result_passed);
        let back = match result_passed {
            Some(_) => format!("({back})"),
            None => back,
        };
        ops.push(format!(
            "    %ir{id} = llvm.call %ip{id}({}) : !llvm.ptr, ({taken}) -> {back}",
            operands.join(", ")
        ));
        let (bits, signed) = self.held(result)?;
        let given = result_passed.map_or(64, |register| register.0);
        Some(convert(
            &format!("%ir{id}"),
            (given, signed),
            bits,
            &format!("iz{id}"),
            ops,
        ))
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
        let passed = self.callee_registers(callee, expected)?;
        let local = |ops: &mut Vec<String>| {
            let value = self.coerce(value, given, expected, id, ops)?;
            self.to_passed(&value, expected, &passed, &format!("za{id}"), ops)
        };
        let CheckedSourceCallee::Dependency { dependency, .. } = callee else {
            return local(ops);
        };
        if !self.module_world_differs() {
            return local(ops);
        }
        if !matches!(expected, SourceType::Sum { .. }) {
            // Anything but a sum is passed in its registers as it is.
            return self.to_passed(value, given, &passed, &format!("za{id}"), ops);
        }
        let there = self.dependency_context(dependency)?;
        let value = self.coerce_there(value, given, &there, callee, expected, id, ops)?;
        reshape(
            &value,
            &there.kinds(expected)?,
            &passed_kinds(&passed),
            &format!("za{id}"),
            ops,
        )
    }

    /// A sum, a member or a number of this module, `value`, as the sum `expected` of `there`,
    /// the module `callee` is in, in the registers `there` holds it in.
    #[allow(clippy::too_many_arguments)]
    fn coerce_there(
        &self,
        value: &str,
        given: &SourceType,
        there: &Context<'_>,
        callee: CheckedSourceCallee,
        expected: &SourceType,
        id: usize,
        ops: &mut Vec<String>,
    ) -> Option<String> {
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
            return self.reencode_into(value, given, there, expected, target, id, ops);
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
        if !matches!(to, SourceType::Sum { .. }) {
            return Some(self.retype(value, from, to, &format!("zk{id}"), ops));
        }
        if !matches!(from, SourceType::Aggregate { .. }) {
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
        let (payload, kinds) = match self.nullary(member) {
            true => ("", Vec::new()),
            false => (value, self.kinds(from)?),
        };
        self.encode_member(payload, &kinds, from, to, id, ops)
    }

    /// The registers a call gives back for the places it was lent `mut`.
    pub(crate) fn mutated_width(&self, callee: CheckedSourceCallee) -> Option<usize> {
        let target = self.callee(callee)?.1;
        // Machine code writes the arrays it is lent where they are and hands nothing back.
        if target.code.is_some() {
            return Some(0);
        }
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
            called: std::cell::RefCell::new(BTreeSet::new()),
            statics: std::cell::RefCell::new(Vec::new()),
            kept: std::cell::RefCell::new(BTreeSet::new()),
            slots: std::cell::RefCell::new(Vec::new()),
            scopes: std::cell::RefCell::new(Scopes::default()),
            passed: std::cell::RefCell::new(Vec::new()),
        };
        let signature = there.file.functions.get(function)?;
        let body = there.file.bodies.get(function)?.as_ref()?;
        let mut needed = Vec::new();
        let text = there.lower_function(signature, body, &mut needed).ok()?;
        if !there.statics.borrow().is_empty() {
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
            called: std::cell::RefCell::new(BTreeSet::new()),
            statics: std::cell::RefCell::new(Vec::new()),
            kept: std::cell::RefCell::new(BTreeSet::new()),
            slots: std::cell::RefCell::new(Vec::new()),
            scopes: std::cell::RefCell::new(Scopes::default()),
            passed: std::cell::RefCell::new(Vec::new()),
        })
    }
}
