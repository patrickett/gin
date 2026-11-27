//! `#size(T)` and `#alignment(T)`: the bytes a value of `T` takes and the address multiple it
//! sits on, known at check time like `#target.register_bits`.
//!
//! A domain takes the fewest whole machine bytes (1, 2, 4, 8, 16, 32) its range needs, signed
//! when it reaches below zero; a pointer takes a register, and holds an address of at least its
//! pointee's alignment, so 0 (`NULL`) and the values below the alignment are never one; a record
//! places its fields largest alignment first (declared order among equals), each on its own
//! alignment, and rounds up to the largest. For a type parameter nothing is known yet: the query
//! is some positive number, and a bound that must hold for every type has to hold for all of
//! them. Arrays are not defined here yet.
//!
//! A sum takes room only for the members it admits (`Byte or Failure.Overflow` reserves nothing
//! for a large `Failure.Detailed`). Its members are told apart, in order of preference:
//!
//! 1. A sum whose members carry nothing and all give integer values (`.Fine = 0`) stores those
//!    values: the fewest whole bytes their range needs. The values are the layout.
//! 2. A sum of one member is that member.
//! 3. A number inside one member whose range leaves whole-byte values unused (a niche) holds
//!    the others as those values, when it spares one for each: first the values above its
//!    range, upward, then the values from the lowest its bytes hold, upward, so a pointer's
//!    other member is 0, C's `NULL`. Their data sits wholly before or after that number. Used only when it takes fewer bytes than a tag; on a tie, the tag, which
//!    reads faster. A sum inside a member offers the values its own tag or niche leaves unused.
//! 4. Otherwise a tag numbering the members in order, in the fewest whole bytes, comes first,
//!    and each member follows it on its own alignment; the sum rounds up to the largest.
//!
//! Members are numbered by their place in the sum, not by a value of their own: a union mixes
//! members of several declarations, so there is no one numbering they share. In registers the
//! backend still tells members apart by a 64-bit tag; memory is a separate representation.
use num_traits::ToPrimitive;

use super::range_bounds::bytes_for;
use super::*;

/// The largest size or alignment a type parameter's query may be.
const UNKNOWN_MAX: i64 = 1 << 62;

impl<'a> Checker<'a> {
    /// `(size, alignment)` of a type with no parameters left to find, or `None` when this
    /// checker does not define the layout of its kind.
    pub(super) fn layout_of(&mut self, ty: SourceType) -> Result<Option<(I256, I256)>> {
        self.charge(4)?;
        match ty {
            SourceType::Unit => Ok(Some((I256::ZERO, I256::ONE))),
            SourceType::Integer { lower, upper } => {
                let bytes = I256::from(bytes_for(lower, upper));
                Ok(Some((bytes, bytes)))
            }
            SourceType::Pointer { .. } => {
                let bytes = I256::from(self.register_bits()? / 8);
                Ok(Some((bytes, bytes)))
            }
            SourceType::Aggregate { id } => {
                let instance = self.module.instances[id as usize].clone();
                let schema = instance.schema();
                if let Some((lower, upper)) = self.domain_bounds_of(ty) {
                    return self.layout_of(SourceType::Integer { lower, upper });
                }
                let fields: Vec<SourceType> = self.module.layouts[schema]
                    .schema
                    .fields
                    .iter()
                    .map(|field| field.ty)
                    .collect();
                let mut placed = Vec::with_capacity(fields.len());
                for field in fields {
                    let field = self.substitute(field, &instance.arguments)?;
                    let Some((size, alignment)) = self.layout_of(field)? else {
                        return Ok(None);
                    };
                    let (Some(size), Some(alignment)) = (size.to_u64(), alignment.to_u64()) else {
                        return Ok(None);
                    };
                    placed.push((size, alignment));
                }
                let record = place_fields(&placed);
                Ok(Some((
                    I256::from(record.size),
                    I256::from(record.alignment),
                )))
            }
            SourceType::Sum { .. } => Ok(self
                .sum_layout_of(ty)?
                .map(|sum| (I256::from(sum.size), I256::from(sum.alignment)))),
            _ => Ok(None),
        }
    }

