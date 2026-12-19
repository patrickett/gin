//! Counted loops and `while` loops, and the values each pass carries.

use super::*;

impl Context<'_> {
    /// `for counter in start to end`, inclusive, as an `scf.for` that yields what it carries.
    #[allow(clippy::too_many_arguments)] // the lowering walk threads its state explicitly
    pub(crate) fn lower_loop(
        &self,
        body: &CheckedSourceBody,
        id: usize,
        (start, end, counter, body_start): (u32, u32, u32, u32),
        carried: &[typecheck::CheckedSourceLoopCarry],
        nesting: &[u32],
        values: &mut Vec<Option<String>>,
        ops: &mut Vec<String>,
        declarations: &mut Vec<Declaration>,
    ) -> Option<()> {
        if ![start, end, counter]
            .into_iter()
            .all(|node| fits_i64(&body.expressions[node as usize].ty))
        {
            return None;
        }
        // The upper bound of `scf.for` is exclusive, so the loop is run to `end + 1`; that
        // would wrap if the domain of `end` reaches the largest 64-bit number.
        let SourceType::Integer { upper, .. } = body.expressions[end as usize].ty else {
            return None;
        };
        if upper.to_i128()? >= i128::from(i64::MAX) {
            return None;
        }
        // Each carried value is one register or, for a record, several.
        let widths = self.carry_widths(body, carried)?;
        for (carry, width) in carried.iter().zip(&widths) {
            if *width == 1
                && matches!(
                    body.expressions[carry.placeholder as usize].ty,
                    SourceType::Integer { .. }
                )
                && !fits_i64(&body.expressions[carry.placeholder as usize].ty)
            {
                return None;
            }
        }
        let total: usize = widths.iter().sum();
        let kinds = self.carry_kinds(body, carried)?;
        let types = kind_types(&kinds);
        let named = |prefix: &str, index: usize| -> Vec<String> {
            if widths[index] == 1 {
                vec![format!("%{prefix}{id}_{index}")]
            } else {
                (0..widths[index])
                    .map(|r| format!("%{prefix}{id}_{index}_{r}"))
                    .collect()
            }
        };
        let bound = |node: u32, name: String, ops: &mut Vec<String>| {
            let value = values.get(node as usize)?.as_ref()?;
            Some(self.to_register(value, &body.expressions[node as usize].ty, &name, ops))
        };
        let low = bound(start, format!("zs{id}"), ops)?;
        let high = bound(end, format!("ze{id}"), ops)?;
        ops.push(format!("    %one{id} = arith.constant 1 : i64"));
        ops.push(format!("    %last{id} = arith.addi {high}, %one{id} : i64"));
        ops.push(format!(
            "    %lb{id} = arith.index_cast {low} : i64 to index"
        ));
        ops.push(format!(
            "    %ub{id} = arith.index_cast %last{id} : i64 to index"
        ));
        ops.push(format!("    %step{id} = arith.constant 1 : index"));
        // A loop that carries nothing has no results to name.
        let mut header = if total > 0 {
            format!("    %loop{id}")
        } else {
            "    ".to_owned()
        };
        if total > 1 {
            header.push_str(&format!(":{total}"));
        }
        if total > 0 {
            header.push_str(" = ");
        }
        header.push_str(&format!(
            "scf.for %iv{id} = %lb{id} to %ub{id} step %step{id}"
        ));
        if total > 0 {
            let mut accumulators = Vec::new();
            for (index, carry) in carried.iter().enumerate() {
                let initial = values.get(carry.initial as usize)?.clone()?;
                let initial = self.carried_registers(
                    body,
                    carry,
                    (initial, carry.initial),
                    format!("fi{id}_{index}"),
                    ops,
                );
                let parts: Vec<&str> = initial.split(", ").collect();
                if parts.len() != widths[index] {
                    return None;
                }
                for (name, part) in named("acc", index).into_iter().zip(parts) {
                    accumulators.push(format!("{name} = {part}"));
                }
            }
            header.push_str(&format!(
                " iter_args({}) -> ({types})",
                accumulators.join(", ")
            ));
        }
        header.push_str(" {");
        ops.push(header);
        ops.push(format!(
            "      %cnt{id} = arith.index_cast %iv{id} : index to i64"
        ));
        let count = &body.expressions[counter as usize].ty;
        values[counter as usize] =
            Some(self.out_of_register(&format!("%cnt{id}"), count, &format!("zt{id}"), ops));
        for (index, carry) in carried.iter().enumerate() {
            values[carry.placeholder as usize] = self.carried_value(
                body,
                carry,
                named("acc", index),
                format!("fa{id}_{index}"),
                ops,
            );
        }
        self.lower_range(
            body,
            body_start as usize..id,
            nesting[id] + 1,
            nesting,
            values,
            ops,
            declarations,
        )?;
        if total > 0 {
            let mut nexts = Vec::new();
            for (index, carry) in carried.iter().enumerate() {
                let next = values.get(carry.next as usize)?.clone()?;
                let next = self.carried_registers(
                    body,
                    carry,
                    (next, carry.next),
                    format!("fn{id}_{index}"),
                    ops,
                );
                let parts: Vec<String> = next.split(", ").map(str::to_owned).collect();
                if parts.len() != widths[index] {
                    return None;
                }
                nexts.extend(parts);
            }
            ops.push(format!("      scf.yield {} : {types}", nexts.join(", ")));
        }
        ops.push("    }".to_string());
        Some(())
    }

    /// The kinds of the registers a loop carries its values in, one value after another.
    pub(crate) fn carry_kinds(
        &self,
        body: &CheckedSourceBody,
        carried: &[typecheck::CheckedSourceLoopCarry],
    ) -> Option<Vec<Held>> {
        let mut kinds = Vec::new();
        for carry in carried {
            kinds.extend(self.register_kinds(&body.expressions[carry.placeholder as usize].ty)?);
        }
        Some(kinds)
    }

    /// A value a loop carries, the value of node `node`, as the registers it is carried in: a
    /// 128-bit number is split into its low and high bits, and any other value is held as the
    /// carried value is.
    pub(crate) fn carried_registers(
        &self,
        body: &CheckedSourceBody,
        carry: &typecheck::CheckedSourceLoopCarry,
        (value, node): (String, u32),
        name: String,
        ops: &mut Vec<String>,
    ) -> String {
        let ty = &body.expressions[carry.placeholder as usize].ty;
        if self.wide_number(ty) {
            split_wide(&value, name, ops)
        } else {
            self.retype(&value, &body.expressions[node as usize].ty, ty, &name, ops)
        }
    }

    /// The value a loop's carried `registers` hold, the reverse of `carried_registers`.
    pub(crate) fn carried_value(
        &self,
        body: &CheckedSourceBody,
        carry: &typecheck::CheckedSourceLoopCarry,
        registers: Vec<String>,
        name: String,
        ops: &mut Vec<String>,
    ) -> Option<String> {
        let ty = &body.expressions[carry.placeholder as usize].ty;
        if !self.wide_number(ty) {
            return Some(registers.join(", "));
        }
        let [low, high] = <[String; 2]>::try_from(registers).ok()?;
        Some(join_wide(&[low, high], name, ops))
    }

    /// `while left <comparison> right do body` as an `scf.while` that carries what the body
    /// assigns. The condition is computed from the carried values in the `before` region and
    /// forwarded with `scf.condition`; the body runs in the `do` region on what it was given.
    /// A region cannot see the other's values, so each names the carried values for itself.
    #[allow(clippy::too_many_arguments)] // the lowering walk threads its state explicitly
    pub(crate) fn lower_while(
        &self,
        body: &CheckedSourceBody,
        id: usize,
        (comparison, negated, left, right, body_start, split): (
            typecheck::InfixOperator,
            bool,
            u32,
            u32,
            u32,
            u32,
        ),
        exit: Option<u32>,
        carried: &[typecheck::CheckedSourceLoopCarry],
        nesting: &[u32],
        values: &mut Vec<Option<String>>,
        ops: &mut Vec<String>,
        declarations: &mut Vec<Declaration>,
    ) -> Option<()> {
        let count = carried.len();
        let operands = [left, right].map(|node| &body.expressions[node as usize].ty);
        let predicate = match (comparison, negated) {
            (typecheck::InfixOperator::Equal, true) => {
                comparison_predicate(comparison, operands).map(|_| "ne")
            }
            _ => comparison_predicate(comparison, operands),
        }?;
        // Each carried value is one register or, for a record, several.
        let widths = self.carry_widths(body, carried)?;
        for (carry, width) in carried.iter().zip(&widths) {
            if *width == 1 && !fits_register(&body.expressions[carry.placeholder as usize].ty) {
                // A domain or pointer is one register; a plain number must fit one.
                if matches!(
                    body.expressions[carry.placeholder as usize].ty,
                    SourceType::Integer { .. }
                ) {
                    return None;
                }
            }
        }
        let total: usize = widths.iter().sum();
        let kinds = self.carry_kinds(body, carried)?;
        let types = kind_types(&kinds);
        // The registers of carry `index`, named `prefix{id}_{index}` (`_{r}` when several).
        let named = |prefix: &str, index: usize| -> Vec<String> {
            if widths[index] == 1 {
                vec![format!("%{prefix}{id}_{index}")]
            } else {
                (0..widths[index])
                    .map(|r| format!("%{prefix}{id}_{index}_{r}"))
                    .collect()
            }
        };
        let mut initials = Vec::new();
        for (index, carry) in carried.iter().enumerate() {
            let initial = values.get(carry.initial as usize)?.clone()?;
            let initial = self.carried_registers(
                body,
                carry,
                (initial, carry.initial),
                format!("wi{id}_{index}"),
                ops,
            );
            let parts: Vec<&str> = initial.split(", ").collect();
            if parts.len() != widths[index] {
                return None;
            }
            for (name, part) in named("acc", index).into_iter().zip(parts) {
                initials.push(format!("{name} = {part}"));
            }
        }
        // A loop that carries nothing has no results to name and no types to forward.
        let mut header = if total > 0 {
            format!("    %loop{id}")
        } else {
            "   ".to_owned()
        };
        if total > 1 {
            header.push_str(&format!(":{total}"));
        }
        if total > 0 {
            header.push_str(&format!(
                " = scf.while ({}) : ({types}) -> ({types}) {{",
                initials.join(", ")
            ));
        } else {
            header.push_str(" scf.while : () -> () {");
        }
        ops.push(header);
        // The condition, from the values carried into the pass.
        for (index, carry) in carried.iter().enumerate() {
            values[carry.placeholder as usize] = self.carried_value(
                body,
                carry,
                named("acc", index),
                format!("wa{id}_{index}"),
                ops,
            );
        }
        self.lower_range(
            body,
            body_start as usize..split as usize,
            nesting[id] + 1,
            nesting,
            values,
            ops,
            declarations,
        )?;
        let left = values.get(left as usize)?.clone()?;
        let right = values.get(right as usize)?.clone()?;
        self.compare(
            &format!("wc{id}"),
            predicate,
            (&left, &right),
            operands,
            ops,
        )?;
        // A `return` in the body sets the flag; the loop goes on only while it is still zero.
        let mut condition = format!("%wc{id}");
        if let Some(flag) = exit {
            let offset: usize = widths.get(..flag as usize)?.iter().sum();
            let (bits, _) = *kinds.get(offset)?;
            ops.push(format!("      %wz{id} = arith.constant 0 : i{bits}"));
            ops.push(format!(
                "      %wn{id} = arith.cmpi eq, {}, %wz{id} : i{bits}",
                named("acc", flag as usize).join(", ")
            ));
            ops.push(format!("      %wa{id} = arith.andi %wc{id}, %wn{id} : i1"));
            condition = format!("%wa{id}");
        }
        let forwarded = (0..count)
            .flat_map(|index| named("acc", index))
            .collect::<Vec<_>>()
            .join(", ");
        if total > 0 {
            ops.push(format!(
                "      scf.condition({condition}) {forwarded} : {types}"
            ));
        } else {
            ops.push(format!("      scf.condition({condition})"));
        }
        // The body, on the values the condition let through.
        let arguments = (0..count)
            .flat_map(|index| named("arg", index))
            .zip(&kinds)
            .map(|(name, (bits, _))| format!("{name}: i{bits}"))
            .collect::<Vec<_>>()
            .join(", ");
        ops.push("    } do {".to_string());
        if total > 0 {
            ops.push(format!("    ^bb0({arguments}):"));
        }
        for (index, carry) in carried.iter().enumerate() {
            values[carry.placeholder as usize] = self.carried_value(
                body,
                carry,
                named("arg", index),
                format!("wb{id}_{index}"),
                ops,
            );
        }
        self.lower_range(
            body,
            split as usize..id,
            nesting[id] + 1,
            nesting,
            values,
            ops,
            declarations,
        )?;
        let mut nexts = Vec::new();
        for (index, carry) in carried.iter().enumerate() {
            let next = values.get(carry.next as usize)?.clone()?;
            let next = self.carried_registers(
                body,
                carry,
                (next, carry.next),
                format!("wn{id}_{index}"),
                ops,
            );
            let parts: Vec<String> = next.split(", ").map(str::to_owned).collect();
            if parts.len() != widths[index] {
                return None;
            }
            nexts.extend(parts);
        }
        if total > 0 {
            ops.push(format!("      scf.yield {} : {types}", nexts.join(", ")));
        } else {
            ops.push("      scf.yield".to_string());
        }
        ops.push("    }".to_string());
        Some(())
    }
}
