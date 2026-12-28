//! How a value travels in registers: how many numbers it is, a record's fields one after
//! another, and a union as its tag and widest payload or, when it has one, as a niche.

use crate::Facts;
use crate::mono;
use num_traits::ToPrimitive;
use typecheck::{
    AggregateKind, CheckedSourceBody, CheckedSourceCallee, CheckedSourceField,
    CheckedSourceInstanceHead, SourceType,
};

/// The most numbers a record may hold and still travel in registers; see `register_width`.
pub const REGISTER_LIMIT: usize = 16;

/// The maximum flattened register width accepted for a value held in a stack slot.
pub const SLOT_REGISTERS_MAX: usize = 512;

/// How a register holds what it holds: its bits, and whether its number reads as signed.
pub type Held = (u32, bool);

/// A whole register: an address, a case's identity, either half of a 128-bit number.
pub const WHOLE: Held = (64, false);

/// The narrowest of 8, 16, 32 and 64 bits that holds every number from `lower` to `upper`,
/// signed when `lower` is below zero.
pub fn narrowest(lower: i128, upper: i128) -> Held {
    let signed = lower < 0;
    [8, 16, 32]
        .into_iter()
        .map(|bits| (bits, signed))
        .find(|held| holds(*held, lower) && holds(*held, upper))
        .unwrap_or((64, signed))
}

/// Whether `value` is one of the numbers a register held as `held` says can hold.
pub fn holds((bits, signed): Held, value: i128) -> bool {
    match signed {
        true => (-(1i128 << (bits - 1))..1i128 << (bits - 1)).contains(&value),
        false => (0..1i128 << bits).contains(&value),
    }
}

/// How a sum travels in registers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SumForm {
    /// Its member's tag, then the widest payload.
    Tagged,
    /// The registers of `carrier`. Every other member is one value of register `register` (the
    /// number at memory `offset`) that `carrier` never holds, its payload in the other registers.
    Niche {
        carrier: SourceType,
        width: usize,
        offset: u64,
        register: usize,
        others: Vec<(SourceType, i64)>,
    },
}

/// What a sum's registers mean, comparable between modules: members are named by their tags,
/// which every module spells the same.
#[derive(Debug, PartialEq, Eq)]
pub enum FormKey {
    Tagged {
        width: usize,
        /// Each member's identity and its tag, by identity.
        tags: Vec<(i64, i64)>,
    },
    Niche {
        width: usize,
        register: usize,
        carrier: i64,
        others: Vec<(i64, i64)>,
    },
}

pub fn fits_u64(ty: &SourceType) -> bool {
    let SourceType::Integer { lower, upper } = ty else {
        return false;
    };
    [lower, upper]
        .into_iter()
        .all(|bound| bound.to_u64().is_some())
}

/// A number that fits 128 bits (and may be wider than a register): signed, or non-negative
/// and unsigned (the product of two `U64`s). 128-bit addition, subtraction and multiplication
/// are exact modulo 2^128, so either reading of the bits is right for a result of its type.
pub fn fits_wide(ty: &SourceType) -> bool {
    let SourceType::Integer { lower, upper } = ty else {
        return false;
    };
    let signed = [lower, upper]
        .into_iter()
        .all(|bound| bound.to_i128().is_some());
    signed
        || [lower, upper]
            .into_iter()
            .all(|bound| bound.to_u128().is_some())
}

/// Whether a number of this type is held in 128 bits: it fits no register, signed or unsigned.
pub fn is_wide(ty: &SourceType) -> bool {
    fits_wide(ty) && !fits_i64(ty) && !fits_u64(ty)
}

pub fn fits_i64(ty: &SourceType) -> bool {
    let SourceType::Integer { lower, upper } = ty else {
        return false;
    };
    [lower, upper]
        .into_iter()
        .all(|bound| bound.to_i64().is_some())
}

/// A signed or unsigned 64-bit domain: one register, with no check needed to read it.
pub fn fits_register(ty: &SourceType) -> bool {
    fits_i64(ty) || fits_u64(ty)
}

pub fn integer_type(ty: &SourceType) -> Option<&'static str> {
    fits_register(ty).then_some("i64")
}