    /// The memory layout of the sum `ty`, or `None` when a member's layout is not defined.
    pub(super) fn sum_layout_of(&mut self, ty: SourceType) -> Result<Option<SumMemoryLayout>> {
        Ok(self.sum_members_of(ty)?.map(|members| sum_layout(&members)))
    }

    /// The shape and value of each member of the sum `ty`, or `None` when a member's layout is
    /// not defined.
    fn sum_members_of(
        &mut self,
        ty: SourceType,
    ) -> Result<Option<Vec<(Shape, Option<MemberTag>)>>> {
        let SourceType::Sum { id } = ty else {
            return Ok(None);
        };
        let arguments = self.module.instances[id as usize].arguments.clone();
        let members = self.recorded_variants(ty);
        self.charge(members.len() + 1)?;
        let mut placed = Vec::with_capacity(members.len());
        for member in members {
            // A member of a generic sum not yet made with this instance's arguments (`.Full(element)`
            // of `Slot(Small)`) is made with them now; a concrete one is unchanged.
            let member = if arguments.is_empty() {
                member
            } else {
                self.substitute(member, &arguments)?
            };
            let Some(shape) = self.shape_of(member)? else {
                return Ok(None);
            };
            placed.push((shape, self.member_tag(member)));
        }
        Ok(Some(placed))
    }

    /// What layout needs of `ty`: its size and alignment, and where its numbers' ranges are.
    fn shape_of(&mut self, ty: SourceType) -> Result<Option<Shape>> {
        self.charge(4)?;
        match ty {
            SourceType::Integer { lower, upper } => Ok(Some(Shape::number(lower, upper))),
            SourceType::Aggregate { id } => {
                if let Some((lower, upper)) = self.domain_bounds_of(ty) {
                    return Ok(Some(Shape::number(lower, upper)));
                }
                let instance = self.module.instances[id as usize].clone();
                let fields: Vec<SourceType> = self.module.layouts[instance.schema()]
                    .schema
                    .fields
                    .iter()
                    .map(|field| field.ty)
                    .collect();
                let mut shapes = Vec::with_capacity(fields.len());
                for field in fields {
                    let field = self.substitute(field, &instance.arguments)?;
                    let Some(shape) = self.shape_of(field)? else {
                        return Ok(None);
                    };
                    shapes.push(shape);
                }
                Ok(Some(Shape::Record(shapes)))
            }
            SourceType::Pointer { id } => {
                let pointee = self.module.instances[id as usize].arguments[0];
                let floor = self.pointer_floor(pointee)?;
                let bits = self.register_bits()?;
                Ok(floor.map(|floor| pointer_shape(floor, bits)))
            }
            SourceType::Sum { .. } => Ok(self
                .sum_members_of(ty)?
                .map(|members| union_shape(&members))),
            _ => Ok(self.layout_of(ty)?.and_then(|(size, alignment)| {
                Some(Shape::Opaque {
                    size: size.to_u64()?,
                    alignment: alignment.to_u64()?,
                })
            })),
        }
    }

    /// The lowest address a pointer to `pointee` may hold: its alignment, so the values below
    /// it (0, `NULL`, among them) are never an address; 1 when the pointee has no layout yet.
    /// `None` for a type parameter, whose alignment is not known until the type is made.
    pub(super) fn pointer_floor(&mut self, pointee: SourceType) -> Result<Option<I256>> {
        if matches!(pointee, SourceType::Generic { .. }) {
            return Ok(None);
        }
        Ok(Some(
            self.layout_of(pointee)?
                .map_or(I256::ONE, |(_, alignment)| alignment.max(I256::ONE)),
        ))
    }

    /// The integer value a member stands for, if it has one: one written (`.Fine = 0`), or the
    /// 64-bit hash instantiation gives a case of a generic type (see `ginc`'s monomorphisation).
    fn member_tag(&self, member: SourceType) -> Option<MemberTag> {
        let SourceType::Aggregate { id } = member else {
            return None;
        };
        let instance = &self.module.instances[id as usize];
        let schema = &self.module.layouts[instance.schema()].schema;
        if let Some(Discriminant::Integer(value)) = &schema.discriminant {
            return Some(MemberTag::Value(*value));
        }
        let hashed = !instance.arguments.is_empty()
            && schema.kind != AggregateKind::Sum
            && !schema.name.ends_with(super::sums::NUMBER_SUFFIX);
        hashed.then_some(MemberTag::Hashed)
    }

