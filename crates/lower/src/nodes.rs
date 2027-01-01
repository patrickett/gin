//! The nodes of a body, one MLIR operation or a few each, and the branches a choice becomes.

use super::*;

impl Context<'_> {
    /// The nodes of `range` that are `level` loop bodies deep. A loop lowers the nodes of its
    /// own body, one level deeper, inside its region.
    #[allow(clippy::too_many_arguments)] // the lowering walk threads its state explicitly
    pub(crate) fn lower_range(
        &self,
        body: &CheckedSourceBody,
        range: std::ops::Range<usize>,
        level: u32,
        nesting: &[u32],
        values: &mut Vec<Option<String>>,
        ops: &mut Vec<String>,
        declarations: &mut Vec<Declaration>,
    ) -> Option<()> {
        for id in range {
            if nesting[id] != level {
                continue;
            }
            if self.kept.borrow().contains(&id) {
                continue;
            }
            let expr = &body.expressions[id];
            let value = match &expr.kind {
                CheckedSourceBodyKind::Parameter { index } if self.wide_number(&expr.ty) => {
                    let parts = [format!("%arg{index}_0"), format!("%arg{index}_1")];
                    Some(join_wide(&parts, id, ops))
                }
                CheckedSourceBodyKind::Parameter { index } => {
                    let passed = self.passed.borrow().get(*index as usize)?.clone();
                    match passed.len() {
                        0 => None,
                        width => {
                            let registers = match width {
                                1 => format!("%arg{index}"),
                                _ => (0..width)
                                    .map(|k| format!("%arg{index}_{k}"))
                                    .collect::<Vec<_>>()
                                    .join(", "),
                            };
                            Some(self.out_of_passed(
                                &registers,
                                &passed,
                                &expr.ty,
                                &format!("zp{id}"),
                                ops,
                            )?)
                        }
                    }
                }
                CheckedSourceBodyKind::Load { pointer, index }
                | CheckedSourceBodyKind::ElementBorrow { pointer, index }
                    if self.memory_element(&expr.ty).is_none() =>
                {
                    let (size, fields) = self.memory_record(&expr.ty)?;
                    let kinds = self.kinds(&expr.ty)?;
                    if kinds.len() != fields.len() {
                        return None;
                    }
                    let (start, index) =
                        self.address_operands(body, (*pointer, *index), id, values, ops)?;
                    let base = self.record_address(id, &start, &index, size, ops);
                    let mut names = Vec::with_capacity(fields.len());
                    for (k, ((offset, bits, signed), (held, _))) in
                        fields.into_iter().zip(kinds).enumerate()
                    {
                        let address = self.field_address(id, k, &base, offset, ops);
                        let tags = self.scopes.borrow().tags(*pointer, bits);
                        if bits == held {
                            ops.push(format!(
                                "    %load{id}_{k} = llvm.load {address}{tags} : !llvm.ptr -> i{bits}"
                            ));
                            names.push(format!("%load{id}_{k}"));
                        } else {
                            ops.push(format!(
                                "    %raw{id}_{k} = llvm.load {address}{tags} : !llvm.ptr -> i{bits}"
                            ));
                            names.push(convert(
                                &format!("%raw{id}_{k}"),
                                (bits, signed),
                                held,
                                &format!("load{id}_{k}"),
                                ops,
                            ));
                        }
                    }
                    (!names.is_empty()).then(|| names.join(", "))
                }
                CheckedSourceBodyKind::Load { pointer, index }
                | CheckedSourceBodyKind::ElementBorrow { pointer, index } => {
                    let (bits, signed) = self.memory_element(&expr.ty)?;
                    let tags = self.scopes.borrow().tags(*pointer, bits);
                    let (pointer, index) =
                        self.address_operands(body, (*pointer, *index), id, values, ops)?;
                    let address = self.memory_address(id, &pointer, &index, bits, ops);
                    let held = self.held(&expr.ty)?.0;
                    if bits == held {
                        ops.push(format!(
                            "    %load{id} = llvm.load {address}{tags} : !llvm.ptr -> i{bits}"
                        ));
                        Some(format!("%load{id}"))
                    } else {
                        ops.push(format!(
                            "    %raw{id} = llvm.load {address}{tags} : !llvm.ptr -> i{bits}"
                        ));
                        Some(convert(
                            &format!("%raw{id}"),
                            (bits, signed),
                            held,
                            &format!("load{id}"),
                            ops,
                        ))
                    }
                }
                CheckedSourceBodyKind::Store {
                    pointer,
                    index,
                    value,
                } if self
                    .memory_element(&body.expressions[*value as usize].ty)
                    .is_none() =>
                {
                    let element = &body.expressions[*value as usize].ty;
                    let (size, fields) = self.memory_record(element)?;
                    let (start, index) =
                        self.address_operands(body, (*pointer, *index), id, values, ops)?;
                    let base = self.record_address(id, &start, &index, size, ops);
                    let stored = match values.get(*value as usize)? {
                        Some(stored) => stored.split(", ").map(str::to_owned).collect(),
                        None => Vec::new(),
                    };
                    let kinds = self.kinds(element)?;
                    if stored.len() != fields.len() || kinds.len() != fields.len() {
                        return None;
                    }
                    for (k, (((offset, bits, _), stored), held)) in
                        fields.into_iter().zip(stored).zip(kinds).enumerate()
                    {
                        let address = self.field_address(id, k, &base, offset, ops);
                        let tags = self.scopes.borrow().tags(*pointer, bits);
                        let stored = convert(&stored, held, bits, &format!("narrow{id}_{k}"), ops);
                        ops.push(format!(
                            "    llvm.store {stored}, {address}{tags} : i{bits}, !llvm.ptr"
                        ));
                    }
                    None
                }
                CheckedSourceBodyKind::Store {
                    pointer,
                    index,
                    value,
                } => {
                    let element = &body.expressions[*value as usize].ty;
                    let (bits, _) = self.memory_element(element)?;
                    let tags = self.scopes.borrow().tags(*pointer, bits);
                    let (pointer, index) =
                        self.address_operands(body, (*pointer, *index), id, values, ops)?;
                    let address = self.memory_address(id, &pointer, &index, bits, ops);
                    let stored = values.get(*value as usize)?.as_ref()?.clone();
                    let stored = self.resize(&stored, element, bits, &format!("narrow{id}"), ops);
                    ops.push(format!(
                        "    llvm.store {stored}, {address}{tags} : i{bits}, !llvm.ptr"
                    ));
                    None
                }
                // Held in 128 bits: the constant's bit pattern, read as a signed `i128`.
                CheckedSourceBodyKind::Integer(value) if is_wide(&expr.ty) => {
                    let bits = value
                        .to_i128()
                        .or_else(|| value.to_u128().map(|u| u as i128))?;
                    let name = format!("%const{}", ops.len());
                    ops.push(format!("    {name} = arith.constant {bits} : i128"));
                    Some(name)
                }
                CheckedSourceBodyKind::Integer(value) => {
                    let held = self.held(&expr.ty).map_or(64, |(bits, _)| bits);
                    let bits = register_bits(value.to_i128()?, held)?;
                    let name = format!("%const{}", ops.len());
                    ops.push(format!("    {name} = arith.constant {bits} : i{held}"));
                    Some(name)
                }
                CheckedSourceBodyKind::Binary {
                    operator,
                    left,
                    right,
                } => {
                    // The checked domains prove the exact result fits, so the machine
                    // operation needs no overflow check; it must still fit the i64 placeholder.
                    let operands = [*left, *right].map(|id| &body.expressions[id as usize].ty);
                    // An arithmetic result can be wider than a register (including i64::MIN / -1):
                    // work in 128 bits, exactly, and let the checked range test narrow it.
                    // Non-negative numbers whose result still fits an unsigned register: the
                    // unsigned machine operation on the same bits is exact (`previous + current`
                    // of two numbers below 2^63 is below 2^64; `a / b` of two `U64`s).
                    if operands.iter().all(|ty| fits_u64(ty))
                        && fits_u64(&expr.ty)
                        && !(operands.iter().all(|ty| fits_i64(ty)) && fits_i64(&expr.ty))
                    {
                        let operation = match operator {
                            CheckedArithmetic::Add => "arith.addi",
                            CheckedArithmetic::Subtract => "arith.subi",
                            CheckedArithmetic::Multiply => "arith.muli",
                            CheckedArithmetic::Divide => "arith.divui",
                            CheckedArithmetic::Remainder => "arith.remui",
                            CheckedArithmetic::BitAnd => "arith.andi",
                            CheckedArithmetic::BitOr => "arith.ori",
                            CheckedArithmetic::BitXor => "arith.xori",
                            CheckedArithmetic::ShiftLeft => "arith.shli",
                            CheckedArithmetic::ShiftRight => "arith.shrui",
                        };
                        if matches!(
                            operator,
                            CheckedArithmetic::ShiftLeft | CheckedArithmetic::ShiftRight
                        ) && !shift_below(operands[1], 64)?
                        {
                            return None;
                        }
                        let left = values.get(*left as usize)?.as_ref()?;
                        let right = values.get(*right as usize)?.as_ref()?;
                        let left = self.resize(left, operands[0], 64, &format!("zbl{id}"), ops);
                        let right = self.resize(right, operands[1], 64, &format!("zbr{id}"), ops);
                        let name = format!("%t{id}");
                        ops.push(format!("    {name} = {operation} {left}, {right} : i64"));
                        values[id] =
                            Some(self.out_of_register(&name, &expr.ty, &format!("tn{id}"), ops));
                        continue;
                    }
                    // No one reading of a 64-bit register holds every number here, though each may
                    // fit one by itself (a `U64` and a number that may be negative).
                    let together = [operands[0], operands[1], &expr.ty];
                    if together.iter().all(|ty| fits_wide(ty))
                        && !together.iter().all(|ty| fits_i64(ty))
                    {
                        let operation = match operator {
                            CheckedArithmetic::Add => "arith.addi",
                            CheckedArithmetic::Subtract => "arith.subi",
                            CheckedArithmetic::Multiply => "arith.muli",
                            // A number past `i128::MAX` (the product of two `U64`s) is held as
                            // its unsigned bits, which a signed division reads as negative.
                            CheckedArithmetic::Divide => {
                                if operands.iter().all(|ty| fits_i128(ty)) {
                                    "arith.divsi"
                                } else if operands.iter().all(|ty| non_negative(ty)) {
                                    "arith.divui"
                                } else {
                                    return None;
                                }
                            }
                            CheckedArithmetic::Remainder => {
                                if operands.iter().all(|ty| fits_i128(ty)) {
                                    "arith.remsi"
                                } else if operands.iter().all(|ty| non_negative(ty)) {
                                    "arith.remui"
                                } else {
                                    return None;
                                }
                            }
                            CheckedArithmetic::BitAnd => "arith.andi",
                            CheckedArithmetic::BitOr => "arith.ori",
                            CheckedArithmetic::BitXor => "arith.xori",
                            CheckedArithmetic::ShiftLeft if shift_below(operands[1], 128)? => {
                                "arith.shli"
                            }
                            CheckedArithmetic::ShiftRight if shift_below(operands[1], 128)? => {
                                match (fits_i128(operands[0]), non_negative(operands[0])) {
                                    (true, _) => "arith.shrsi",
                                    (false, true) => "arith.shrui",
                                    (false, false) => return None,
                                }
                            }
                            _ => return None,
                        };
                        let left = self.widened(
                            values.get(*left as usize)?.as_ref()?,
                            operands[0],
                            id * 2,
                            ops,
                        );
                        let right = self.widened(
                            values.get(*right as usize)?.as_ref()?,
                            operands[1],
                            id * 2 + 1,
                            ops,
                        );
                        let name = format!("%t{id}");
                        ops.push(format!("    {name} = {operation} {left}, {right} : i128"));
                        // A result that fits a register is held in its own width.
                        let held = self.held(&expr.ty)?.0;
                        values[id] =
                            Some(convert(&name, (128, true), held, &format!("tn{id}"), ops));
                        continue;
                    }
                    // Exact, it needs more than 128 bits: only its low 128 bits can be made, so it
                    // is made where a wrap that keeps no more than those reads it (`modular`).
                    if !fits_wide(&expr.ty) && modular_operation(*operator).is_some() {
                        values[id] = None;
                        continue;
                    }
                    if !operands.iter().all(|ty| fits_i64(ty)) || !fits_i64(&expr.ty) {
                        return None;
                    }
                    let shift = matches!(
                        operator,
                        CheckedArithmetic::ShiftLeft | CheckedArithmetic::ShiftRight
                    );
                    // Worked in a width that holds both operands and the result: as they are
                    // held when only the low bits matter, else read as signed. A shift by as
                    // much as that width or more is worked in the whole register.
                    let mut width = match modular_operation(*operator) {
                        Some(_) => together
                            .iter()
                            .map(|ty| Some(self.held(ty)?.0))
                            .collect::<Option<Vec<_>>>()?
                            .into_iter()
                            .max()?,
                        None => self.signed_width(&together)?,
                    };
                    if shift && !shift_below(operands[1], i128::from(width))? {
                        width = 64;
                    }
                    let left = values.get(*left as usize)?.as_ref()?;
                    let right = values.get(*right as usize)?.as_ref()?;
                    let left = self.resize(left, operands[0], width, &format!("zbl{id}"), ops);
                    let right = self.resize(right, operands[1], width, &format!("zbr{id}"), ops);
                    let right = if matches!(operator, CheckedArithmetic::Remainder)
                        && integer_contains(operands[0], i64::MIN >> (64 - width))
                        && integer_contains(operands[1], -1)
                    {
                        remainder_divisor(&right, id, width, ops)
                    } else {
                        right
                    };
                    let name = format!("%t{id}");
                    let operation = match operator {
                        CheckedArithmetic::Add => "arith.addi",
                        CheckedArithmetic::Subtract => "arith.subi",
                        CheckedArithmetic::Multiply => "arith.muli",
                        // Signed division truncates toward zero and a remainder follows its
                        // dividend, as in the checker; `>>` keeps the sign.
                        CheckedArithmetic::Divide => "arith.divsi",
                        CheckedArithmetic::Remainder => "arith.remsi",
                        CheckedArithmetic::BitAnd => "arith.andi",
                        CheckedArithmetic::BitOr => "arith.ori",
                        CheckedArithmetic::BitXor => "arith.xori",
                        CheckedArithmetic::ShiftLeft => "arith.shli",
                        CheckedArithmetic::ShiftRight => "arith.shrsi",
                    };
                    // A shift by 64 or more bits is undefined in the machine: the amount must be
                    // provably below the register width, not only below what the checker allows.
                    if shift && !shift_below(operands[1], 64)? {
                        return None;
                    }
                    ops.push(format!(
                        "    {name} = {operation} {left}, {right} : i{width}"
                    ));
                    let held = self.held(&expr.ty)?.0;
                    Some(convert(&name, (width, true), held, &format!("tn{id}"), ops))
                }
                CheckedSourceBodyKind::Call {
                    callee, arguments, ..
                } => {
                    let target = self.callee(*callee)?.1;
                    // Every borrowing call must explicitly carry an address in its IR type.
                    // Refuse an alternate call recorder that still gives it the value's type.
                    if target.result_borrow.is_some()
                        && !matches!(expr.ty, SourceType::Array { .. })
                    {
                        return None;
                    }
                    let mut operands = Vec::new();
                    for (position, argument) in arguments.iter().enumerate() {
                        let value = values.get(*argument as usize)?.as_ref()?;
                        let expected = target.parameters.get(position)?;
                        let given = &body.expressions[*argument as usize].ty;
                        if self.wide_number(given) || self.wide_parameter(*callee, expected) {
                            let value =
                                self.as_wide(value, given, &format!("a{id}_{position}"), ops);
                            operands.push(split_wide(&value, format!("{id}_{position}"), ops));
                            continue;
                        }
                        operands.push(self.coerce_argument(
                            *callee,
                            value,
                            given,
                            expected,
                            id * 64 + position,
                            ops,
                        )?);
                    }
                    // A result given back in a slot of this function's is not one a later pass of
                    // a loop may still hold.
                    if outlives_pass(body, id)
                        && self
                            .array_slots(&expr.ty)
                            .is_none_or(|slots| !slots.is_empty())
                    {
                        return None;
                    }
                    // A result is in the callee module's form of its sum: refused if this one differs.
                    if target.result_borrow.is_none()
                        && !self.same_form_there(*callee, &expr.ty, &target.result)?
                    {
                        return None;
                    }
                    let returned = self.passing_width(&expr.ty)?;
                    let count = returned + self.mutated_width(*callee)?;
                    let name = (count > 0).then(|| format!("%call{id}"));
                    self.lower_call(
                        *callee,
                        &operands,
                        name.as_deref().map(|name| (name, count)),
                        ops,
                        declarations,
                    )?;
                    // The result is the first registers when the call gives back several.
                    // A call that gives back nothing (a unit call made for its effect) has no value.
                    let Some(name) = name else {
                        values[id] = None;
                        continue;
                    };
                    let passed = match target.result_borrow {
                        Some(_) => vec![None],
                        None => self.callee_registers(*callee, &target.result)?,
                    };
                    match (returned, count) {
                        (0, _) => None,
                        _ if self.wide_number(&expr.ty) => {
                            let parts = [format!("{name}#0"), format!("{name}#1")];
                            Some(join_wide(&parts, id, ops))
                        }
                        (_, 1) => Some(self.out_of_passed(
                            &name,
                            &passed,
                            &expr.ty,
                            &format!("zc{id}"),
                            ops,
                        )?),
                        (width, _) => {
                            let registers = (0..width)
                                .map(|k| format!("{name}#{k}"))
                                .collect::<Vec<_>>()
                                .join(", ");
                            Some(self.out_of_passed(
                                &registers,
                                &passed,
                                &expr.ty,
                                &format!("zc{id}"),
                                ops,
                            )?)
                        }
                    }
                }
                CheckedSourceBodyKind::FunctionReference { callee } => {
                    Some(self.function_address(*callee, id, ops, declarations)?)
                }
                CheckedSourceBodyKind::IndirectCall {
                    function,
                    arguments,
                } => {
                    let SourceType::Function { id: signature } =
                        body.expressions[*function as usize].ty
                    else {
                        return None;
                    };
                    let arguments = arguments
                        .iter()
                        .map(|argument| values.get(*argument as usize)?.clone())
                        .collect::<Option<Vec<_>>>()?;
                    let target = values.get(*function as usize)?.clone()?;
                    Some(self.indirect_call(signature, &target, &arguments, id, ops)?)
                }
                CheckedSourceBodyKind::CallOut { call, index } => {
                    let CheckedSourceBodyKind::Call {
                        callee, arguments, ..
                    } = &body.expressions[*call as usize].kind
                    else {
                        return None;
                    };
                    let returned = self.register_width(&body.expressions[*call as usize].ty)?;
                    let target = self.callee(*callee)?.1;
                    // Machine code wrote the array where it was: it is still at the address given.
                    if target.code.is_some() {
                        let parameter = *target.mutated.get(*index as usize)?;
                        let given = *arguments.get(parameter as usize)?;
                        let value = values.get(given as usize)?.clone()?;
                        let given = &body.expressions[given as usize].ty;
                        values[id] =
                            Some(self.retype(&value, given, &expr.ty, &format!("zo{id}"), ops));
                        continue;
                    }
                    // The callee's parameter types are in its own module's arena.
                    let width_of = |parameter: u32| {
                        self.callee_parameter_width(
                            *callee,
                            std::iter::once(*target.parameters.get(parameter as usize)?),
                        )
                    };
                    let mut position = returned;
                    for &parameter in target.mutated.iter().take(*index as usize) {
                        position += width_of(parameter)?;
                    }
                    let parameter = *target.mutated.get(*index as usize)?;
                    // A place lent `mut` comes back in the callee module's form of its sum.
                    let lent = target.parameters.get(parameter as usize)?;
                    if !self.same_form_there(*callee, &expr.ty, lent)? {
                        return None;
                    }
                    let width = width_of(parameter)?;
                    let count = returned + self.mutated_width(*callee)?;
                    let registers = if count == 1 {
                        format!("%call{call}")
                    } else {
                        (position..position + width)
                            .map(|k| format!("%call{call}#{k}"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    };
                    let passed = self.callee_registers(*callee, lent)?;
                    Some(self.out_of_passed(
                        &registers,
                        &passed,
                        &expr.ty,
                        &format!("zo{id}"),
                        ops,
                    )?)
                }
                // A domain is its integer: building one and reading it are the identity.
                CheckedSourceBodyKind::Construct { fields, .. } if self.wide_number(&expr.ty) => {
                    let [field] = fields[..] else {
                        return None;
                    };
                    let value = values.get(field as usize)?.as_ref()?;
                    let given = &body.expressions[field as usize].ty;
                    Some(self.as_wide(value, given, &format!("k{id}"), ops))
                }
                CheckedSourceBodyKind::Construct { schema, fields } => {
                    if fields.is_empty() && self.nullary(*schema) {
                        // A record with nothing in it is only which one it is: its tag.
                        let name = format!("%tag{id}");
                        let tag = self.case_identity(&expr.ty)?;
                        let [(bits, _)] = self.kinds(&expr.ty)?[..] else {
                            return None;
                        };
                        let tag = register_bits(i128::from(tag), bits)?;
                        ops.push(format!("    {name} = arith.constant {tag} : i{bits}"));
                        Some(name)
                    } else if !self.is_domain(*schema) && self.slotted_record(&expr.ty).is_some() {
                        // A record wider than the registers: its registers go in a slot, one after
                        // another, and the record is the slot's address (made once: not one a later pass of a loop may still hold).
                        if outlives_pass(body, id) {
                            return None;
                        }
                        let (places, bytes) = self.slot_places(&expr.ty)?;
                        let declared = &self.file.aggregates.get(*schema as usize)?.fields;
                        let mut names = Vec::new();
                        let mut held = Vec::new();
                        for (position, field) in fields.iter().enumerate() {
                            let value = values.get(*field as usize)?.clone()?;
                            let given = &body.expressions[*field as usize].ty;
                            let expected = &declared.get(position)?.stored();
                            let (value, kinds) = self.field_registers(
                                &value,
                                given,
                                expected,
                                id * 64 + position,
                                ops,
                            )?;
                            names.extend(registers(&value).into_iter().map(str::to_owned));
                            held.extend(kinds);
                        }
                        let placed: Vec<Held> = places.iter().map(|(_, kind)| *kind).collect();
                        let value =
                            reshape(&names.join(", "), &held, &placed, &format!("zr{id}"), ops)?;
                        let names = registers(&value);
                        if names.len() != places.len() {
                            return None;
                        }
                        let mut slots = self.slots.borrow_mut();
                        slots.push(format!(
                            "    %recn{id} = llvm.mlir.constant({bytes} : i64) : i64"
                        ));
                        slots.push(format!(
                            "    %rec{id} = llvm.alloca %recn{id} x i8 : (i64) -> !llvm.ptr"
                        ));
                        drop(slots);
                        for (k, (name, (at, (bits, _)))) in names.iter().zip(&places).enumerate() {
                            ops.push(format!("    %recp{id}_{k} = llvm.getelementptr %rec{id}[{at}] : (!llvm.ptr) -> !llvm.ptr, i8"));
                            ops.push(format!(
                                "    llvm.store {name}, %recp{id}_{k} : i{bits}, !llvm.ptr"
                            ));
                        }
                        ops.push(format!(
                            "    %reca{id} = llvm.ptrtoint %rec{id} : !llvm.ptr to i64"
                        ));
                        Some(format!("%reca{id}"))
                    } else if !self.is_domain(*schema) {
                        // A record of numbers travels as its fields' registers, in order.
                        self.register_width(&expr.ty)?;
                        let declared = &self.file.aggregates.get(*schema as usize)?.fields;
                        let mut names = Vec::new();
                        let mut held = Vec::new();
                        for (position, field) in fields.iter().enumerate() {
                            let value = values.get(*field as usize)?.clone()?;
                            let given = &body.expressions[*field as usize].ty;
                            let expected = &declared.get(position)?.stored();
                            let (value, kinds) = self.field_registers(
                                &value,
                                given,
                                expected,
                                id * 64 + position,
                                ops,
                            )?;
                            names.extend(registers(&value).into_iter().map(str::to_owned));
                            held.extend(kinds);
                        }
                        Some(reshape(
                            &names.join(", "),
                            &held,
                            &self.kinds(&expr.ty)?,
                            &format!("zrc{id}"),
                            ops,
                        )?)
                    } else if fields.len() != 1 {
                        return None;
                    } else {
                        let given = &body.expressions[fields[0] as usize].ty;
                        values.get(fields[0] as usize)?.as_ref().map(|value| {
                            self.retype(value, given, &expr.ty, &format!("zd{id}"), ops)
                        })
                    }
                }
                // Never read: any registers of the right count.
                CheckedSourceBodyKind::Undefined => {
                    let kinds = self.kinds(&expr.ty)?;
                    let mut names = Vec::with_capacity(kinds.len());
                    for (k, (bits, _)) in kinds.iter().enumerate() {
                        let name = match kinds.len() {
                            1 => format!("%undef{id}"),
                            _ => format!("%undef{id}_{k}"),
                        };
                        ops.push(format!("    {name} = arith.constant 0 : i{bits}"));
                        names.push(name);
                    }
                    (!names.is_empty()).then(|| names.join(", "))
                }
                CheckedSourceBodyKind::Bundle { parts } => {
                    // A part may be a member where the bundle holds the sum (an exit returning
                    // one variant): it takes the sum's shape, as a branch of a choice does.
                    let declared = match &expr.ty {
                        SourceType::Sequence { id } => self
                            .file
                            .instances
                            .get(*id as usize)
                            .map(|instance| instance.arguments.clone()),
                        _ => None,
                    };
                    let mut registers = Vec::new();
                    for (index, part) in parts.iter().enumerate() {
                        if let Some(value) = values.get(*part as usize)?.clone() {
                            let given = &body.expressions[*part as usize].ty;
                            registers.push(
                                match declared.as_ref().and_then(|types| types.get(index)) {
                                    Some(want) if want != given => {
                                        self.coerce(&value, given, want, id * 64 + index, ops)?
                                    }
                                    _ => value,
                                },
                            );
                        }
                    }
                    (!registers.is_empty()).then(|| registers.join(", "))
                }
                CheckedSourceBodyKind::Part { bundle, index } => {
                    let offsets = self.bundle_offsets(&body.expressions[*bundle as usize].ty)?;
                    let (start, end) = (
                        *offsets.get(*index as usize)?,
                        *offsets.get(*index as usize + 1)?,
                    );
                    if start == end {
                        None
                    } else {
                        let source = values.get(*bundle as usize)?.clone()?;
                        let registers: Vec<&str> = source.split(", ").collect();
                        if registers.len() != *offsets.last()? {
                            return None;
                        }
                        let part = registers[start..end].join(", ");
                        let held = self.kinds(&body.expressions[*bundle as usize].ty)?;
                        Some(reshape(
                            &part,
                            held.get(start..end)?,
                            &self.kinds(&expr.ty)?,
                            &format!("zv{id}"),
                            ops,
                        )?)
                    }
                }
                CheckedSourceBodyKind::Field { record, index: 0 }
                    if self.wide_number(&body.expressions[*record as usize].ty) =>
                {
                    values.get(*record as usize)?.clone()
                }
                CheckedSourceBodyKind::Field { record, index } => {
                    let record_ty = &body.expressions[*record as usize].ty;
                    if self.slotted_record(record_ty).is_some() {
                        // A field of a record in a slot is read from it.
                        let (offset, width) = self.field_slot(record_ty, *index as usize)?;
                        let (places, _) = self.slot_places(record_ty)?;
                        let places = places.get(offset..offset + width)?;
                        let source = values.get(*record as usize)?.clone()?;
                        ops.push(format!(
                            "    %fb{id} = llvm.inttoptr {source} : i64 to !llvm.ptr"
                        ));
                        let mut parts = Vec::new();
                        for (k, (at, (bits, _))) in places.iter().enumerate() {
                            ops.push(format!("    %fp{id}_{k} = llvm.getelementptr %fb{id}[{at}] : (!llvm.ptr) -> !llvm.ptr, i8"));
                            ops.push(format!(
                                "    %fv{id}_{k} = llvm.load %fp{id}_{k} : !llvm.ptr -> i{bits}"
                            ));
                            parts.push(format!("%fv{id}_{k}"));
                        }
                        let held: Vec<Held> = places.iter().map(|(_, kind)| *kind).collect();
                        self.field_value(&expr.ty, parts, &held, id, ops)
                    } else if self.domain_of(record_ty).is_none() {
                        // A field of a record of numbers is its slice of the registers.
                        let (offset, width) = self.field_slot(record_ty, *index as usize)?;
                        let source = values.get(*record as usize)?.clone()?;
                        let parts: Vec<String> = source.split(", ").map(str::to_owned).collect();
                        let held = self.kinds(record_ty)?;
                        self.field_value(
                            &expr.ty,
                            parts.get(offset..offset + width)?.to_vec(),
                            held.get(offset..offset + width)?,
                            id,
                            ops,
                        )
                    } else if *index != 0 {
                        return None;
                    } else {
                        values.get(*record as usize)?.as_ref().map(|value| {
                            self.retype(value, record_ty, &expr.ty, &format!("zd{id}"), ops)
                        })
                    }
                }
                // A payload field of a sum: its slice of the member's payload registers.
                CheckedSourceBodyKind::VariantField {
                    subject,
                    schema,
                    index,
                } => {
                    let fields = &self.file.aggregates.get(*schema as usize)?.fields;
                    let subject_ty = &body.expressions[*subject as usize].ty;
                    let arguments = self
                        .member_arguments(subject_ty, *schema)
                        .unwrap_or_default();
                    let mut offset = 0;
                    for field in fields.get(..*index as usize)? {
                        offset += self.member_field_width(field, &arguments)?;
                    }
                    let width =
                        self.member_field_width(fields.get(*index as usize)?, &arguments)?;
                    let registers = self.payload_registers(subject_ty, *schema)?;
                    let source = values.get(*subject as usize)?.clone()?;
                    let parts: Vec<&str> = source.split(", ").collect();
                    let kinds = self.kinds(subject_ty)?;
                    let mut field = Vec::with_capacity(width);
                    let mut held = Vec::with_capacity(width);
                    for k in registers.get(offset..offset + width)? {
                        field.push((*parts.get(*k)?).to_owned());
                        held.push(*kinds.get(*k)?);
                    }
                    self.field_value(&expr.ty, field, &held, id, ops)
                }
                CheckedSourceBodyKind::Wrap { operand } => {
                    let SourceType::Integer { lower, upper } = expr.ty else {
                        return None;
                    };
                    let operand_ty = &body.expressions[*operand as usize].ty;
                    // A range of 2^128 numbers keeps exactly the low 128 bits.
                    if upper.checked_sub(lower).and_then(|span| span.to_u128()) == Some(u128::MAX) {
                        values[id] = Some(self.modular(
                            body,
                            *operand,
                            id,
                            values,
                            &mut Default::default(),
                            ops,
                        )?);
                        continue;
                    }
                    if values.get(*operand as usize)?.is_none() {
                        let narrow = (i128::from(i64::MIN), i128::from(i64::MAX));
                        let bounds = (lower.to_i128()?, upper.to_i128()?);
                        if bounds != narrow && bounds != (0, i128::from(u64::MAX)) {
                            return None;
                        }
                        let x =
                            self.modular(body, *operand, id, values, &mut Default::default(), ops)?;
                        let held = self.held(&expr.ty)?.0;
                        values[id] = Some(convert(&x, (128, true), held, &format!("cut{id}"), ops));
                        continue;
                    }
                    let x = values.get(*operand as usize)?.clone()?;
                    let held = self.held(&expr.ty)?.0;
                    let bounds = (lower.to_i128()?, upper.to_i128()?);
                    // Reducing into the signed or unsigned 64-bit range keeps the low 64 bits,
                    // which a register already holds either way.
                    let signed = (i128::from(i64::MIN), i128::from(i64::MAX));
                    let unsigned = (0, i128::from(u64::MAX));
                    let register = bounds == signed || bounds == unsigned;
                    if register && fits_register(operand_ty) {
                        let x = self.to_register(&x, operand_ty, &format!("zw{id}"), ops);
                        values[id] = Some(convert(&x, (64, true), held, &format!("cut{id}"), ops));
                        continue;
                    }
                    if is_wide(operand_ty) {
                        if !register {
                            return None;
                        }
                        values[id] = Some(convert(&x, (128, true), held, &format!("cut{id}"), ops));
                        continue;
                    }
                    let x = self.to_register(&x, operand_ty, &format!("zw{id}"), ops);
                    let wrapped = lower_wrap(id, bounds, operand_ty, &x, ops)?;
                    wrapped.map(|wrapped| {
                        convert(&wrapped, (64, true), held, &format!("cut{id}"), ops)
                    })
                }
                // Each arm that is its own run of nodes is a branch, as Rust's `if` is: only the
                // arm taken runs, and LLVM turns cheap branches into a select itself. Arms a chain
                // of `and`/`or` shares are computed together and selected from, so an arm that
                // would run an instruction there cannot be lowered: it would run when not taken.
                CheckedSourceBodyKind::Select {
                    comparison,
                    left,
                    right,
                    then_branch,
                    else_branch,
                    region,
                } => {
                    let arms = branch_arms(body, id);
                    if let Some(region) = region
                        && (arms.is_some()
                            || self.range_effectful(body, region.then_start as usize..id))
                    {
                        let (taken, other) = arms?;
                        let width = if self.wide_number(&expr.ty) {
                            1
                        } else {
                            self.register_width(&expr.ty)?
                        };
                        self.compare_nodes(*comparison, (*left, *right), body, values, id, ops)?;
                        self.lower_branches(
                            body,
                            id,
                            (taken, *then_branch),
                            (other, *else_branch),
                            (width, &expr.ty),
                            nesting,
                            values,
                            ops,
                            declarations,
                        )?
                    } else {
                        // With no region the arms are values only, and a value that reaches an
                        // instruction cannot be selected from: both would run.
                        if region.is_none()
                            && self.reaches_effect(
                                body,
                                [*then_branch, *else_branch],
                                (*left).max(*right),
                            )
                        {
                            return None;
                        }
                        if self.register_width(&expr.ty) == Some(0) {
                            // A unit choice run for nothing it computes has no value to select.
                            None
                        } else {
                            let then_value = values.get(*then_branch as usize)?.clone()?;
                            let else_value = values.get(*else_branch as usize)?.clone()?;
                            let then_value = self.coerce(
                                &then_value,
                                &body.expressions[*then_branch as usize].ty,
                                &expr.ty,
                                id * 64,
                                ops,
                            )?;
                            let else_value = self.coerce(
                                &else_value,
                                &body.expressions[*else_branch as usize].ty,
                                &expr.ty,
                                id * 64 + 1,
                                ops,
                            )?;
                            self.compare_nodes(
                                *comparison,
                                (*left, *right),
                                body,
                                values,
                                id,
                                ops,
                            )?;
                            if self.wide_number(&expr.ty) {
                                // A choice of numbers one of which needs 128 bits: all are held in 128.
                                let then_value = self.as_wide(
                                    &then_value,
                                    &body.expressions[*then_branch as usize].ty,
                                    &format!("s{id}_0"),
                                    ops,
                                );
                                let else_value = self.as_wide(
                                    &else_value,
                                    &body.expressions[*else_branch as usize].ty,
                                    &format!("s{id}_1"),
                                    ops,
                                );
                                Some(select_wide(
                                    &format!("s{id}"),
                                    &format!("%c{id}"),
                                    &then_value,
                                    &else_value,
                                    ops,
                                ))
                            } else {
                                self.select_registers(
                                    &format!("s{id}"),
                                    &format!("%c{id}"),
                                    (&then_value, &else_value),
                                    &expr.ty,
                                    ops,
                                )
                            }
                        }
                    }
                }
                // A `when` the checker split into tests of one member (two arms, or arms that
                // call): a branch for each, so only the arm taken runs. Otherwise one compare
                // and select per arm but the last, which every other member falls to: the arms
                // are computed together, so an arm that would run an instruction cannot be.
                CheckedSourceBodyKind::Match {
                    subject,
                    arms,
                    region,
                } => {
                    let arms_branch = branch_arms(body, id);
                    if let Some(region) = region
                        && (arms_branch.is_some()
                            || self.range_effectful(body, region.member_start as usize..id))
                    {
                        let (member_range, others_range) = arms_branch?;
                        let width = self.register_width(&expr.ty)?;
                        let member = arms.iter().find(|arm| arm.body == region.member_body)?;
                        let others: Vec<u32> = arms
                            .iter()
                            .filter(|arm| arm.body != region.member_body)
                            .map(|arm| arm.body)
                            .collect();
                        let other = *others.first()?;
                        if others.iter().any(|body| *body != other) {
                            return None;
                        }
                        let subject_ty = &body.expressions[*subject as usize].ty;
                        if !matches!(subject_ty, SourceType::Sum { .. }) {
                            return None;
                        }
                        let subject = values.get(*subject as usize)?.clone()?;
                        self.member_test(
                            subject_ty,
                            &subject,
                            &member.case,
                            &format!("c{id}"),
                            ops,
                        )?;
                        self.lower_branches(
                            body,
                            id,
                            (member_range, region.member_body),
                            (others_range, other),
                            (width, &expr.ty),
                            nesting,
                            values,
                            ops,
                            declarations,
                        )?
                    } else {
                        if region.is_none()
                            && self.reaches_effect(body, arms.iter().map(|arm| arm.body), *subject)
                        {
                            return None;
                        }
                        if self.register_width(&expr.ty)? == 0 {
                            // A unit `when` whose arms run nothing has no value to choose.
                            None
                        } else {
                            let subject_ty = &body.expressions[*subject as usize].ty;
                            if !matches!(subject_ty, SourceType::Sum { .. }) {
                                return None;
                            }
                            let subject = values.get(*subject as usize)?.clone()?;
                            let (last, rest) = arms.split_last()?;
                            // A 128-bit result is one `i128` in every arm.
                            let wide = self.wide_number(&expr.ty);
                            let arm_value = |arm: &typecheck::CheckedSourceMatchArm,
                                             ops: &mut Vec<String>,
                                             k: usize| {
                                let value = values.get(arm.body as usize)?.clone()?;
                                let ty = &body.expressions[arm.body as usize].ty;
                                if wide {
                                    return Some(self.as_wide(
                                        &value,
                                        ty,
                                        &format!("m{id}_{k}"),
                                        ops,
                                    ));
                                }
                                self.coerce(&value, ty, &expr.ty, id * 64 + k, ops)
                            };
                            let mut chosen = arm_value(last, ops, rest.len())?;
                            for (index, arm) in rest.iter().enumerate().rev() {
                                let body_value = arm_value(arm, ops, index)?;
                                let test = self.member_test(
                                    subject_ty,
                                    &subject,
                                    &arm.case,
                                    &format!("m{id}_{index}c"),
                                    ops,
                                )?;
                                let name = format!("m{id}_{index}s");
                                chosen = if wide {
                                    select_wide(&name, &test, &body_value, &chosen, ops)
                                } else {
                                    self.select_registers(
                                        &name,
                                        &test,
                                        (&body_value, &chosen),
                                        &expr.ty,
                                        ops,
                                    )?
                                };
                            }
                            Some(chosen)
                        }
                    }
                }
                CheckedSourceBodyKind::ArraysEqual {
                    left,
                    right,
                    lengths,
                } => Some(self.arrays_equal(body, id, [*left, *right], *lengths, values, ops)?),
                // The value is unchanged; only its declared range differs.
                CheckedSourceBodyKind::Widen { operand } => {
                    let from = &body.expressions[*operand as usize].ty;
                    let value = values.get(*operand as usize)?.clone();
                    // A number held in 128 bits that is now known to fit a register is cut back.
                    if let Some(value) = &value
                        && is_wide(from)
                        && !is_wide(&expr.ty)
                    {
                        let held = self.held(&expr.ty).map_or(64, |(bits, _)| bits);
                        values[id] = Some(convert(
                            value,
                            (128, true),
                            held,
                            &format!("narrow{id}"),
                            ops,
                        ));
                        continue;
                    }
                    // A union widened to one holding all its cases: padded to the wider shape.
                    if let Some(value) = &value
                        && matches!(
                            (from, &expr.ty),
                            (SourceType::Sum { .. }, SourceType::Sum { .. })
                        )
                    {
                        values[id] = Some(self.coerce(value, from, &expr.ty, id, ops)?);
                        continue;
                    }
                    value.map(|value| {
                        self.retype(&value, from, &expr.ty, &format!("narrow{id}"), ops)
                    })
                }
                // Set by the loop that lowers the pass.
                CheckedSourceBodyKind::LoopCounter | CheckedSourceBodyKind::LoopCarried => {
                    values[id].clone()
                }
                CheckedSourceBodyKind::Loop {
                    start,
                    end,
                    counter,
                    body_start,
                    carried,
                } => {
                    self.lower_loop(
                        body,
                        id,
                        (*start, *end, *counter, *body_start),
                        carried,
                        nesting,
                        values,
                        ops,
                        declarations,
                    )?;
                    None
                }
                CheckedSourceBodyKind::While {
                    comparison,
                    negated,
                    left,
                    right,
                    body_start,
                    split,
                    carried,
                    exit,
                } => {
                    self.lower_while(
                        body,
                        id,
                        (*comparison, *negated, *left, *right, *body_start, *split),
                        *exit,
                        carried,
                        nesting,
                        values,
                        ops,
                        declarations,
                    )?;
                    None
                }
                CheckedSourceBodyKind::LoopResult { looped, index } => {
                    let (CheckedSourceBodyKind::Loop { carried, .. }
                    | CheckedSourceBodyKind::While { carried, .. }) =
                        &body.expressions[*looped as usize].kind
                    else {
                        return None;
                    };
                    // A carried record is several registers: this one starts after the earlier ones.
                    let widths = self.carry_widths(body, carried)?;
                    let total: usize = widths.iter().sum();
                    let offset: usize = widths[..*index as usize].iter().sum();
                    let width = widths[*index as usize];
                    let part = |k: usize| format!("%loop{looped}#{k}");
                    let placeholder = carried.get(*index as usize)?.placeholder;
                    let held = self.register_kinds(&body.expressions[placeholder as usize].ty)?;
                    let registers = if total == 1 {
                        format!("%loop{looped}")
                    } else {
                        (offset..offset + width)
                            .map(part)
                            .collect::<Vec<_>>()
                            .join(", ")
                    };
                    Some(if self.wide_number(&expr.ty) {
                        join_wide(&[part(offset), part(offset + 1)], format!("wr{id}"), ops)
                    } else {
                        reshape(
                            &registers,
                            &held,
                            &self.kinds(&expr.ty)?,
                            &format!("zl{id}"),
                            ops,
                        )?
                    })
                }
                // A block is its result: the effects before it are nodes of their own, which
                // were lowered in order.
                CheckedSourceBodyKind::Block { result, .. } => {
                    let from = &body.expressions[*result as usize].ty;
                    values
                        .get(*result as usize)?
                        .as_ref()
                        .map(|value| self.retype(value, from, &expr.ty, &format!("zy{id}"), ops))
                }
                CheckedSourceBodyKind::Unit | CheckedSourceBodyKind::Return { .. } => None,
                // Replaced by a number when the instance was made; one left here has no type.
                CheckedSourceBodyKind::Layout { .. }
                | CheckedSourceBodyKind::NumberParameter { .. }
                | CheckedSourceBodyKind::RepeatSized { .. } => return None,
                // The array moved on by `start` elements: its address plus `start` times the size of
                // one element, scaled as a load of that element would be.
                // A slot in the entry block, filled with the element: one per array made, so one
                // a later pass of a loop may still hold is not made.
                CheckedSourceBodyKind::RepeatArray { element, count } => {
                    if outlives_pass(body, id) {
                        return None;
                    }
                    let element_ty = body.expressions[*element as usize].ty;
                    let (size, fields) = match self.memory_element(&element_ty) {
                        Some((bits, signed)) => (u64::from(bits / 8), vec![(0, bits, signed)]),
                        None => self.memory_record(&element_ty)?,
                    };
                    let bytes = size.checked_mul(u64::from(*count))?;
                    let mut slots = self.slots.borrow_mut();
                    slots.push(format!(
                        "    %slotn{id} = llvm.mlir.constant({bytes} : i64) : i64"
                    ));
                    slots.push(format!(
                        "    %slot{id} = llvm.alloca %slotn{id} x i8 : (i64) -> !llvm.ptr"
                    ));
                    drop(slots);
                    let value = values.get(*element as usize)?.clone()?;
                    let stored: Vec<_> = value.split(", ").collect();
                    if stored.len() != fields.len() {
                        return None;
                    }
                    ops.push(format!("    %flb{id} = arith.constant 0 : index"));
                    ops.push(format!("    %fub{id} = arith.constant {count} : index"));
                    ops.push(format!("    %fst{id} = arith.constant 1 : index"));
                    ops.push(format!(
                        "    scf.for %fi{id} = %flb{id} to %fub{id} step %fst{id} {{"
                    ));
                    ops.push(format!(
                        "      %fix{id} = arith.index_cast %fi{id} : index to i64"
                    ));
                    ops.push(format!("      %fsz{id} = arith.constant {size} : i64"));
                    ops.push(format!(
                        "      %foff{id} = arith.muli %fix{id}, %fsz{id} : i64"
                    ));
                    ops.push(format!("      %fat{id} = llvm.getelementptr %slot{id}[%foff{id}] : (!llvm.ptr, i64) -> !llvm.ptr, i8"));
                    let kinds = self.kinds(&element_ty)?;
                    if kinds.len() != fields.len() {
                        return None;
                    }
                    for (k, (((offset, bits, _), stored), held)) in
                        fields.iter().zip(stored).zip(kinds).enumerate()
                    {
                        let address = self.field_address(id, k, &format!("%fat{id}"), *offset, ops);
                        let value = convert(stored, held, *bits, &format!("fill{id}_{k}"), ops);
                        ops.push(format!(
                            "      llvm.store {value}, {address} : i{bits}, !llvm.ptr"
                        ));
                    }
                    ops.push("    }".to_owned());
                    ops.push(format!(
                        "    %arr{id} = llvm.ptrtoint %slot{id} : !llvm.ptr to i64"
                    ));
                    Some(format!("%arr{id}"))
                }
                // A slot in the entry block, as for `RepeatArray`, each element stored in turn.
                CheckedSourceBodyKind::ArrayLiteral { elements } => {
                    if outlives_pass(body, id) {
                        return None;
                    }
                    let SourceType::Array { id: array } = expr.ty else {
                        return None;
                    };
                    let (element_ty, held) = self.element_in_memory(array)?;
                    if held != elements.len() as u64 {
                        return None;
                    }
                    let (size, fields) = match self.memory_element(&element_ty) {
                        Some((bits, signed)) => (u64::from(bits / 8), vec![(0, bits, signed)]),
                        None => self.memory_record(&element_ty)?,
                    };
                    let bytes = size.checked_mul(elements.len() as u64)?;
                    let mut slots = self.slots.borrow_mut();
                    slots.push(format!(
                        "    %slotn{id} = llvm.mlir.constant({bytes} : i64) : i64"
                    ));
                    slots.push(format!(
                        "    %slot{id} = llvm.alloca %slotn{id} x i8 : (i64) -> !llvm.ptr"
                    ));
                    drop(slots);
                    for (index, element) in elements.iter().enumerate() {
                        let value = values.get(*element as usize)?.clone()?;
                        let given = &body.expressions[*element as usize].ty;
                        if matches!(given, SourceType::Array { .. }) {
                            return None;
                        }
                        let kinds = self.kinds(given)?;
                        let stored: Vec<_> = value.split(", ").collect();
                        if stored.len() != fields.len() || kinds.len() != fields.len() {
                            return None;
                        }
                        let base = size.checked_mul(index as u64)?;
                        for (k, (((offset, bits, _), stored), held)) in
                            fields.iter().zip(stored).zip(kinds).enumerate()
                        {
                            let place = index * fields.len() + k;
                            let address = self.field_address(
                                id,
                                place,
                                &format!("%slot{id}"),
                                base.checked_add(*offset)?,
                                ops,
                            );
                            let value =
                                convert(stored, held, *bits, &format!("fill{id}_{place}"), ops);
                            ops.push(format!(
                                "    llvm.store {value}, {address} : i{bits}, !llvm.ptr"
                            ));
                        }
                    }
                    ops.push(format!(
                        "    %arr{id} = llvm.ptrtoint %slot{id} : !llvm.ptr to i64"
                    ));
                    Some(format!("%arr{id}"))
                }
                CheckedSourceBodyKind::SubArray { base, start } => {
                    let SourceType::Array { id: array } = expr.ty else {
                        return None;
                    };
                    let (element, _) = self.element_in_memory(array)?;
                    let (address, start) =
                        self.address_operands(body, (*base, *start), id, values, ops)?;
                    let (size, _) = typecheck::layout_in_file(self.file, element)?;
                    let moved = self.record_address(id, &address, &start, size, ops);
                    ops.push(format!(
                        "    %sint{id} = llvm.ptrtoint {moved} : !llvm.ptr to i64"
                    ));
                    Some(format!("%sint{id}"))
                }
                // The address of the array's bytes in a read-only global.
                CheckedSourceBodyKind::StaticArray { elements } => {
                    let SourceType::Array { id: array } = expr.ty else {
                        return None;
                    };
                    let bytes = self.static_bytes(body, array, elements)?;
                    let index = {
                        let mut statics = self.statics.borrow_mut();
                        match statics.iter().position(|known| *known == bytes) {
                            Some(index) => index,
                            None => {
                                statics.push(bytes);
                                statics.len() - 1
                            }
                        }
                    };
                    ops.push(format!(
                        "    %tptr{id} = llvm.mlir.addressof @gin.static.{index} : !llvm.ptr"
                    ));
                    // TODO(compiler-knowledge): the address width is fixed at 64 bits here.
                    ops.push(format!(
                        "    %taddr{id} = llvm.ptrtoint %tptr{id} : !llvm.ptr to i64"
                    ));
                    Some(format!("%taddr{id}"))
                }
                // Resolved to a call of the concrete provider before lowering; none remains here.
                CheckedSourceBodyKind::BoundCall { .. } => return None,
            };
            values[id] = value;
        }
        Some(())
    }

    /// `%c{id}` chooses between two arms, each lowered inside its own branch of an `scf.if`
    /// that yields the arm's value: an arm that runs an instruction runs it only when taken.
    #[allow(clippy::too_many_arguments)] // the lowering walk threads its state explicitly
    pub(crate) fn lower_branches(
        &self,
        body: &CheckedSourceBody,
        id: usize,
        (then_range, then_value): (std::ops::Range<usize>, u32),
        (else_range, else_value): (std::ops::Range<usize>, u32),
        (width, result_ty): (usize, &SourceType),
        nesting: &[u32],
        values: &mut Vec<Option<String>>,
        ops: &mut Vec<String>,
        declarations: &mut Vec<Declaration>,
    ) -> Option<Option<String>> {
        let level = nesting[id] + 1;
        if width == 0 {
            // Nothing to yield: the branches run for their effects.
            ops.push(format!("    scf.if %c{id} {{"));
            self.lower_range(body, then_range, level, nesting, values, ops, declarations)?;
            ops.push("    } else {".to_string());
            self.lower_range(body, else_range, level, nesting, values, ops, declarations)?;
            ops.push("    }".to_string());
            return Some(None);
        }
        // Each branch yields the registers of the result: an arm of another member is padded to
        // the result's shape inside its own branch. A number one of whose arms needs 128 bits is
        // held in 128 in both.
        let wide = self.wide_number(result_ty);
        let width = if wide { 1 } else { width };
        let types = if wide {
            "i128".to_owned()
        } else {
            self.register_types(result_ty)?
        };
        let results = if width > 1 {
            format!("%s{id}:{width}")
        } else {
            format!("%s{id}")
        };
        ops.push(format!("    {results} = scf.if %c{id} -> ({types}) {{"));
        for (branch, range, value, last) in [
            (0, then_range, then_value, false),
            (1, else_range, else_value, true),
        ] {
            self.lower_range(body, range, level, nesting, values, ops, declarations)?;
            let given = values.get(value as usize)?.clone()?;
            let given_ty = &body.expressions[value as usize].ty;
            let given = if wide {
                self.as_wide(&given, given_ty, &format!("b{id}_{branch}"), ops)
            } else {
                self.coerce(&given, given_ty, result_ty, id * 64 + 2 + branch, ops)?
            };
            ops.push(format!("      scf.yield {given} : {types}"));
            if !last {
                ops.push("    } else {".to_string());
            }
        }
        ops.push("    }".to_string());
        Some(Some(if width > 1 {
            (0..width)
                .map(|k| format!("%s{id}#{k}"))
                .collect::<Vec<_>>()
                .join(", ")
        } else {
            format!("%s{id}")
        }))
    }

    /// `%c{id}`: the comparison of two nodes, in 128 bits when either is wider than a register.
    pub(crate) fn compare_nodes(
        &self,
        comparison: typecheck::InfixOperator,
        (left, right): (u32, u32),
        body: &CheckedSourceBody,
        values: &[Option<String>],
        id: usize,
        ops: &mut Vec<String>,
    ) -> Option<()> {
        use typecheck::InfixOperator as Op;
        let types = [left, right].map(|node| &body.expressions[node as usize].ty);
        let (left_value, right_value) = (
            values.get(left as usize)?.clone()?,
            values.get(right as usize)?.clone()?,
        );
        let predicate = comparison_predicate(comparison, types);
        if types.iter().all(|ty| fits_wide(ty))
            && (types.iter().any(|ty| is_wide(ty)) || predicate.is_none())
        {
            // Bits above 2^127 read as negative when signed: a number past `i128::MAX` is compared
            // unsigned, which needs every operand non-negative.
            let signed = types.iter().all(|ty| fits_i128(ty));
            if !signed && !types.iter().all(|ty| non_negative(ty)) {
                return None;
            }
            let predicate = match (comparison, signed) {
                (Op::Equal, _) => "eq",
                (Op::Less, true) => "slt",
                (Op::LessOrEqual, true) => "sle",
                (Op::Greater, true) => "sgt",
                (Op::GreaterOrEqual, true) => "sge",
                (Op::Less, false) => "ult",
                (Op::LessOrEqual, false) => "ule",
                (Op::Greater, false) => "ugt",
                (Op::GreaterOrEqual, false) => "uge",
                _ => return None,
            };
            let left_value = self.widened(&left_value, types[0], id * 2 + 100_000, ops);
            let right_value = self.widened(&right_value, types[1], id * 2 + 100_001, ops);
            ops.push(format!(
                "    %c{id} = arith.cmpi {predicate}, {left_value}, {right_value} : i128"
            ));
            return Some(());
        }
        let predicate = predicate?;
        let probability = holding_probability(body, comparison, (left, right));
        let name = match probability {
            Some(_) => format!("c{id}r"),
            None => format!("c{id}"),
        };
        self.compare(&name, predicate, (&left_value, &right_value), types, ops)?;
        if let Some(probability) = probability {
            ops.push(format!("    %c{id}t = arith.constant true"));
            ops.push(format!(
                "    %c{id} = \"llvm.intr.expect.with.probability\"(%{name}, %c{id}t) <{{prob = {probability:.6} : f64}}> : (i1, i1) -> i1"
            ));
        }
        Some(())
    }
}

/// The comparison for operands of these types: signed when both fit `i64`, unsigned when both
/// are within `0..=u64::MAX` (an address-sized number), otherwise none.
pub(crate) fn comparison_predicate(
    comparison: typecheck::InfixOperator,
    operands: [&SourceType; 2],
) -> Option<&'static str> {
    use typecheck::InfixOperator as Op;
    let (signed, unsigned) = if operands.iter().all(|ty| fits_i64(ty)) {
        (true, false)
    } else {
        (false, operands.iter().all(|ty| fits_u64(ty)))
    };
    match (comparison, signed, unsigned) {
        (Op::Equal, true, _) | (Op::Equal, _, true) => Some("eq"),
        (Op::Less, true, _) => Some("slt"),
        (Op::LessOrEqual, true, _) => Some("sle"),
        (Op::Greater, true, _) => Some("sgt"),
        (Op::GreaterOrEqual, true, _) => Some("sge"),
        (Op::Less, _, true) => Some("ult"),
        (Op::LessOrEqual, _, true) => Some("ule"),
        (Op::Greater, _, true) => Some("ugt"),
        (Op::GreaterOrEqual, _, true) => Some("uge"),
        _ => None,
    }
}

/// Whether the array made at `id` may still be held in a later pass of a loop around it: one of
/// the loop's carried values is more than numbers. A slot is made once for the function, so the
/// later pass would write over an array still in use. An array carried by itself is the one the
/// loop was entered with (`same_place` in the checker), never one made in a pass.
fn outlives_pass(body: &CheckedSourceBody, id: usize) -> bool {
    let holds_no_new_array = |node: u32| {
        matches!(
            body.expressions[node as usize].ty,
            SourceType::Integer { .. } | SourceType::Unit | SourceType::Array { .. }
        )
    };
    body.expressions
        .iter()
        .enumerate()
        .any(|(at, expr)| match &expr.kind {
            CheckedSourceBodyKind::Loop {
                body_start,
                carried,
                ..
            }
            | CheckedSourceBodyKind::While {
                body_start,
                carried,
                ..
            } => {
                (*body_start as usize..at).contains(&id)
                    && !carried.iter().all(|carry| {
                        holds_no_new_array(carry.placeholder) && holds_no_new_array(carry.next)
                    })
            }
            _ => false,
        })
}
