//! Addresses and memory operations.
// TODO(compiler-knowledge): an address is an `i64` throughout lowering; take its width from the
// target's address width in core.target rather than fixing it here.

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

    /// What the array instance `array` holds in memory, one after another, and how many: the
    /// elements of its rows when it is an array of arrays. A length not known here is 0.
    pub(crate) fn element_in_memory(&self, array: u32) -> Option<(SourceType, u64)> {
        let instance = self.file.instances.get(array as usize)?;
        let (element, row) = typecheck::flat_element(self.file, *instance.arguments.first()?)?;
        let extent = match instance.head {
            CheckedSourceInstanceHead::Array { extent } => u64::from(extent),
            _ => 0,
        };
        Some((element, extent * u64::from(row)))
    }

    /// The memory of an array of `elements`, each number known: its bytes as the target reads them.
    pub(crate) fn static_bytes(
        &self,
        body: &typecheck::CheckedSourceBody,
        array: u32,
        elements: &[u32],
    ) -> Option<Vec<u8>> {
        let element = self.element_in_memory(array)?.0;
        let (size, fields) = match self.memory_element(&element) {
            Some((bits, signed)) => (u64::from(bits / 8), vec![(0, bits, signed)]),
            None => self.memory_record(&element)?,
        };
        let size = usize::try_from(size).ok()?;
        let mut bytes = vec![0; size.checked_mul(elements.len())?];
        for (at, element) in elements.iter().enumerate() {
            let mut numbers = Vec::new();
            typecheck::constant_numbers(&body.expressions, *element, &mut numbers)?;
            if numbers.len() != fields.len() {
                return None;
            }
            for (number, (offset, bits, _)) in numbers.into_iter().zip(&fields) {
                let start = at * size + usize::try_from(*offset).ok()?;
                let width = *bits as usize / 8;
                // TODO(compiler-knowledge): every target Gin builds for is little-endian.
                bytes
                    .get_mut(start..start + width)?
                    .copy_from_slice(number.as_i128().to_le_bytes().get(..width)?);
            }
        }
        Some(bytes)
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
        let layout = typecheck::record_layout_in_file(self.file, *ty)?;
        for (field, place) in aggregate.fields.iter().zip(&layout.fields) {
            let offset = base.checked_add(place.offset)?;
            match self.memory_element(&field.stored()) {
                Some((bits, signed)) if place.size * 8 == u64::from(bits) => {
                    fields.push((offset, bits, signed));
                }
                Some(_) => return None,
                None => self.memory_fields(&field.stored(), offset, fields)?,
            }
        }
        Some(())
    }

    /// The address and the index nodes `pointer` and `index` of memory operation `id` give,
    /// each in an `i64` register.
    pub(crate) fn address_operands(
        &self,
        body: &CheckedSourceBody,
        (pointer, index): (u32, u32),
        id: usize,
        values: &[Option<String>],
        ops: &mut Vec<String>,
    ) -> Option<(String, String)> {
        let operand = |node: u32, name: String, ops: &mut Vec<String>| {
            let value = values.get(node as usize)?.as_ref()?;
            let ty = &body.expressions[node as usize].ty;
            // Proved to be inside the array, so an index worked out in 128 bits fits 64.
            if self.wide_number(ty) {
                return Some(convert(value, self.held(ty)?, 64, &name, ops));
            }
            Some(self.to_register(value, ty, &name, ops))
        };
        Some((
            operand(pointer, format!("zq{id}"), ops)?,
            operand(index, format!("zi{id}"), ops)?,
        ))
    }

    /// 1 when two arrays of numbers are as long as each other and hold the same numbers, else 0:
    /// the lengths first, then each pair until one differs, so neither is read past its end.
    pub(crate) fn arrays_equal(
        &self,
        body: &CheckedSourceBody,
        id: usize,
        arrays: [u32; 2],
        lengths: [u32; 2],
        values: &[Option<String>],
        ops: &mut Vec<String>,
    ) -> Option<String> {
        let mut bases = Vec::with_capacity(2);
        for (side, (array, length)) in arrays.into_iter().zip(lengths).enumerate() {
            let SourceType::Array { id: instance } = body.expressions[array as usize].ty else {
                return None;
            };
            let element = *self
                .file
                .instances
                .get(instance as usize)?
                .arguments
                .first()?;
            let held = self.memory_element(&element)?;
            let name = id * 2 + side;
            let address = self.to_register(
                values.get(array as usize)?.as_ref()?,
                &body.expressions[array as usize].ty,
                &format!("eqa{name}"),
                ops,
            );
            let length = self.to_register(
                values.get(length as usize)?.as_ref()?,
                &body.expressions[length as usize].ty,
                &format!("eql{name}"),
                ops,
            );
            ops.push(format!(
                "    %eqp{name} = llvm.inttoptr {address} : i64 to !llvm.ptr"
            ));
            bases.push((format!("%eqp{name}"), length, held));
        }
        let [(left, count, left_held), (right, other_count, right_held)] =
            <[_; 2]>::try_from(bases).ok()?;
        // Numbers held alike are equal when their bits are; others are compared in full.
        let width = if left_held == right_held {
            left_held.0
        } else {
            128
        };
        ops.extend([
            format!("    %eqn{id} = arith.cmpi eq, {count}, {other_count} : i64"),
            format!("    %eqs{id} = scf.if %eqn{id} -> (i1) {{"),
            format!("      %eqz{id} = arith.constant 0 : i64"),
            format!("      %eqt{id} = arith.constant true"),
            format!(
                "      %eqw{id}:2 = scf.while (%eqi{id} = %eqz{id}, %eqy{id} = %eqt{id}) : (i64, i1) -> (i64, i1) {{"
            ),
            format!("        %eqm{id} = arith.cmpi ult, %eqi{id}, {count} : i64"),
            format!("        %eqg{id} = arith.andi %eqm{id}, %eqy{id} : i1"),
            format!("        scf.condition(%eqg{id}) %eqi{id}, %eqy{id} : i64, i1"),
            "      } do {".to_owned(),
            format!("      ^bb0(%eqj{id}: i64, %eqx{id}: i1):"),
        ]);
        let mut loaded = Vec::with_capacity(2);
        for (side, (base, (bits, signed))) in [(left, left_held), (right, right_held)]
            .into_iter()
            .enumerate()
        {
            let name = id * 2 + side;
            ops.push(format!(
                "        %eqe{name} = llvm.getelementptr {base}[%eqj{id}] : (!llvm.ptr, i64) -> !llvm.ptr, i{bits}"
            ));
            ops.push(format!(
                "        %eqv{name} = llvm.load %eqe{name} {{alignment = 1 : i64}} : !llvm.ptr -> i{bits}"
            ));
            let value = format!("%eqv{name}");
            loaded.push(convert(
                &value,
                (bits, signed),
                width,
                &format!("eqc{name}"),
                ops,
            ));
        }
        ops.extend([
            format!(
                "        %eqr{id} = arith.cmpi eq, {}, {} : i{width}",
                loaded[0], loaded[1]
            ),
            format!("        %eqo{id} = arith.constant 1 : i64"),
            format!("        %eqk{id} = arith.addi %eqj{id}, %eqo{id} : i64"),
            format!("        scf.yield %eqk{id}, %eqr{id} : i64, i1"),
            "      }".to_owned(),
            format!("      scf.yield %eqw{id}#1 : i1"),
            "    } else {".to_owned(),
            format!("      %eqf{id} = arith.constant false"),
            format!("      scf.yield %eqf{id} : i1"),
            "    }".to_owned(),
        ]);
        let (bits, _) = self.held(&body.expressions[id].ty)?;
        let same = format!("%eqs{id}");
        Some(convert(&same, (1, false), bits, &format!("eqb{id}"), ops))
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
}