    /// The value of `#size(T)` (`alignment` false) or `#alignment(T)`.
    pub(super) fn layout_query(&mut self, ty: SourceType, alignment: bool) -> Result<Value> {
        if let SourceType::Generic { index } = ty {
            // One identity per query, so `count * #size(x)` written twice is one number.
            self.charge(self.proof.layout_ids.len() + 1)?;
            if let Some((_, _, identity)) = self
                .proof
                .layout_ids
                .iter()
                .find(|(found, wanted, _)| *found == index && *wanted == alignment)
                .copied()
            {
                let known = self.proof.scalars.iter().any(|(id, _, _)| *id == identity);
                if known {
                    let mut value = Value::integer(I256::ONE, I256::from(UNKNOWN_MAX));
                    value.identity = Some(identity);
                    return self.scalar_facts(value);
                }
            }
            let fresh = self.ensure_identity(Value::integer(I256::ONE, I256::from(UNKNOWN_MAX)))?;
            if let Some(identity) = fresh.identity {
                self.proof
                    .layout_ids
                    .retain(|(found, wanted, _)| !(*found == index && *wanted == alignment));
                self.proof.layout_ids.push((index, alignment, identity));
            }
            return Ok(fresh);
        }
        let Some((size, aligned)) = self.layout_of(ty)? else {
            let detail = "the layout of this kind of type is not defined yet".to_owned();
            return Err(self.explain(SourceCheckError::Unsupported, detail));
        };
        let number = if alignment { aligned } else { size };
        Ok(Value::integer(number, number))
    }
}

/// `(size, alignment)` in bytes of a type of an instantiated file, by the same rule as
/// `layout_of`: a domain takes the fewest whole bytes its range needs, a pointer a register of
/// the target the file was checked for, a record as [`record_layout_in_file`], a sum as [`sum_layout_in_file`].
/// `None` where the checker defines no layout (arrays).
pub fn layout_in_file(file: &CheckedSourceFile, ty: SourceType) -> Option<(u64, u64)> {
    match ty {
        SourceType::Unit => Some((0, 1)),
        SourceType::Integer { lower, upper } => {
            let bytes = u64::from(bytes_for(lower, upper));
            Some((bytes, bytes))
        }
        SourceType::Pointer { .. } => {
            let bytes = u64::from(file.register_bits / 8);
            Some((bytes, bytes))
        }
        SourceType::Aggregate { id } => {
            let CheckedSourceInstanceHead::Nominal { schema } =
                file.instances.get(id as usize)?.head
            else {
                return None;
            };
            let aggregate = file.aggregates.get(schema as usize)?;
            if aggregate.kind == AggregateKind::Domain {
                let arguments = &file.instances.get(id as usize)?.arguments;
                let number = substitute_in_file(file, aggregate.fields.first()?.ty, arguments)?;
                return layout_in_file(file, number);
            }
            record_layout_in_file(file, ty).map(|record| (record.size, record.alignment))
        }
        SourceType::Sum { .. } => sum_layout_in_file(file, ty).map(|sum| (sum.size, sum.alignment)),
        _ => None,
    }
}

/// Where each field of the record `ty` of an instantiated file sits, in the order the record
/// declares them; `None` when `ty` is not a record or a field's layout is not defined.
pub fn record_layout_in_file(
    file: &CheckedSourceFile,
    ty: SourceType,
) -> Option<RecordMemoryLayout> {
    let SourceType::Aggregate { id } = ty else {
        return None;
    };
    let CheckedSourceInstanceHead::Nominal { schema } = file.instances.get(id as usize)?.head
    else {
        return None;
    };
    let arguments = &file.instances.get(id as usize)?.arguments;
    let aggregate = file.aggregates.get(schema as usize)?;
    if aggregate.kind != AggregateKind::Record {
        return None;
    }
    let placed: Option<Vec<(u64, u64)>> = aggregate
        .fields
        .iter()
        .map(|field| layout_in_file(file, substitute_in_file(file, field.ty, arguments)?))
        .collect();
    Some(place_fields(&placed?))
}