impl Facts<'_> {
    /// The registers each carried value of a loop takes.
    pub fn carry_widths(
        &self,
        body: &CheckedSourceBody,
        carried: &[typecheck::CheckedSourceLoopCarry],
    ) -> Option<Vec<usize>> {
        carried
            .iter()
            .map(|carry| self.register_width(&body.expressions[carry.placeholder as usize].ty))
            .collect()
    }

    /// An owned array of a known length: its element's size in bytes and its length.
    pub fn owned_array(&self, ty: &SourceType) -> Option<(u64, u32)> {
        let SourceType::Array { id } = ty else {
            return None;
        };
        let instance = self.file.instances.get(*id as usize)?;
        let CheckedSourceInstanceHead::Array { extent } = instance.head else {
            return None;
        };
        let (element, row) = typecheck::flat_element(self.file, *instance.arguments.first()?)?;
        let bytes = match self.memory_element(&element) {
            Some((bits, _)) => u64::from(bits / 8),
            None => typecheck::record_layout_in_file(self.file, element)?.size,
        };
        Some((bytes, extent.checked_mul(row)?))
    }

    /// The owned arrays a value of `ty` holds, by the register that holds each one's address and
    /// its size in bytes. `None` when an owned array sits where no register names it (inside a
    /// sum): such a value is not passed at all, so no address can outlive its slot.
    pub fn array_slots(&self, ty: &SourceType) -> Option<Vec<(usize, u64)>> {
        let mut found = Vec::new();
        self.collect_array_slots(ty, 0, &mut found, 0)?;
        Some(found)
    }

    pub fn collect_array_slots(
        &self,
        ty: &SourceType,
        base: usize,
        found: &mut Vec<(usize, u64)>,
        depth: usize,
    ) -> Option<()> {
        if depth > 8 {
            return None;
        }
        if let Some((bytes, extent)) = self.owned_array(ty) {
            found.push((base, bytes.checked_mul(u64::from(extent))?));
            return Some(());
        }
        if self.slotted_record(ty).is_some() {
            found.push((base, self.slot_places(ty)?.1));
            return Some(());
        }
        match ty {
            SourceType::Aggregate { id } => {
                let instance = self.file.instances.get(*id as usize)?;
                let CheckedSourceInstanceHead::Nominal { schema } = instance.head else {
                    return Some(());
                };
                let aggregate = self.file.aggregates.get(schema as usize)?;
                if aggregate.kind != AggregateKind::Record {
                    return Some(());
                }
                let mut offset = base;
                for field in &aggregate.fields {
                    let field_ty = match field.stored() {
                        SourceType::Generic { index } => *instance.arguments.get(index as usize)?,
                        other => other,
                    };
                    if field.borrow.is_none() {
                        self.collect_array_slots(&field_ty, offset, found, depth + 1)?;
                    }
                    offset +=
                        if field.borrow.is_some() && matches!(field.ty, SourceType::Array { .. }) {
                            1
                        } else {
                            self.register_width(&field_ty).unwrap_or(0)
                        };
                }
                Some(())
            }
            SourceType::Sum { .. } => {
                // A member holding an owned array would carry its address out: refused.
                for variant in &self.sum_cases(ty)? {
                    let mut inner = Vec::new();
                    self.collect_array_slots(variant, 0, &mut inner, depth + 1)?;
                    if !inner.is_empty() {
                        return None;
                    }
                }
                Some(())
            }
            _ => Some(()),
        }
    }

    /// The width in bits an element of type `ty` takes in memory, and whether it is signed: the
    /// narrowest of 8, 16, 32 and 64 bits that holds its range.
    pub fn memory_element(&self, ty: &SourceType) -> Option<(u32, bool)> {
        let range = match ty {
            SourceType::Integer { lower, upper } => Some((*lower, *upper)),
            _ => {
                let schema = self.domain_of(ty)?;
                match self.file.aggregates.get(schema)?.fields.first()?.ty {
                    SourceType::Integer { lower, upper } => Some((lower, upper)),
                    _ => None,
                }
            }
        }?;
        let element = SourceType::Integer {
            lower: range.0,
            upper: range.1,
        };
        if !fits_register(&element) {
            return None;
        }
        let (lower, upper) = (range.0.to_i128()?, range.1.to_i128()?);
        let signed = lower < 0;
        let fits = |bits: u32| {
            if signed {
                lower >= -(1i128 << (bits - 1)) && upper < (1i128 << (bits - 1))
            } else {
                lower >= 0 && upper < (1i128 << bits)
            }
        };
        [8, 16, 32, 64]
            .into_iter()
            .find(|bits| fits(*bits))
            .map(|bits| (bits, signed))
    }

    /// The width in bits a number of type `ty` (an integer, or a domain over one) is held in
    /// inside a function, and whether its range goes below zero: as in memory, or 128 bits.
    pub fn number_bits(&self, ty: &SourceType) -> Option<(u32, bool)> {
        if self.wide_number(ty) {
            let SourceType::Integer { lower, .. } = self.range_bounds(ty)? else {
                return None;
            };
            return Some((128, lower.to_i128().is_some_and(|lower| lower < 0)));
        }
        self.memory_element(ty)
    }

    /// The schema of the linear or unrestricted domain `ty` names, when it is one.
    pub fn domain_of(&self, ty: &SourceType) -> Option<usize> {
        let SourceType::Aggregate { id } = ty else {
            return None;
        };
        let CheckedSourceInstanceHead::Nominal { schema } =
            self.file.instances.get(*id as usize)?.head
        else {
            return None;
        };
        self.is_domain(schema).then_some(schema as usize)
    }

    /// Whether `ty` is a number held in 128 bits: a wide integer, or a domain over one. Inside a
    /// function it is one `i128`; it is passed as two registers, the low bits first.
    pub fn wide_number(&self, ty: &SourceType) -> bool {
        is_wide(ty) || self.wide_domain(ty)
    }

    fn wide_domain(&self, ty: &SourceType) -> bool {
        self.schema_of(ty)
            .and_then(|schema| self.file.aggregates.get(schema as usize))
            .is_some_and(|aggregate| {
                aggregate.kind == AggregateKind::Domain
                    && aggregate
                        .fields
                        .first()
                        .is_some_and(|field| is_wide(&field.ty))
            })
    }

    /// How many registers a value of `ty` is passed in, to a function or back from one.
    pub fn passing_width(&self, ty: &SourceType) -> Option<usize> {
        if self.wide_number(ty) {
            return Some(2);
        }
        self.register_width(ty)
    }

    /// How each register a value of `ty` is passed in, to a function or back from one: in its own
    /// bits (see [`Self::register_kinds`]) when they are fewer than 64, `None` for a whole `i64`
    /// register. The `#entry` and machine code take theirs as their types say, as any function
    /// does: a `Word` is a whole register because its range is, not because of who takes it.
    pub fn passed_registers(&self, ty: &SourceType) -> Option<Vec<Option<Held>>> {
        let width = self.passing_width(ty)?;
        if self.wide_number(ty) {
            return Some(vec![None; width]);
        }
        Some(
            self.register_kinds(ty)?
                .into_iter()
                .map(|kind| (kind.0 < 64).then_some(kind))
                .collect(),
        )
    }

    /// [`Self::passed_registers`] for a parameter or the result of `callee`, of type `ty`, read
    /// in the arena it is written in, as [`Self::callee_parameter_width`] reads it.
    pub fn callee_registers(
        &self,
        callee: CheckedSourceCallee,
        ty: &SourceType,
    ) -> Option<Vec<Option<Held>>> {
        match callee {
            CheckedSourceCallee::Dependency { dependency, .. } if self.module_world_differs() => {
                self.dependency(dependency)?.passed_registers(ty)
            }
            _ => self.passed_registers(ty),
        }
    }

    /// The bits each register of a value of `ty` is held in, and whether what it holds reads as
    /// signed: a number its own ([`Self::number_bits`]), a record its fields' one after another,
    /// and a sum its tag's then, at each place after it, the widest any member puts there (see
    /// [`Self::sum_kinds`]). An address, a 128-bit number's halves and a case's identity take a
    /// whole register. Both sides of a call read it from the type alone, so they agree.
    pub fn register_kinds(&self, ty: &SourceType) -> Option<Vec<Held>> {
        let width = self.register_width(ty)?;
        Some(
            self.kinds_of(ty, 0)
                .filter(|kinds| kinds.len() == width)
                .unwrap_or_else(|| vec![WHOLE; width]),
        )
    }

    fn kinds_of(&self, ty: &SourceType, depth: usize) -> Option<Vec<Held>> {
        if depth > 16 {
            return None;
        }
        if matches!(ty, SourceType::Unit) {
            return Some(Vec::new());
        }
        if self.wide_number(ty) {
            return Some(vec![WHOLE; 2]);
        }
        if self.owned_array(ty).is_some() || matches!(ty, SourceType::Array { .. }) {
            return Some(vec![WHOLE]);
        }
        if let SourceType::Sum { .. } = ty {
            return self.sum_kinds(ty, depth);
        }
        if let SourceType::Integer { .. } = ty {
            return Some(vec![self.number_bits(ty)?]);
        }
        if self.domain_of(ty).is_some() {
            return Some(vec![self.number_bits(ty)?]);
        }
        if let SourceType::Aggregate { .. } = ty
            && self.tagged(ty)
        {
            let identity = i128::from(self.case_identity(ty)?);
            return Some(vec![narrowest(identity, identity)]);
        }
        if self.slotted_record(ty).is_some() {
            return Some(vec![WHOLE]);
        }
        if let SourceType::Sequence { id } = ty {
            let mut kinds = Vec::new();
            for part in &self.file.instances.get(*id as usize)?.arguments {
                kinds.extend(self.kinds_of(part, depth + 1)?);
            }
            return Some(kinds);
        }
        self.spread_kinds(ty, depth)
    }

    /// [`Self::register_kinds`] of a record's fields laid out one after another, whatever its
    /// class: those of a record held in a stack slot are what the slot holds.
    pub fn spread_kinds(&self, ty: &SourceType, depth: usize) -> Option<Vec<Held>> {
        let SourceType::Aggregate { id } = ty else {
            return None;
        };
        let instance = self.file.instances.get(*id as usize)?;
        let CheckedSourceInstanceHead::Nominal { schema } = instance.head else {
            return None;
        };
        let aggregate = self.file.aggregates.get(schema as usize)?;
        if aggregate.kind != AggregateKind::Record {
            return None;
        }
        let mut kinds = Vec::new();
        for field in &aggregate.fields {
            kinds.extend(self.member_field_kinds(field, &instance.arguments, depth)?);
        }
        Some(kinds)
    }

    /// [`Self::member_field_width`] as kinds: a borrowed array is its address.
    fn member_field_kinds(
        &self,
        field: &CheckedSourceField,
        arguments: &[SourceType],
        depth: usize,
    ) -> Option<Vec<Held>> {
        match field.stored() {
            SourceType::Generic { index } if field.borrow.is_none() => {
                self.kinds_of(arguments.get(index as usize)?, depth + 1)
            }
            SourceType::Array { .. } if field.borrow.is_some() => Some(vec![WHOLE]),
            other => self.kinds_of(&other, depth + 1),
        }
    }

    /// The kinds of the payload registers of member `schema`, made with `arguments`, as
    /// [`Self::payload_width_of`] counts them.
    pub fn payload_kinds_of(&self, schema: u32, arguments: &[SourceType]) -> Option<Vec<Held>> {
        self.payload_kinds_at(schema, arguments, 0)
    }

    fn payload_kinds_at(
        &self,
        schema: u32,
        arguments: &[SourceType],
        depth: usize,
    ) -> Option<Vec<Held>> {
        let aggregate = self.file.aggregates.get(schema as usize)?;
        let made = !aggregate.parameters.is_empty() && aggregate.kind == AggregateKind::Record;
        let arguments = if made { arguments } else { &[] };
        let mut kinds = Vec::new();
        for field in &aggregate.fields {
            kinds.extend(self.member_field_kinds(field, arguments, depth)?);
        }
        Some(kinds)
    }

    /// The kinds of a sum's registers. A tag takes the narrowest bits that hold every member's
    /// tag. Members share the registers after it, so each takes the most bits any member puts
    /// there, signed if any member's number of those bits is, whatever order the members come
    /// in; a member reads its own number back from the low bits. The register a niche is in
    /// holds only the carrier's number and the other members' values, in the carrier's bits
    /// when those values fit them, else a whole register.
    pub fn sum_kinds(&self, ty: &SourceType, depth: usize) -> Option<Vec<Held>> {
        let width = self.sum_width(ty)?;
        let mut kinds: Vec<Option<Held>> = vec![None; width];
        let form = self.sum_form(ty);
        let cases = self.sum_cases(ty)?;
        if form == SumForm::Tagged {
            let mut tags = Vec::with_capacity(cases.len());
            for case in &cases {
                tags.push(i128::from(self.tag_in(ty, case)?));
            }
            let lower = tags.iter().copied().min()?;
            let upper = tags.iter().copied().max()?;
            kinds[0] = Some(narrowest(lower, upper));
        }
        for case in &cases {
            let schema = self.schema_of(case)?;
            let arguments = self.member_arguments(ty, schema).unwrap_or_default();
            let payload = self.payload_kinds_at(schema, &arguments, depth + 1)?;
            let registers = self.payload_registers(ty, schema)?;
            if payload.len() != registers.len() {
                return None;
            }
            for (kind, register) in payload.into_iter().zip(registers) {
                let place = kinds.get_mut(register)?;
                *place = Some(match *place {
                    Some(held) if held.0 > kind.0 => held,
                    Some(held) if held.0 == kind.0 => (held.0, held.1 || kind.1),
                    _ => kind,
                });
            }
        }
        let mut kinds: Vec<Held> = kinds
            .into_iter()
            .map(|kind| kind.unwrap_or(WHOLE))
            .collect();
        if let SumForm::Niche {
            register, others, ..
        } = form
        {
            let held = *kinds.get(register)?;
            if others
                .iter()
                .any(|(_, value)| !holds(held, i128::from(*value)))
            {
                kinds[register] = (64, held.1);
            }
        }
        Some(kinds)
    }

    pub fn is_domain(&self, schema: u32) -> bool {
        self.file
            .aggregates
            .get(schema as usize)
            .is_some_and(|aggregate| {
                aggregate.kind == AggregateKind::Domain
                    && aggregate
                        .fields
                        .first()
                        .is_some_and(|field| fits_register(&field.ty))
            })
    }

    /// How many numbers a value of `ty` is, with no limit; `None` where it has no register form.
    pub fn flat_width(&self, ty: &SourceType, depth: usize) -> Option<usize> {
        if depth > 16 {
            return None;
        }
        if matches!(ty, SourceType::Unit) {
            return Some(0);
        }
        if self.machine_type(ty).is_some() {
            return Some(1);
        }
        let SourceType::Aggregate { .. } = ty else {
            return None;
        };
        let aggregate = self.file.aggregates.get(self.schema_of(ty)? as usize)?;
        if aggregate.kind != AggregateKind::Record {
            return None;
        }
        let mut total = 0;
        for field in &aggregate.fields {
            total += if (field.borrow.is_some() && matches!(field.ty, SourceType::Array { .. }))
                || self.owned_array(&field.ty).is_some()
            {
                1
            } else {
                self.flat_width(&field.stored(), depth + 1)?
            };
        }
        Some(total)
    }

    /// A field's registers. A borrowed array (`data ref [element; len]`) is the address of its
    /// first element, one register; its length is the sibling field.
    pub fn field_width(&self, field: &CheckedSourceField) -> Option<usize> {
        if field.borrow.is_some() && matches!(field.ty, SourceType::Array { .. }) {
            return Some(1);
        }
        self.register_width(&field.stored())
    }

    /// How many numbers a value of this type is passed as: one for a number, a domain or a
    /// tag, none for unit, and for a record of such the sum of its fields.
    ///
    /// A record travels in registers only up to `REGISTER_LIMIT` numbers; wider values use
    /// stack slots, passed by their address. The representation depends on the type alone so
    /// callers and callees in different modules always agree.
    pub fn register_width(&self, ty: &SourceType) -> Option<usize> {
        if matches!(ty, SourceType::Unit) {
            return Some(0);
        }
        // A 128-bit number: its low bits, then its high bits.
        if self.wide_number(ty) {
            return Some(2);
        }
        // An owned array of a known length is held in a stack slot and passed by its address.
        if self.owned_array(ty).is_some() {
            return Some(1);
        }
        // An array view, including the address of one borrowed element.
        if let SourceType::Array { id } = ty
            && self.file.instances.get(*id as usize)?.head == CheckedSourceInstanceHead::Slice
        {
            return Some(1);
        }
        if self.machine_type(ty).is_some() {
            return Some(1);
        }
        if let SourceType::Sum { .. } = ty {
            return self.sum_width(ty);
        }
        // A bundle of an exit's result and outputs: its parts' registers, no tag.
        if let SourceType::Sequence { .. } = ty {
            return self
                .bundle_offsets(ty)
                .map(|offsets| *offsets.last().unwrap_or(&0));
        }
        let SourceType::Aggregate { id } = ty else {
            return None;
        };
        let instance = self.file.instances.get(*id as usize)?;
        let CheckedSourceInstanceHead::Nominal { schema } = instance.head else {
            return None;
        };
        let aggregate = self.file.aggregates.get(schema as usize)?;
        if aggregate.kind != AggregateKind::Record {
            return None;
        }
        let total = self.spread_width(ty)?;
        if total > REGISTER_LIMIT {
            // Wider than the registers: held in a stack slot and passed by its address.
            return (total <= SLOT_REGISTERS_MAX).then_some(1);
        }
        (1..=REGISTER_LIMIT).contains(&total).then_some(total)
    }

    /// Where each part of a bundle (a `Sequence`) begins in its registers, then its width.
    pub fn bundle_offsets(&self, ty: &SourceType) -> Option<Vec<usize>> {
        let SourceType::Sequence { id } = ty else {
            return None;
        };
        let instance = self.file.instances.get(*id as usize)?;
        let mut offsets = vec![0];
        for part in &instance.arguments {
            let next = offsets.last()? + self.register_width(part)?;
            offsets.push(next);
        }
        Some(offsets)
    }

    /// The registers a record's fields take laid out one after another, whatever its class.
    pub fn spread_width(&self, ty: &SourceType) -> Option<usize> {
        let SourceType::Aggregate { id } = ty else {
            return None;
        };
        let instance = self.file.instances.get(*id as usize)?;
        let CheckedSourceInstanceHead::Nominal { schema } = instance.head else {
            return None;
        };
        let aggregate = self.file.aggregates.get(schema as usize)?;
        if aggregate.kind != AggregateKind::Record {
            return None;
        }
        let mut total = 0;
        for field in &aggregate.fields {
            total += match field.stored() {
                // A field of a type parameter is the type the instance was made with.
                SourceType::Generic { index } if field.borrow.is_none() => {
                    self.register_width(instance.arguments.get(index as usize)?)?
                }
                _ => self.field_width(field)?,
            };
        }
        Some(total)
    }

    /// A record held in a stack slot because it is wider than the registers: its spread width.
    pub fn slotted_record(&self, ty: &SourceType) -> Option<usize> {
        let width = self.spread_width(ty)?;
        (width > REGISTER_LIMIT && width <= SLOT_REGISTERS_MAX).then_some(width)
    }

    /// Where each register of a record held in a stack slot is in the slot: its byte and the bits
    /// it is held in ([`Self::spread_kinds`]), one after another, each at a multiple of its own
    /// bytes. Then the slot's bytes.
    pub fn slot_places(&self, ty: &SourceType) -> Option<(Vec<(u64, Held)>, u64)> {
        let width = self.slotted_record(ty)?;
        let kinds = self.spread_kinds(ty, 0)?;
        if kinds.len() != width {
            return None;
        }
        let mut places = Vec::with_capacity(width);
        let mut end = 0u64;
        for kind in kinds {
            let bytes = u64::from(kind.0 / 8);
            let at = end.next_multiple_of(bytes);
            places.push((at, kind));
            end = at + bytes;
        }
        Some((places, end))
    }

    /// How the sum `ty` travels: a niche when its memory layout has one (see
    /// `typecheck::sum_layout_in_file`), the niche is one whole register of the member that
    /// carries it, and every other member's payload fits in the rest; otherwise its tag and payload.
    pub fn sum_form(&self, ty: &SourceType) -> SumForm {
        self.niche_form(ty).unwrap_or(SumForm::Tagged)
    }

    pub fn niche_form(&self, ty: &SourceType) -> Option<SumForm> {
        let layout = typecheck::sum_layout_in_file(self.file, *ty)?;
        let typecheck::SumEncoding::Niche { member, offset, .. } = layout.encoding else {
            return None;
        };
        let members = typecheck::sum_members_in_file(self.file, *ty)?;
        let cases = self.sum_cases(ty)?;
        if members.len() != cases.len() || members.iter().any(|member| !cases.contains(member)) {
            return None;
        }
        let carrier = *members.get(member)?;
        let arguments = self.member_arguments(ty, self.schema_of(&carrier)?)?;
        let register = self.niche_register(&carrier, &arguments, offset)?;
        let width = self.payload_width_of(self.schema_of(&carrier)?, &arguments)?;
        let mut others = Vec::with_capacity(members.len() - 1);
        for (index, case) in members.iter().enumerate() {
            if index == member {
                continue;
            }
            let schema = self.schema_of(case)?;
            if self.payload_width_of(schema, &self.member_arguments(ty, schema)?)? >= width {
                return None;
            }
            others.push((*case, layout.niche_value(index)?.to_i64()?));
        }
        (register < width).then_some(SumForm::Niche {
            carrier,
            width,
            offset,
            register,
            others,
        })
    }

    /// The register of `record` (made with `arguments`) that holds the number at memory `offset`:
    /// a number, a pointer, or the niche of a union that travels as a niche itself. `None` for
    /// anything else, a union's 64-bit tag among them.
    pub fn niche_register(
        &self,
        record: &SourceType,
        arguments: &[SourceType],
        offset: u64,
    ) -> Option<usize> {
        let aggregate = self.file.aggregates.get(self.schema_of(record)? as usize)?;
        let places = typecheck::record_layout_in_file(self.file, *record)?.fields;
        let mut before = 0;
        for (field, place) in aggregate.fields.iter().zip(&places) {
            let width = self.member_field_width(field, arguments)?;
            if (place.offset..place.offset + place.size.max(1)).contains(&offset) {
                let ty = match field.stored() {
                    SourceType::Generic { index } => *arguments.get(index as usize)?,
                    other => other,
                };
                let within = offset - place.offset;
                return match ty {
                    SourceType::Sum { .. } => match self.sum_form(&ty) {
                        SumForm::Niche {
                            offset, register, ..
                        } if offset == within => Some(before + register),
                        _ => None,
                    },
                    SourceType::Integer { .. } => {
                        (within == 0 && width == 1 && !is_wide(&ty)).then_some(before)
                    }
                    SourceType::Aggregate { .. } if self.domain_of(&ty).is_some() => {
                        (within == 0 && width == 1 && !is_wide(&ty)).then_some(before)
                    }
                    SourceType::Aggregate { .. } => {
                        let inner = self.member_arguments(&ty, self.schema_of(&ty)?)?;
                        Some(before + self.niche_register(&ty, &inner, within)?)
                    }
                    _ => None,
                };
            }
            before += width;
        }
        None
    }

    /// The tag of member `case` in a tagged `ty`, as its memory layout has it
    /// (`typecheck::sum_layout_in_file`): its integer value when every member has one, else its
    /// place among the members. A sum without a layout in this file tags by [`Self::case_identity`].
    pub fn tag_in(&self, ty: &SourceType, case: &SourceType) -> Option<i64> {
        let Some(layout) = typecheck::sum_layout_in_file(self.file, *ty) else {
            return self.case_identity(case);
        };
        if let typecheck::SumEncoding::Tagged { values: true, .. } = layout.encoding {
            return self.case_identity(case);
        }
        let members = typecheck::sum_members_in_file(self.file, *ty)?;
        let cases = self.sum_cases(ty)?;
        if members.len() != cases.len() || members.iter().any(|member| !cases.contains(member)) {
            return self.case_identity(case);
        }
        Some(members.iter().position(|member| member == case)? as i64)
    }

    /// Whether every member of the tagged `from` has the same tag in the tagged `to`, so a
    /// `from` is a `to` as it is, padded.
    pub fn same_tags(&self, from: &SourceType, to: &SourceType) -> Option<bool> {
        for case in self.sum_cases(from)? {
            let Some(there) = self.counterpart(&case, to) else {
                continue;
            };
            if self.tag_in(from, &case)? != self.tag_in(to, &there)? {
                return Some(false);
            }
        }
        Some(true)
    }

    /// Which registers of a `ty` hold the payload of its member `schema`, in order: those after
    /// the tag, all of the carrier's, or for another member of a niche, the carrier's registers
    /// other than the niche.
    pub fn payload_registers(&self, ty: &SourceType, schema: u32) -> Option<Vec<usize>> {
        let arguments = self.member_arguments(ty, schema).unwrap_or_default();
        let width = self.payload_width_of(schema, &arguments)?;
        Some(match self.sum_form(ty) {
            SumForm::Tagged => (1..1 + width).collect(),
            SumForm::Niche { carrier, .. } if self.schema_of(&carrier) == Some(schema) => {
                (0..width).collect()
            }
            SumForm::Niche { register, .. } => {
                (0..).filter(|&k| k != register).take(width).collect()
            }
        })
    }

    /// The case of the sum `to` that `case` is: itself, or for a number case, `to`'s own.
    pub fn counterpart(&self, case: &SourceType, to: &SourceType) -> Option<SourceType> {
        let cases = self.sum_cases(to)?;
        if cases.contains(case) {
            return Some(*case);
        }
        let schema = self.schema_of(case)?;
        if let Some(found) = cases
            .iter()
            .find(|other| self.schema_of(other) == Some(schema))
        {
            return Some(*found);
        }
        let number = |ty: &SourceType| {
            self.schema_of(ty)
                .and_then(|schema| self.file.aggregates.get(schema as usize))
                .is_some_and(|aggregate| aggregate.name.ends_with(".#number"))
        };
        if number(case) {
            return cases.iter().find(|other| number(other)).copied();
        }
        None
    }

    pub fn form_key(&self, ty: &SourceType) -> Option<FormKey> {
        Some(match self.sum_form(ty) {
            SumForm::Tagged => {
                let mut tags = self
                    .sum_cases(ty)?
                    .iter()
                    .map(|case| Some((self.case_identity(case)?, self.tag_in(ty, case)?)))
                    .collect::<Option<Vec<_>>>()?;
                tags.sort_unstable();
                FormKey::Tagged {
                    width: self.sum_width(ty)?,
                    tags,
                }
            }
            SumForm::Niche {
                carrier,
                width,
                register,
                others,
                ..
            } => {
                let mut keyed = others
                    .iter()
                    .map(|(case, value)| Some((self.case_identity(case)?, *value)))
                    .collect::<Option<Vec<_>>>()?;
                keyed.sort_unstable();
                FormKey::Niche {
                    width,
                    register,
                    carrier: self.case_identity(&carrier)?,
                    others: keyed,
                }
            }
        })
    }

    /// Whether a `local` sum of this file and a `foreign` one of `callee`'s module travel in the
    /// same registers. Anything else, and every sum of a world, is one type in both.
    pub fn same_form_there(
        &self,
        callee: CheckedSourceCallee,
        local: &SourceType,
        foreign: &SourceType,
    ) -> Option<bool> {
        let CheckedSourceCallee::Dependency { dependency, .. } = callee else {
            return Some(true);
        };
        if self.world || !matches!(local, SourceType::Sum { .. }) {
            return Some(true);
        }
        let there = self.dependency(dependency)?;
        Some(self.form_key(local)? == there.form_key(foreign)?)
    }

    /// A sum that holds payloads travels as its tag then the widest payload any member has,
    /// shorter ones padded with zeros: one shape for every member, so a caller and a callee
    /// agree on it by the type alone. One whose members all have no payload is its tag only.
    /// One with a niche travels as the member that carries it (see [`Self::sum_form`]).
    pub fn sum_width(&self, ty: &SourceType) -> Option<usize> {
        if let SumForm::Niche { width, .. } = self.sum_form(ty) {
            return Some(width);
        }
        let variants = &self.sum_cases(ty)?;
        let mut tags = Vec::new();
        let mut widest = 0;
        for variant in variants {
            let SourceType::Aggregate { .. } = variant else {
                return None;
            };
            let member = self.schema_of(variant)?;
            let tag = self.case_identity(variant)?;
            if tags.contains(&tag) {
                return None;
            }
            tags.push(tag);
            let arguments = self.member_arguments(ty, member)?;
            let payload = self.payload_width_of(member, &arguments)?;
            widest = widest.max(payload);
        }
        if tags.is_empty() {
            return None;
        }
        let total = 1 + widest;
        (total <= REGISTER_LIMIT).then_some(total)
    }

    /// The cases of the sum `ty` as this instance holds them: a type parameter member is what the
    /// instance was made with, and one made with a union is that union's cases.
    pub fn sum_cases(&self, ty: &SourceType) -> Option<Vec<SourceType>> {
        let SourceType::Sum { id } = ty else {
            return None;
        };
        let arguments = &self.file.instances.get(*id as usize)?.arguments;
        let mut cases = Vec::new();
        for template in &self
            .file
            .aggregates
            .get(self.schema_of(ty)? as usize)?
            .variants
        {
            let SourceType::Generic { index } = template else {
                // A case of its own, made with the instance's arguments; after
                // monomorphisation a union member stands where its parameter was, and flattens.
                let case = self.substituted(*template, arguments).unwrap_or(*template);
                let made = match case {
                    SourceType::Sum { .. } => self.sum_cases(&case)?,
                    other => vec![other],
                };
                for case in made {
                    if !cases.contains(&case) {
                        cases.push(case);
                    }
                }
                continue;
            };
            let argument = *arguments.get(*index as usize)?;
            let made = match argument {
                SourceType::Sum { .. } => self.sum_cases(&argument)?,
                // A range: the union's number case, made with the range's numbers.
                other if self.range_bounds(&other).is_some() => {
                    vec![self.parameter_number_case(ty, *index, arguments, other)?]
                }
                other => vec![other],
            };
            for case in made {
                if !cases.contains(&case) {
                    cases.push(case);
                }
            }
        }
        Some(cases)
    }

    /// `template` with each type parameter replaced by its argument, as an instance the checker
    /// made; `None` when it made none.
    pub fn substituted(
        &self,
        template: SourceType,
        arguments: &[SourceType],
    ) -> Option<SourceType> {
        let id = match template {
            SourceType::Generic { index } => return arguments.get(index as usize).copied(),
            SourceType::Aggregate { id } | SourceType::Sum { id } => id,
            other => return Some(other),
        };
        let instance = self.file.instances.get(id as usize)?;
        if instance.arguments.is_empty() {
            return Some(template);
        }
        let mut made = Vec::with_capacity(instance.arguments.len());
        for argument in &instance.arguments {
            made.push(self.substituted(*argument, arguments)?);
        }
        if made == instance.arguments {
            return Some(template);
        }
        let found = self
            .file
            .instances
            .iter()
            .position(|other| other.head == instance.head && other.arguments == made)?;
        Some(match template {
            SourceType::Sum { .. } => SourceType::Sum { id: found as u32 },
            _ => SourceType::Aggregate { id: found as u32 },
        })
    }

    /// The numbers of a range, as an integer type: the range itself, or a domain's own.
    pub fn range_bounds(&self, ty: &SourceType) -> Option<SourceType> {
        match ty {
            SourceType::Integer { .. } => Some(*ty),
            SourceType::Aggregate { .. } => {
                let aggregate = self.file.aggregates.get(self.schema_of(ty)? as usize)?;
                if aggregate.kind != AggregateKind::Domain {
                    return None;
                }
                match aggregate.fields.first()?.ty {
                    integer @ SourceType::Integer { .. } => Some(integer),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// The number case of the sum `ty` made with the range `range` for its parameter `index`, as
    /// the checker made it: the parameter is the range's numbers.
    pub fn parameter_number_case(
        &self,
        ty: &SourceType,
        index: u32,
        arguments: &[SourceType],
        range: SourceType,
    ) -> Option<SourceType> {
        let name = format!(
            "{}.#number",
            self.file.aggregates.get(self.schema_of(ty)? as usize)?.name
        );
        let layout = self
            .file
            .aggregates
            .iter()
            .position(|aggregate| aggregate.name == name)? as u32;
        let numbers = self.range_bounds(&range)?;
        let mut made = arguments.to_vec();
        *made.get_mut(index as usize)? = numbers;
        let found = self.file.instances.iter().position(|instance| {
            matches!(instance.head, CheckedSourceInstanceHead::Nominal { schema } if schema == layout) && instance.arguments == made
        })?;
        Some(SourceType::Aggregate { id: found as u32 })
    }

    /// The type arguments of member `schema` as it stands in `ty`: the member's own instance,
    /// or, in a sum, the member's arguments read through the sum's (`Value(x)` of `Checked(Small)`
    /// is `Value(Small)`).
    pub fn member_arguments(&self, ty: &SourceType, schema: u32) -> Option<Vec<SourceType>> {
        match ty {
            SourceType::Aggregate { id } => {
                Some(self.file.instances.get(*id as usize)?.arguments.clone())
            }
            SourceType::Sum { id } => {
                let sum = self.file.instances.get(*id as usize)?;
                let variants = &self.sum_cases(ty)?;
                let variant = variants
                    .iter()
                    .find(|variant| self.schema_of(variant) == Some(schema))?;
                let SourceType::Aggregate { id: member } = variant else {
                    return None;
                };
                self.file
                    .instances
                    .get(*member as usize)?
                    .arguments
                    .iter()
                    .map(|argument| match argument {
                        SourceType::Generic { index } => {
                            sum.arguments.get(*index as usize).copied()
                        }
                        other => Some(*other),
                    })
                    .collect()
            }
            _ => None,
        }
    }

    /// The registers `field` of a member made with `arguments` takes: a field of a type parameter
    /// is the type the member was made with.
    pub fn member_field_width(
        &self,
        field: &CheckedSourceField,
        arguments: &[SourceType],
    ) -> Option<usize> {
        match field.stored() {
            SourceType::Generic { index } if field.borrow.is_none() => {
                self.register_width(arguments.get(index as usize)?)
            }
            _ => self.field_width(field),
        }
    }

    /// The registers the fields of member `schema`, made with `arguments`, take together.
    pub fn payload_width_of(&self, schema: u32, arguments: &[SourceType]) -> Option<usize> {
        let aggregate = self.file.aggregates.get(schema as usize)?;
        if aggregate.parameters.is_empty() || aggregate.kind != AggregateKind::Record {
            return self.payload_width(schema);
        }
        if arguments.len() != aggregate.parameters.len() {
            return None;
        }
        let mut total = 0;
        for field in &aggregate.fields {
            total += self.member_field_width(field, arguments)?;
        }
        Some(total)
    }

    /// The registers the fields of member `schema` take together.
    pub fn payload_width(&self, schema: u32) -> Option<usize> {
        let aggregate = self.file.aggregates.get(schema as usize)?;
        // A domain member of a sum is its number: one register.
        if aggregate.kind == AggregateKind::Domain && aggregate.parameters.is_empty() {
            return aggregate
                .fields
                .first()
                .and_then(|field| self.field_width(field))
                .filter(|width| *width == 1);
        }
        if aggregate.kind != AggregateKind::Record || !aggregate.parameters.is_empty() {
            return None;
        }
        let mut total = 0;
        for field in &aggregate.fields {
            total += self.field_width(field)?;
        }
        Some(total)
    }

    /// Where field `index` of a record of numbers sits in its registers: (first, count).
    pub fn field_slot(&self, ty: &SourceType, index: usize) -> Option<(usize, usize)> {
        self.register_width(ty)?;
        let SourceType::Aggregate { id } = ty else {
            return None;
        };
        let CheckedSourceInstanceHead::Nominal { schema } =
            self.file.instances.get(*id as usize)?.head
        else {
            return None;
        };
        let fields = &self.file.aggregates.get(schema as usize)?.fields;
        let mut offset = 0;
        for field in fields.get(..index)? {
            offset += self.field_width(field)?;
        }
        Some((offset, self.field_width(fields.get(index)?)?))
    }

    /// The registers of parameter types of `callee`, read in the arena they are written in: a
    /// function of another module speaks of that module's instances.
    pub fn callee_parameter_width(
        &self,
        callee: CheckedSourceCallee,
        types: impl Iterator<Item = SourceType>,
    ) -> Option<usize> {
        match callee {
            CheckedSourceCallee::Dependency { dependency, .. } if self.module_world_differs() => {
                let there = self.dependency(dependency)?;
                types
                    .map(|ty| there.passing_width(&ty))
                    .sum::<Option<usize>>()
            }
            _ => types
                .map(|ty| self.passing_width(&ty))
                .sum::<Option<usize>>(),
        }
    }

    /// Whether this context lowers a module's own file (a function of a dependency is then
    /// written in the dependency's arena), as opposed to a world file where all instances unify.
    pub fn module_world_differs(&self) -> bool {
        !self.world
    }

    /// The MLIR type of a value of `ty`: an integer, a domain, which is its integer, or a
    /// value that is only which variant it is, which is its tag.
    pub fn machine_type(&self, ty: &SourceType) -> Option<&'static str> {
        integer_type(ty)
            .or_else(|| self.domain_of(ty).map(|_| "i64"))
            .or_else(|| self.tagged(ty).then_some("i64"))
    }

    /// A record with no fields and no parameters: nothing to carry but its identity.
    pub fn nullary(&self, schema: u32) -> bool {
        self.file
            .aggregates
            .get(schema as usize)
            .is_some_and(|aggregate| {
                // A case of a generic union with no payload ranges over the union's parameters
                // but still holds nothing: its tag alone.
                aggregate.kind == AggregateKind::Record
                    && aggregate.fields.is_empty()
                    && (aggregate.parameters.is_empty() || aggregate.name.contains('.'))
                    && aggregate.variants.is_empty()
            })
    }

    /// The schema of an instance, when it is a nominal one.
    pub fn schema_of(&self, ty: &SourceType) -> Option<u32> {
        let (SourceType::Aggregate { id } | SourceType::Sum { id }) = ty else {
            return None;
        };
        let CheckedSourceInstanceHead::Nominal { schema } =
            self.file.instances.get(*id as usize)?.head
        else {
            return None;
        };
        Some(schema)
    }

    /// Whether a value of `ty` is only a tag: a record with nothing in it, or a union of
    /// them whose tags all differ.
    pub fn tagged(&self, ty: &SourceType) -> bool {
        let Some(schema) = self.schema_of(ty) else {
            return false;
        };
        match ty {
            SourceType::Aggregate { .. } => self.nullary(schema),
            SourceType::Sum { .. } => {
                let Some(variants) = self.sum_cases(ty) else {
                    return false;
                };
                let mut tags = Vec::new();
                for variant in &variants {
                    let Some(member) = self.schema_of(variant) else {
                        return false;
                    };
                    let Some(tag) = self
                        .nullary(member)
                        .then(|| self.case_identity(variant))
                        .flatten()
                    else {
                        return false;
                    };
                    if tags.contains(&tag) {
                        return false;
                    }
                    tags.push(tag);
                }
                !tags.is_empty()
            }
            _ => false,
        }
    }

    /// Which case `case` (a type) is, the same in every module: a 64-bit hash of its own name and,
    /// for one instance of a generic type, its arguments spelled out (`Maybe(Point).None` is not
    /// `Maybe(Maybe(Point)).None`). Two cases of one union that hash alike make the union
    /// unlowerable, never ambiguous. A case with an integer discriminant (`Success = 0`) is that
    /// integer instead. Monomorphisation fixes an instance's discriminant this way. A record with
    /// nothing in it travels as this; inside a union, [`Self::tag_in`] is its tag.
    pub fn case_identity(&self, case: &SourceType) -> Option<i64> {
        let schema = self.schema_of(case)?;
        let aggregate = self.file.aggregates.get(schema as usize)?;
        if let Some(typecheck::Discriminant::Integer(value)) = &aggregate.discriminant {
            return value.to_i64();
        }
        // A number case is one shape in every union, so it is one tag in every union.
        if aggregate.name.ends_with(".#number") {
            return Some(mono::tag_hash("#number"));
        }
        let arguments = match case {
            SourceType::Aggregate { id } => &self.file.instances.get(*id as usize)?.arguments,
            _ => return Some(mono::tag_hash(&aggregate.name)),
        };
        let mut spelled = aggregate.name.clone();
        if !arguments.is_empty() {
            let mut parts = Vec::with_capacity(arguments.len());
            for argument in arguments {
                parts.push(self.spell(argument)?);
            }
            spelled.push_str(&format!("({})", parts.join(", ")));
        }
        Some(mono::tag_hash(&spelled))
    }

    /// A concrete type spelled as [`mono::spell`] spells it.
    pub fn spell(&self, ty: &SourceType) -> Option<String> {
        let id = match ty {
            SourceType::Unit => return Some("()".to_owned()),
            SourceType::Integer { lower, upper } => return Some(format!("{lower} to {upper}")),
            SourceType::Aggregate { id }
            | SourceType::Sum { id }
            | SourceType::Array { id }
            | SourceType::Sequence { id } => *id,
            _ => return None,
        };
        let instance = self.file.instances.get(id as usize)?;
        let mut parts = Vec::with_capacity(instance.arguments.len());
        for argument in &instance.arguments {
            parts.push(self.spell(argument)?);
        }
        Some(match instance.head {
            CheckedSourceInstanceHead::Nominal { schema } => {
                let name = &self.file.aggregates.get(schema as usize)?.name;
                if parts.is_empty() {
                    name.clone()
                } else {
                    format!("{name}({})", parts.join(", "))
                }
            }
            CheckedSourceInstanceHead::Array { extent } => {
                format!("[{}; {extent}]", parts.first()?)
            }
            CheckedSourceInstanceHead::Slice => format!("[{}]", parts.first()?),
            CheckedSourceInstanceHead::Sequence => format!("({})", parts.join(", ")),
            CheckedSourceInstanceHead::Sized => return None,
        })
    }
}
