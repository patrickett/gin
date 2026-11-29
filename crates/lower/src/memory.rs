//! Addresses, memory operations and `#instruction` calls.

use super::*;

impl Context<'_> {
    /// A record held in memory: its size in bytes, and the byte offset, width in bits and sign
    /// of each number in it, laid out as `#size` and `#alignment` say. The numbers of a record
    /// it holds follow in place, in field order, as they do in its registers.
    pub(crate) fn memory_record(&self, ty: &SourceType) -> Option<(u64, Vec<(u64, u32, bool)>)> {
        let (size, _) = typecheck::layout_in_file(self.file, *ty)?;
        let mut fields = Vec::new();
        self.memory_fields(ty, 0, &mut fields)?;
        Some((size, fields))
    }

    fn memory_fields(
        &self,
        ty: &SourceType,
        base: u64,
        fields: &mut Vec<(u64, u32, bool)>,
    ) -> Option<()> {
        let SourceType::Aggregate { id } = ty else {
            return None;
        };
        let CheckedSourceInstanceHead::Nominal { schema } =
            self.file.instances.get(*id as usize)?.head
        else {
            return None;
        };
        let aggregate = self.file.aggregates.get(schema as usize)?;
        if aggregate.kind != AggregateKind::Record {
            return None;
        }
        let mut offset = base;
        for field in &aggregate.fields {
            let (bytes, alignment) = typecheck::layout_in_file(self.file, field.ty)?;
            offset = offset.next_multiple_of(alignment);
            match self.memory_element(&field.ty) {
                Some((bits, signed)) if bytes * 8 == u64::from(bits) => {
                    fields.push((offset, bits, signed));
                }
                Some(_) => return None,
                None => self.memory_fields(&field.ty, offset, fields)?,
            }
            offset += bytes;
        }
        Some(())
    }

    /// The address of record `index` of `pointer`, where each record takes `size` bytes.
    pub(crate) fn record_address(
        &self,
        id: usize,
        pointer: &str,
        index: &str,
        size: u64,
        ops: &mut Vec<String>,
    ) -> String {
        ops.push(format!(
            "    %base{id} = llvm.inttoptr {pointer} : i64 to !llvm.ptr"
        ));
        ops.push(format!("    %size{id} = arith.constant {size} : i64"));
        ops.push(format!("    %at{id} = arith.muli {index}, %size{id} : i64"));
        ops.push(format!(
            "    %addr{id} = llvm.getelementptr %base{id}[%at{id}] : (!llvm.ptr, i64) -> !llvm.ptr, i8"
        ));
        format!("%addr{id}")
    }

    /// The address of the field `offset` bytes into the record at `base`.
    pub(crate) fn field_address(
        &self,
        id: usize,
        field: usize,
        base: &str,
        offset: u64,
        ops: &mut Vec<String>,
    ) -> String {
        ops.push(format!(
            "    %off{id}_{field} = arith.constant {offset} : i64"
        ));
        ops.push(format!(
            "    %addr{id}_{field} = llvm.getelementptr {base}[%off{id}_{field}] : (!llvm.ptr, i64) -> !llvm.ptr, i8"
        ));
        format!("%addr{id}_{field}")
    }

    /// The address of element `index` of `pointer`, an `i64` register holding an address.
    pub(crate) fn memory_address(
        &self,
        id: usize,
        pointer: &str,
        index: &str,
        bits: u32,
        ops: &mut Vec<String>,
    ) -> String {
        ops.push(format!(
            "    %base{id} = llvm.inttoptr {pointer} : i64 to !llvm.ptr"
        ));
        ops.push(format!(
            "    %addr{id} = llvm.getelementptr %base{id}[{index}] : (!llvm.ptr, i64) -> !llvm.ptr, i{bits}"
        ));
        format!("%addr{id}")
    }

    /// One `llvm.inline_asm`. Outputs number first, then the symbols in the order the
    /// function names them, then the registers going in; `$name` in the text becomes the
    /// number of that name's operand.
    pub(crate) fn lower_instruction(
        &self,
        call: Instruction<'_>,
        (input, output): (&typecheck::CheckedSourceBodyExpr, &SourceType),
        values: &[Option<String>],
        ops: &mut Vec<String>,
        declarations: &mut Vec<Declaration>,
    ) -> Option<Option<String>> {
        let CheckedSourceBodyKind::Construct { schema, fields } = &input.kind else {
            return None;
        };
        let inputs = self.registers(*schema)?;
        let outputs = self.record_registers(output)?;
        if inputs.len() != fields.len() {
            return None;
        }
        let mut constraints: Vec<String> =
            outputs.iter().map(|name| format!("={{{name}}}")).collect();
        let mut operands = Vec::new();
        let mut types = Vec::new();
        for (index, (_, symbol)) in call.symbols.iter().enumerate() {
            let address = format!("%symbol{}_{index}", call.id);
            self.symbol_address(symbol, &address, ops, declarations)?;
            constraints.push("s".to_owned());
            operands.push(address);
            types.push("!llvm.ptr".to_owned());
        }
        for (register, field) in inputs.iter().zip(fields) {
            constraints.push(format!("{{{register}}}"));
            operands.push(values.get(*field as usize)?.clone()?);
            types.push("i64".to_owned());
        }
        constraints.extend(["~{memory}".to_owned(), "~{cc}".to_owned()]);
        // `;` separates instructions in the text, and each goes on its own line: a newline is
        // what every assembler accepts, and some (Apple's) read `;` as a comment. The text
        // sits in an MLIR string, where a quote and a newline are written as their codes.
        let template = place_symbols(call.text, outputs.len(), call.symbols)?
            .split(';')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(|part| part.replace('"', "\\22"))
            .collect::<Vec<_>>()
            .join("\\0A");
        let (name, result) = match outputs.len() {
            0 => (String::new(), "()".to_owned()),
            1 => (format!("%asm{} = ", call.id), "i64".to_owned()),
            count => (format!("%asm{} = ", call.id), register_struct(count)),
        };
        ops.push(format!(
            "    {name}llvm.inline_asm has_side_effects \"{template}\", \"{}\" {} : ({}) -> {result}",
            constraints.join(","),
            operands.join(", "),
            types.join(", "),
        ));
        Some((!outputs.is_empty()).then(|| format!("%asm{}", call.id)))
    }

    /// The address of the symbol named `symbol` as the pointer `address`. A function this
    /// module defines is taken through a constant of its own type, which the lowering to
    /// LLVM reconciles into its address; any other name is an external symbol, declared
    /// with no signature because only its address is wanted.
    pub(crate) fn symbol_address(
        &self,
        symbol: &str,
        address: &str,
        ops: &mut Vec<String>,
        declarations: &mut Vec<Declaration>,
    ) -> Option<()> {
        // A function of this module, or of a module it imports: the address of one that the
        // module also calls must come from the one declaration the call uses.
        let local = self.file.functions.iter().find(|function| {
            function.instruction.is_none()
                && !compile_time_only(self.file, function)
                && self.defined_name(&function.name) == symbol
        });
        let imported = self.dependencies.iter().find_map(|module| {
            let function = module.checked().functions.iter().find(|function| {
                function.instruction.is_none()
                    && !compile_time_only(module.checked(), function)
                    && format!("{}.{}", module.name(), function.name) == symbol
            })?;
            Some((qualified(module.name(), &function.name), function))
        });
        let found = local
            .map(|function| (self.symbol(&function.name), function, false))
            .or_else(|| imported.map(|(target, function)| (target, function, true)));
        if let Some((target, function, declare)) = found {
            let parameters = vec!["i64"; function.parameters.len()].join(", ");
            let result = match &function.result {
                SourceType::Unit => "()".to_owned(),
                ty => self.machine_type(ty)?.to_owned(),
            };
            if declare && !declarations.iter().any(|known| known.symbol == target) {
                declarations.push(Declaration {
                    symbol: target.clone(),
                    attributes: self.imported_attributes(&target),
                    parameters: function.parameters.len(),
                    results: self.register_width(&function.result)?,
                    external: false,
                });
            }
            ops.push(format!(
                "    {address}_f = func.constant {target} : ({parameters}) -> {result}"
            ));
            ops.push(format!(
                "    {address} = builtin.unrealized_conversion_cast {address}_f : ({parameters}) -> {result} to !llvm.ptr"
            ));
            return Some(());
        }
        let target = mlir_symbol(symbol);
        if !declarations.iter().any(|known| known.symbol == target) {
            declarations.push(Declaration {
                symbol: target.clone(),
                attributes: String::new(),
                parameters: 0,
                results: 0,
                external: true,
            });
        }
        ops.push(format!(
            "    {address} = llvm.mlir.addressof {target} : !llvm.ptr"
        ));
        Some(())
    }
}

/// Copy `bytes` bytes from the address in `source` to the address in `target` (both `i64`).
pub(crate) fn copy_bytes(
    name: &str,
    source: &str,
    target: &str,
    bytes: u64,
    ops: &mut Vec<String>,
) {
    ops.push(format!(
        "    %cps{name} = llvm.inttoptr {source} : i64 to !llvm.ptr"
    ));
    ops.push(format!(
        "    %cpt{name} = llvm.inttoptr {target} : i64 to !llvm.ptr"
    ));
    ops.push(format!(
        "    %cpn{name} = llvm.mlir.constant({bytes} : i64) : i64"
    ));
    ops.push(format!("    \"llvm.intr.memmove\"(%cpt{name}, %cps{name}, %cpn{name}) <{{isVolatile = false}}> : (!llvm.ptr, !llvm.ptr, i64) -> ()"));
}