/// The memory layout of the sum `ty` of an instantiated file, by the same rule as the checker's;
/// `None` when `ty` is not a sum, is not instantiated, or a member's layout is not defined.
pub fn sum_layout_in_file(file: &CheckedSourceFile, ty: SourceType) -> Option<SumMemoryLayout> {
    Some(sum_layout(&file_sum_placed(file, ty, 0)?))
}

/// The members of the sum `ty` of an instantiated file, in the order its layout numbers them:
/// a member that is itself a sum stands for its own members.
pub fn sum_members_in_file(file: &CheckedSourceFile, ty: SourceType) -> Option<Vec<SourceType>> {
    let mut members = Vec::new();
    file_sum_members(file, ty, &mut members, 0)?;
    Some(members)
}

/// [`Checker::sum_members_of`] for a sum of an instantiated file.
fn file_sum_placed(
    file: &CheckedSourceFile,
    ty: SourceType,
    depth: usize,
) -> Option<Vec<(Shape, Option<MemberTag>)>> {
    let mut members = Vec::new();
    file_sum_members(file, ty, &mut members, depth)?;
    let mut placed = Vec::with_capacity(members.len());
    for member in members {
        let tag = match member {
            SourceType::Aggregate { id } => match file.instances.get(id as usize)?.head {
                CheckedSourceInstanceHead::Nominal { schema } => {
                    match &file.aggregates.get(schema as usize)?.discriminant {
                        Some(Discriminant::Integer(value)) => Some(MemberTag::Value(*value)),
                        _ => None,
                    }
                }
                _ => None,
            },
            _ => None,
        };
        placed.push((shape_in_file(file, member, depth + 1)?, tag));
    }
    Some(placed)
}

/// How deep sums and records may nest inside one layout.
const LAYOUT_DEPTH_MAX: usize = 32;

/// The members of the sum `ty`, a member that is itself a sum standing for its own members.
fn file_sum_members(
    file: &CheckedSourceFile,
    ty: SourceType,
    members: &mut Vec<SourceType>,
    depth: usize,
) -> Option<()> {
    let SourceType::Sum { id } = ty else {
        return None;
    };
    if depth > LAYOUT_DEPTH_MAX {
        return None;
    }
    let instance = file.instances.get(id as usize)?;
    let CheckedSourceInstanceHead::Nominal { schema } = instance.head else {
        return None;
    };
    for variant in &file.aggregates.get(schema as usize)?.variants {
        // A sum applied to arguments has members written with its parameters: each is the
        // member made with the arguments.
        let member = substitute_in_file(file, *variant, &instance.arguments)?;
        match member {
            SourceType::Sum { .. } => file_sum_members(file, member, members, depth + 1)?,
            SourceType::Aggregate { .. } if !members.contains(&member) => members.push(member),
            SourceType::Aggregate { .. } => {}
            // A range given for a parameter becomes the union's number case, which this file
            // does not name.
            _ => return None,
        }
    }
    Some(())
}

/// `ty` with each type parameter replaced by its entry of `arguments`. A type applied to
/// parameters becomes the instance of it this file holds with the arguments; `None` when the
/// file holds none.
fn substitute_in_file(
    file: &CheckedSourceFile,
    ty: SourceType,
    arguments: &[SourceType],
) -> Option<SourceType> {
    let id = match ty {
        SourceType::Generic { index } => return arguments.get(index as usize).copied(),
        SourceType::Aggregate { id } | SourceType::Sum { id } | SourceType::Pointer { id } => id,
        other => return Some(other),
    };
    let instance = file.instances.get(id as usize)?;
    if !instance
        .arguments
        .iter()
        .any(|argument| matches!(argument, SourceType::Generic { .. }))
    {
        return Some(ty);
    }
    let made: Vec<SourceType> = instance
        .arguments
        .iter()
        .map(|argument| substitute_in_file(file, *argument, arguments))
        .collect::<Option<_>>()?;
    let found = file
        .instances
        .iter()
        .position(|other| other.head == instance.head && other.arguments == made)?
        as u32;
    Some(match ty {
        SourceType::Aggregate { .. } => SourceType::Aggregate { id: found },
        SourceType::Sum { .. } => SourceType::Sum { id: found },
        _ => SourceType::Pointer { id: found },
    })
}