/// Copy `bytes` bytes from the address in `source` to the address in `target` (both `i64`) by
/// loads and stores, calling nothing. The two may overlap, so the copy runs forward when the
/// target comes first and backward otherwise.
pub(crate) fn copy_bytes(
    name: &str,
    source: &str,
    target: &str,
    bytes: u64,
    ops: &mut Vec<String>,
) {
    if bytes == 0 {
        return;
    }
    let (words, tail) = (bytes / 8, bytes % 8);
    ops.push(format!(
        "    %cps{name} = llvm.inttoptr {source} : i64 to !llvm.ptr"
    ));
    ops.push(format!(
        "    %cpt{name} = llvm.inttoptr {target} : i64 to !llvm.ptr"
    ));
    ops.push(format!(
        "    %cpf{name} = arith.cmpi ule, {target}, {source} : i64"
    ));
    ops.push(format!("    %cpz{name} = arith.constant 0 : index"));
    ops.push(format!("    %cpo{name} = arith.constant 1 : index"));
    ops.push(format!("    scf.if %cpf{name} {{"));
    copy_run(name, "fw", (0, words, 8), false, ops);
    copy_run(name, "fb", (words * 8, tail, 1), false, ops);
    ops.push("    } else {".to_owned());
    copy_run(name, "bb", (words * 8, tail, 1), true, ops);
    copy_run(name, "bw", (0, words, 8), true, ops);
    ops.push("    }".to_owned());
}

/// Copy `count` pieces of `size` bytes each, the first `start` bytes in, last first when
/// `backward`.
fn copy_run(
    name: &str,
    run: &str,
    (start, count, size): (u64, u64, u64),
    backward: bool,
    ops: &mut Vec<String>,
) {
    if count == 0 {
        return;
    }
    let id = format!("{name}{run}");
    ops.push(format!("    %cpn{id} = arith.constant {count} : index"));
    ops.push(format!(
        "    scf.for %cpi{id} = %cpz{name} to %cpn{id} step %cpo{name} {{"
    ));
    let piece = if backward {
        ops.push(format!(
            "      %cpl{id} = arith.subi %cpn{id}, %cpo{name} : index"
        ));
        ops.push(format!(
            "      %cpr{id} = arith.subi %cpl{id}, %cpi{id} : index"
        ));
        format!("%cpr{id}")
    } else {
        format!("%cpi{id}")
    };
    let bits = size * 8;
    ops.push(format!(
        "      %cpk{id} = arith.index_cast {piece} : index to i64"
    ));
    ops.push(format!("      %cpw{id} = arith.constant {size} : i64"));
    ops.push(format!("      %cpb{id} = arith.constant {start} : i64"));
    ops.push(format!(
        "      %cpm{id} = arith.muli %cpk{id}, %cpw{id} : i64"
    ));
    ops.push(format!(
        "      %cpa{id} = arith.addi %cpm{id}, %cpb{id} : i64"
    ));
    ops.push(format!(
        "      %cpx{id} = llvm.getelementptr %cps{name}[%cpa{id}] : (!llvm.ptr, i64) -> !llvm.ptr, i8"
    ));
    ops.push(format!(
        "      %cpy{id} = llvm.getelementptr %cpt{name}[%cpa{id}] : (!llvm.ptr, i64) -> !llvm.ptr, i8"
    ));
    ops.push(format!(
        "      %cpv{id} = llvm.load %cpx{id} {{alignment = 1 : i64}} : !llvm.ptr -> i{bits}"
    ));
    ops.push(format!(
        "      llvm.store %cpv{id}, %cpy{id} {{alignment = 1 : i64}} : i{bits}, !llvm.ptr"
    ));
    ops.push("    }".to_owned());
}
