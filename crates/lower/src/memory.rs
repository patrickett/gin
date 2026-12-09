//! Addresses and memory operations.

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
        let layout = typecheck::record_layout_in_file(self.file, *ty)?;
        for (field, place) in aggregate.fields.iter().zip(&layout.fields) {
            let offset = base.checked_add(place.offset)?;
            match self.memory_element(&field.ty) {
                Some((bits, signed)) if place.size * 8 == u64::from(bits) => {
                    fields.push((offset, bits, signed));
                }
                Some(_) => return None,
                None => self.memory_fields(&field.ty, offset, fields)?,
            }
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