/// [`Checker::shape_of`] for a type of an instantiated file.
fn shape_in_file(file: &CheckedSourceFile, ty: SourceType, depth: usize) -> Option<Shape> {
    if depth > LAYOUT_DEPTH_MAX {
        return None;
    }
    match ty {
        SourceType::Integer { lower, upper } => Some(Shape::number(lower, upper)),
        SourceType::Aggregate { id } => {
            let CheckedSourceInstanceHead::Nominal { schema } =
                file.instances.get(id as usize)?.head
            else {
                return None;
            };
            let arguments = &file.instances.get(id as usize)?.arguments;
            let aggregate = file.aggregates.get(schema as usize)?;
            let field = |ty: SourceType| substitute_in_file(file, ty, arguments);
            if aggregate.kind == AggregateKind::Domain {
                return shape_in_file(file, field(aggregate.fields.first()?.ty)?, depth + 1);
            }
            let mut shapes = Vec::with_capacity(aggregate.fields.len());
            for declared in &aggregate.fields {
                shapes.push(shape_in_file(file, field(declared.ty)?, depth + 1)?);
            }
            Some(Shape::Record(shapes))
        }
        SourceType::Pointer { id } => {
            let pointee = *file.instances.get(id as usize)?.arguments.first()?;
            if matches!(pointee, SourceType::Generic { .. }) {
                return None;
            }
            let floor = layout_in_file(file, pointee).map_or(1, |(_, alignment)| alignment.max(1));
            Some(pointer_shape(I256::from(floor), file.register_bits))
        }
        SourceType::Sum { .. } => Some(union_shape(&file_sum_placed(file, ty, depth + 1)?)),
        _ => {
            let (size, alignment) = layout_in_file(file, ty)?;
            Some(Shape::Opaque { size, alignment })
        }
    }
}

/// How the members of a sum are told apart in memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SumEncoding {
    /// One member and nothing to tell apart.
    Alone,
    /// The number at `offset` in `member`, of `bytes` bytes, never holds the values of `above`
    /// or `below`. The other members, in order, are the values of `above` from its first, then
    /// of `below` from its first; their data never covers that number.
    Niche {
        member: usize,
        offset: u64,
        bytes: u64,
        above: ValueRun,
        below: ValueRun,
    },
    /// A tag of `bytes` bytes at offset 0: each member's integer value when `values`, else its
    /// place among the members (0, 1, ...).
    Tagged { bytes: u64, values: bool },
}

/// The values `first` to `last` of a number; none when `last` is below `first`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ValueRun {
    pub first: I256,
    pub last: I256,
}

impl ValueRun {
    /// How many values the run holds, at most `u64::MAX`.
    pub fn count(self) -> u64 {
        if self.last < self.first {
            return 0;
        }
        (self.last - self.first + I256::ONE)
            .to_u64()
            .unwrap_or(u64::MAX)
    }

    /// The run without its first `taken` values.
    fn after(self, taken: u64) -> Self {
        let taken = taken.min(self.count());
        ValueRun {
            first: self.first + I256::from(taken),
            last: self.last,
        }
    }
}

/// Where one member of a sum, or one field of a record, sits in its bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryPlace {
    pub offset: u64,
    pub size: u64,
    pub alignment: u64,
}

/// The bytes a value of a sum takes, the address multiple it sits on, and how its members share
/// them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SumMemoryLayout {
    pub size: u64,
    pub alignment: u64,
    pub encoding: SumEncoding,
    /// One per member, in the order the sum lists its members once nested sums are flattened.
    pub members: Vec<MemoryPlace>,
}

impl SumMemoryLayout {
    /// The value of the niche number that stands for `member`, when this is a niche layout and
    /// `member` is not the one carrying it: the others, in order, take the values of `above`
    /// from its first, then of `below` from its first.
    pub fn niche_value(&self, member: usize) -> Option<I256> {
        let SumEncoding::Niche {
            member: carrier,
            offset,
            bytes,
            above,
            below,
        } = self.encoding
        else {
            return None;
        };
        if member == carrier || member >= self.members.len() {
            return None;
        }
        let rank = if member < carrier { member } else { member - 1 };
        NicheField {
            offset,
            bytes,
            above,
            below,
        }
        .value(rank as u64)
    }
}

/// The bytes a value of a record takes, the address multiple it sits on, and where each field
/// sits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordMemoryLayout {
    pub size: u64,
    pub alignment: u64,
    /// One per field, in the order the record declares them.
    pub fields: Vec<MemoryPlace>,
}

/// Places fields of `(size, alignment)`, given in declared order: the largest alignment first,
/// declared order among equals, each on its own alignment, and the record rounded up to the
/// largest. Every size is a multiple of its alignment, so no padding falls between fields.
fn place_fields(fields: &[(u64, u64)]) -> RecordMemoryLayout {
    let mut order: Vec<usize> = (0..fields.len()).collect();
    order.sort_by_key(|&field| std::cmp::Reverse(fields[field].1));
    let (mut end, mut alignment) = (0u64, 1u64);
    let mut places = vec![
        MemoryPlace {
            offset: 0,
            size: 0,
            alignment: 1,
        };
        fields.len()
    ];
    for field in order {
        let (size, field_alignment) = fields[field];
        let offset = end.next_multiple_of(field_alignment);
        places[field] = MemoryPlace {
            offset,
            size,
            alignment: field_alignment,
        };
        end = offset + size;
        alignment = alignment.max(field_alignment);
    }
    RecordMemoryLayout {
        size: end.next_multiple_of(alignment),
        alignment,
        fields: places,
    }
}

/// The integer value a member stands for.
#[derive(Debug, Clone, Copy)]
enum MemberTag {
    Value(I256),
    /// A 64-bit hash, fixed only once the program is instantiated.
    Hashed,
}

/// What layout needs of a type: a number knows its range, a record its fields, a sum the values
/// its tag or niche leaves unused; anything else is only a size and an alignment.
#[derive(Debug, Clone)]
enum Shape {
    Number {
        lower: I256,
        upper: I256,
    },
    Record(Vec<Shape>),
    Sum {
        size: u64,
        alignment: u64,
        niche: Option<NicheField>,
    },
    Opaque {
        size: u64,
        alignment: u64,
    },
}

/// The values a number found inside a type never holds: those above the values it uses, and
/// those from the lowest its bytes hold up to the values it uses.
#[derive(Debug, Clone, Copy)]
struct NicheField {
    offset: u64,
    bytes: u64,
    above: ValueRun,
    below: ValueRun,
}

impl Shape {
    fn number(lower: I256, upper: I256) -> Self {
        Shape::Number { lower, upper }
    }

    fn record(fields: &[Shape]) -> RecordMemoryLayout {
        let placed: Vec<(u64, u64)> = fields.iter().map(Shape::place).collect();
        place_fields(&placed)
    }

    /// `(size, alignment)`, a record's by [`place_fields`].
    fn place(&self) -> (u64, u64) {
        match self {
            Shape::Number { lower, upper } => {
                let bytes = u64::from(bytes_for(*lower, *upper));
                (bytes, bytes)
            }
            Shape::Opaque { size, alignment }
            | Shape::Sum {
                size, alignment, ..
            } => (*size, *alignment),
            Shape::Record(fields) => {
                let record = Shape::record(fields);
                (record.size, record.alignment)
            }
        }
    }

    /// The number inside this type, at offset `base`, with the most values to spare.
    fn niche(&self, base: u64) -> Option<NicheField> {
        match self {
            Shape::Number { lower, upper } => NicheField::number(base, *lower, *upper),
            Shape::Sum { niche, .. } => niche.map(|niche| NicheField {
                offset: base + niche.offset,
                ..niche
            }),
            Shape::Opaque { .. } => None,
            Shape::Record(fields) => {
                let mut best: Option<NicheField> = None;
                for (field, place) in fields.iter().zip(Shape::record(fields).fields) {
                    if let Some(found) = field.niche(base + place.offset)
                        && best.is_none_or(|best| found.spare() > best.spare())
                    {
                        best = Some(found);
                    }
                }
                best
            }
        }
    }
}

impl NicheField {
    /// The number `lower` to `upper` at `offset`, if its bytes hold values it does not use.
    fn number(offset: u64, lower: I256, upper: I256) -> Option<Self> {
        let bytes = u64::from(bytes_for(lower, upper));
        // 32 bytes is the widest range there is; treat it as full rather than overflow.
        if bytes >= 32 {
            return None;
        }
        let (lowest, highest) = if lower < I256::ZERO {
            let half = I256::ONE << (8 * bytes - 1);
            (-half, half - I256::ONE)
        } else {
            (I256::ZERO, (I256::ONE << (8 * bytes)) - I256::ONE)
        };
        let field = NicheField {
            offset,
            bytes,
            above: ValueRun {
                first: upper + I256::ONE,
                last: highest,
            },
            below: ValueRun {
                first: lowest,
                last: lower - I256::ONE,
            },
        };
        (field.spare() > 0).then_some(field)
    }

    fn spare(self) -> u64 {
        self.above.count().saturating_add(self.below.count())
    }

    /// The value standing for the other member of `rank`: `above` first, then `below`.
    fn value(self, rank: u64) -> Option<I256> {
        let above = self.above.count();
        if rank < above {
            return Some(self.above.first + I256::from(rank));
        }
        (rank - above < self.below.count()).then(|| self.below.first + I256::from(rank - above))
    }

    /// The field once `taken` other members have their values.
    fn after(self, taken: u64) -> Self {
        let above = self.above.count();
        NicheField {
            above: self.above.after(taken),
            below: self.below.after(taken.saturating_sub(above)),
            ..self
        }
    }
}

/// A pointer is a number from `floor` to the largest address a register of `register_bits`
/// holds.
fn pointer_shape(floor: I256, register_bits: u32) -> Shape {
    Shape::number(floor, (I256::ONE << register_bits) - I256::ONE)
}

/// A sum seen from a type around it: its bytes, and the values of its tag or niche that no
/// member uses, so a sum inside a case or a field still has values to spare.
fn union_shape(members: &[(Shape, Option<MemberTag>)]) -> Shape {
    let layout = sum_layout(members);
    let others = (members.len() as u64).saturating_sub(1);
    let niche = match layout.encoding {
        SumEncoding::Alone => members.first().and_then(|(shape, _)| shape.niche(0)),
        SumEncoding::Tagged { values: false, .. } => {
            NicheField::number(0, I256::ZERO, I256::from(others))
        }
        SumEncoding::Tagged { values: true, .. } => {
            let values: Option<Vec<I256>> = members
                .iter()
                .map(|(_, tag)| match tag {
                    Some(MemberTag::Value(value)) => Some(*value),
                    _ => None,
                })
                .collect();
            values.and_then(|values| {
                NicheField::number(0, *values.iter().min()?, *values.iter().max()?)
            })
        }
        SumEncoding::Niche {
            offset,
            bytes,
            above,
            below,
            ..
        } => {
            let left = NicheField {
                offset,
                bytes,
                above,
                below,
            }
            .after(others);
            (left.spare() > 0).then_some(left)
        }
    };
    Shape::Sum {
        size: layout.size,
        alignment: layout.alignment,
        niche,
    }
}

/// The layout of a sum of `members`, by the rules in this module's documentation.
fn sum_layout(members: &[(Shape, Option<MemberTag>)]) -> SumMemoryLayout {
    let placed: Vec<(u64, u64)> = members.iter().map(|(shape, _)| shape.place()).collect();
    let at = |offset: u64, (size, alignment): (u64, u64)| MemoryPlace {
        offset,
        size,
        alignment,
    };
    if members.is_empty() {
        return SumMemoryLayout {
            size: 0,
            alignment: 1,
            encoding: SumEncoding::Alone,
            members: Vec::new(),
        };
    }
    // 1. Members that carry nothing and give values: the values are the layout.
    let carry_nothing = placed.iter().all(|(size, _)| *size == 0);
    let tags: Option<Vec<MemberTag>> = members.iter().map(|(_, tag)| *tag).collect();
    if carry_nothing && let Some(tags) = tags {
        let mut values = Vec::with_capacity(tags.len());
        for tag in tags {
            match tag {
                MemberTag::Value(value) => values.push(value),
                MemberTag::Hashed => {
                    values.clear();
                    break;
                }
            }
        }
        let bytes = match (values.iter().min(), values.iter().max()) {
            (Some(lower), Some(upper)) if values.len() == members.len() => {
                u64::from(bytes_for(*lower, *upper))
            }
            _ => 8,
        };
        return tagged(bytes, true, &placed);
    }
    // 2. One member: nothing to tell apart.
    if let [only] = placed[..] {
        return SumMemoryLayout {
            size: only.0,
            alignment: only.1,
            encoding: SumEncoding::Alone,
            members: vec![at(0, only)],
        };
    }
    // 3. A niche, when it takes fewer bytes than (4.) a tag; on a tie the tag, which reads faster.
    let last = I256::from(members.len() as u64 - 1);
    let tag = tagged(u64::from(bytes_for(I256::ZERO, last)), false, &placed);
    (0..members.len())
        .filter_map(|carrier| niche_layout(members, &placed, carrier))
        .filter(|niche| niche.size < tag.size)
        .min_by_key(|niche| niche.size)
        .unwrap_or(tag)
}

/// `carrier` holds the others as values of a number inside it that its range leaves unused; each
/// other member's data sits wholly before or after that number. `None` when no number in it
/// spares a value for every other member.
fn niche_layout(
    members: &[(Shape, Option<MemberTag>)],
    placed: &[(u64, u64)],
    carrier: usize,
) -> Option<SumMemoryLayout> {
    let niche = members[carrier].0.niche(0)?;
    if niche.spare() < (members.len() - 1) as u64 {
        return None;
    }
    let (mut end, mut alignment) = placed[carrier];
    let mut places = Vec::with_capacity(placed.len());
    for (member, &(size, member_alignment)) in placed.iter().enumerate() {
        let offset = if member == carrier || size <= niche.offset {
            0
        } else {
            (niche.offset + niche.bytes).next_multiple_of(member_alignment)
        };
        places.push(MemoryPlace {
            offset,
            size,
            alignment: member_alignment,
        });
        end = end.max(offset + size);
        alignment = alignment.max(member_alignment);
    }
    Some(SumMemoryLayout {
        size: end.next_multiple_of(alignment),
        alignment,
        encoding: SumEncoding::Niche {
            member: carrier,
            offset: niche.offset,
            bytes: niche.bytes,
            above: niche.above,
            below: niche.below,
        },
        members: places,
    })
}

/// A tag of `bytes` bytes first, then each member on its own alignment.
fn tagged(bytes: u64, values: bool, placed: &[(u64, u64)]) -> SumMemoryLayout {
    let mut alignment = bytes;
    let mut end = bytes;
    let mut members = Vec::with_capacity(placed.len());
    for &(size, member_alignment) in placed {
        let offset = bytes.next_multiple_of(member_alignment);
        members.push(MemoryPlace {
            offset,
            size,
            alignment: member_alignment,
        });
        end = end.max(offset + size);
        alignment = alignment.max(member_alignment);
    }
    SumMemoryLayout {
        size: end.next_multiple_of(alignment),
        alignment,
        encoding: SumEncoding::Tagged { bytes, values },
        members,
    }
}

/// A node that is the number `value`, and its type.
pub fn integer_node(value: u64) -> (CheckedSourceBodyKind, SourceType) {
    let number = I256::from(value);
    (
        CheckedSourceBodyKind::Integer(number),
        SourceType::Integer {
            lower: number,
            upper: number,
        },
    )
}

/// The range `left <operator> right` takes for operands of these (instantiated) types, for a sum,
/// difference or product; `None` for anything else. A template's arithmetic was typed with the
/// widest range a type parameter's size may have; once the size is known the range narrows.
pub fn arithmetic_type(
    operator: CheckedArithmetic,
    left: SourceType,
    right: SourceType,
) -> Option<SourceType> {
    let (SourceType::Integer { lower: a, upper: b }, SourceType::Integer { lower: c, upper: d }) =
        (left, right)
    else {
        return None;
    };
    if !matches!(
        operator,
        CheckedArithmetic::Add | CheckedArithmetic::Subtract | CheckedArithmetic::Multiply
    ) {
        return None;
    }
    let (lower, upper) = eval::interval(operator, (a, b), (c, d))?;
    Some(SourceType::Integer { lower, upper })
}
