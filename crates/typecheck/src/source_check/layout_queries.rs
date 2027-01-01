//! `#size(T)` and `#alignment(T)`: the bytes a value of `T` takes and the address multiple it
//! sits on, known at check time.
//!
//! A domain takes the fewest whole machine bytes (1, 2, 4, 8, 16, 32) its range needs, signed
//! when it reaches below zero; a record places its fields largest alignment first (declared
//! order among equals), each on its own alignment, and rounds up to the largest. An address is a
//! number like any other. For a type parameter nothing is known yet: the query is some positive
//! number, and a bound that must hold for every type has to hold for all of them. Arrays are not
//! defined here yet.
//!
//! A sum takes room only for the members it admits (`Byte or Failure.Overflow` reserves nothing
//! for a large `Failure.Detailed`). Its members are told apart, in order of preference:
//!
//! 1. A sum whose members carry nothing and all give integer values (`.Fine = 0`) stores those
//!    values: the fewest whole bytes their range needs. The values are the layout.
//! 2. A sum of one member is that member.
//! 3. A number inside one member whose range leaves whole-byte values unused (a niche) holds
//!    the others as those values, when it spares one for each: first the values above its
//!    range, upward, then the values from the lowest its bytes hold, upward. Their data sits wholly before or after that number. Used only when it takes fewer bytes than a tag; on a tie, the tag, which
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

/// How deep sums and records may nest inside one layout.
const LAYOUT_DEPTH_MAX: usize = 32;

/// What a nominal type is made of.
enum Nominal {
    /// A domain: the number it holds.
    Number(SourceType),
    /// A record: its fields, with the instance's arguments.
    Fields(Vec<SourceType>),
}

/// Where the layout walk reads types from: the module being checked, or an instantiated file.
trait Types {
    type Stop;

    /// Accounts for one more type visited.
    fn visit(&mut self) -> std::result::Result<(), Self::Stop> {
        Ok(())
    }

    /// What the aggregate `ty` is made of, when this source defines it.
    fn nominal(&mut self, ty: SourceType) -> std::result::Result<Option<Nominal>, Self::Stop>;

    /// The members of the sum `ty` in the order its layout numbers them, each with the value it
    /// stands for, if it has one.
    fn members(
        &mut self,
        ty: SourceType,
    ) -> std::result::Result<Option<Vec<(SourceType, Option<MemberTag>)>>, Self::Stop>;
}

/// What layout needs of `ty`: its size and alignment, and where its numbers' ranges are. `None`
/// where no layout is defined (arrays).
fn shape<T: Types>(
    types: &mut T,
    ty: SourceType,
    depth: usize,
) -> std::result::Result<Option<Shape>, T::Stop> {
    types.visit()?;
    if depth > LAYOUT_DEPTH_MAX {
        return Ok(None);
    }
    Ok(match ty {
        SourceType::Unit => Some(Shape::Opaque {
            size: 0,
            alignment: 1,
        }),
        SourceType::Integer { lower, upper } => Some(Shape::number(lower, upper)),
        SourceType::Aggregate { .. } => match types.nominal(ty)? {
            None => None,
            Some(Nominal::Number(number)) => shape(types, number, depth + 1)?,
            Some(Nominal::Fields(fields)) => shapes(types, &fields, depth + 1)?.map(Shape::Record),
        },
        SourceType::Sum { .. } => {
            placed_members(types, ty, depth + 1)?.map(|members| union_shape(&members))
        }
        _ => None,
    })
}

fn shapes<T: Types>(
    types: &mut T,
    of: &[SourceType],
    depth: usize,
) -> std::result::Result<Option<Vec<Shape>>, T::Stop> {
    let mut shapes = Vec::with_capacity(of.len());
    for &ty in of {
        let Some(found) = shape(types, ty, depth)? else {
            return Ok(None);
        };
        shapes.push(found);
    }
    Ok(Some(shapes))
}

/// The shape and value of each member of the sum `ty`, or `None` when a member's layout is not
/// defined.
fn placed_members<T: Types>(
    types: &mut T,
    ty: SourceType,
    depth: usize,
) -> std::result::Result<Option<Vec<(Shape, Option<MemberTag>)>>, T::Stop> {
    let Some(members) = types.members(ty)? else {
        return Ok(None);
    };
    let mut placed = Vec::with_capacity(members.len());
    for (member, tag) in members {
        let Some(found) = shape(types, member, depth)? else {
            return Ok(None);
        };
        placed.push((found, tag));
    }
    Ok(Some(placed))
}

impl Types for Checker<'_> {
    type Stop = Flaw;

    fn visit(&mut self) -> Result<()> {
        self.charge(4)
    }

    fn nominal(&mut self, ty: SourceType) -> Result<Option<Nominal>> {
        if let Some((lower, upper)) = self.domain_bounds_of(ty) {
            return Ok(Some(Nominal::Number(SourceType::Integer { lower, upper })));
        }
        let SourceType::Aggregate { id } = ty else {
            return Ok(None);
        };
        let instance = self.module.instances[id as usize].clone();
        let declared: Vec<SourceType> = self.module.layouts[instance.schema()]
            .schema
            .fields
            .iter()
            .map(CheckedSourceField::stored)
            .collect();
        let mut fields = Vec::with_capacity(declared.len());
        for field in declared {
            fields.push(self.substitute(field, &instance.arguments)?);
        }
        Ok(Some(Nominal::Fields(fields)))
    }

    fn members(&mut self, ty: SourceType) -> Result<Option<Vec<(SourceType, Option<MemberTag>)>>> {
        let SourceType::Sum { id } = ty else {
            return Ok(None);
        };
        let arguments = self.module.instances[id as usize].arguments.clone();
        let members = self.recorded_variants(ty);
        self.charge(members.len() + 1)?;
        let mut tagged = Vec::with_capacity(members.len());
        for member in members {
            // A member of a generic sum not yet made with this instance's arguments (`.Full(element)`
            // of `Slot(Small)`) is made with them now; a concrete one is unchanged.
            let member = if arguments.is_empty() {
                member
            } else {
                self.substitute(member, &arguments)?
            };
            tagged.push((member, self.member_tag(member)));
        }
        Ok(Some(tagged))
    }
}

/// An instantiated file, which holds every type it needs already made.
struct FileTypes<'a>(&'a CheckedSourceFile);

impl Types for FileTypes<'_> {
    type Stop = std::convert::Infallible;

    fn nominal(&mut self, ty: SourceType) -> std::result::Result<Option<Nominal>, Self::Stop> {
        Ok(file_nominal(self.0, ty))
    }

    fn members(
        &mut self,
        ty: SourceType,
    ) -> std::result::Result<Option<Vec<(SourceType, Option<MemberTag>)>>, Self::Stop> {
        Ok(sum_members_in_file(self.0, ty).map(|members| {
            members
                .into_iter()
                .map(|member| (member, file_member_tag(self.0, member)))
                .collect()
        }))
    }
}

fn file_aggregate(
    file: &CheckedSourceFile,
    ty: SourceType,
) -> Option<(&CheckedSourceAggregate, &[SourceType])> {
    let SourceType::Aggregate { id } = ty else {
        return None;
    };
    let instance = file.instances.get(id as usize)?;
    let CheckedSourceInstanceHead::Nominal { schema } = instance.head else {
        return None;
    };
    Some((file.aggregates.get(schema as usize)?, &instance.arguments))
}

fn file_nominal(file: &CheckedSourceFile, ty: SourceType) -> Option<Nominal> {
    let (aggregate, arguments) = file_aggregate(file, ty)?;
    let made = |ty: SourceType| file.substituted(ty, arguments);
    if aggregate.kind == AggregateKind::Domain {
        return Some(Nominal::Number(made(aggregate.fields.first()?.ty)?));
    }
    let fields = aggregate.fields.iter().map(|field| made(field.stored()));
    Some(Nominal::Fields(fields.collect::<Option<_>>()?))
}

fn file_member_tag(file: &CheckedSourceFile, member: SourceType) -> Option<MemberTag> {
    match file_aggregate(file, member)?.0.discriminant {
        Some(Discriminant::Integer(value)) => Some(MemberTag::Value(value)),
        _ => None,
    }
}

/// The result of a walk that cannot stop early.
fn found<T>(walked: std::result::Result<T, std::convert::Infallible>) -> T {
    match walked {
        Ok(value) => value,
        Err(never) => match never {},
    }
}

impl Checker<'_> {
    /// `(size, alignment)` of a type with no parameters left to find, or `None` when this
    /// checker does not define the layout of its kind.
    pub(super) fn layout_of(&mut self, ty: SourceType) -> Result<Option<(I256, I256)>> {
        Ok(shape(self, ty, 0)?.map(|shape| {
            let (size, alignment) = shape.place();
            (I256::from(size), I256::from(alignment))
        }))
    }

    /// Where each field of the record `ty` sits, in declared order.
    pub(super) fn record_places(&mut self, ty: SourceType) -> Result<Option<Vec<MemoryPlace>>> {
        let Some(Nominal::Fields(fields)) = self.nominal(ty)? else {
            return Ok(None);
        };
        Ok(shapes(self, &fields, 1)?.map(|fields| Shape::record(&fields).fields))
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
                let known = self.proof.scalars.contains(identity);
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
        // Memory a value is put in by its size outlives any loan the checker follows: nothing
        // there says what the value borrows, or for how long.
        if self.may_borrow(ty) {
            let detail = format!(
                "{} holds a borrow, so it is not kept in memory",
                self.type_phrase(ty)
            );
            return Err(self.explain(
                SourceCheckError::BorrowEscape,
                SourceCheckCode::BorrowEscape,
                detail,
                explain::Support::Fix("keep a value that borrows nothing".to_owned()),
            ));
        }
        let Some((size, aligned)) = self.layout_of(ty)? else {
            let detail = "the layout of this kind of type is not defined yet".to_owned();
            return Err(self.explain(
                SourceCheckError::Unsupported,
                SourceCheckCode::NotSupported,
                detail,
                explain::Support::Here("it has no size or alignment yet".to_owned()),
            ));
        };
        let number = if alignment { aligned } else { size };
        Ok(Value::integer(number, number))
    }
}

/// `(size, alignment)` in bytes of a type of an instantiated file, by the same rule as the
/// checker's. `None` where no layout is defined.
pub fn layout_in_file(file: &CheckedSourceFile, ty: SourceType) -> Option<(u64, u64)> {
    Some(found(shape(&mut FileTypes(file), ty, 0))?.place())
}

/// Where each field of the record `ty` of an instantiated file sits, in the order the record
/// declares them; `None` when `ty` is not a record or a field's layout is not defined.
pub fn record_layout_in_file(
    file: &CheckedSourceFile,
    ty: SourceType,
) -> Option<RecordMemoryLayout> {
    if file_aggregate(file, ty)?.0.kind != AggregateKind::Record {
        return None;
    }
    let Some(Nominal::Fields(fields)) = file_nominal(file, ty) else {
        return None;
    };
    let fields = found(shapes(&mut FileTypes(file), &fields, 1))?;
    Some(Shape::record(&fields))
}

/// The memory layout of the sum `ty` of an instantiated file; `None` when `ty` is not a sum, is
/// not instantiated, or a member's layout is not defined.
pub fn sum_layout_in_file(file: &CheckedSourceFile, ty: SourceType) -> Option<SumMemoryLayout> {
    let members = found(placed_members(&mut FileTypes(file), ty, 0))?;
    Some(sum_layout(&members))
}

/// The members of the sum `ty` of an instantiated file, in the order its layout numbers them:
/// a member that is itself a sum stands for its own members.
pub fn sum_members_in_file(file: &CheckedSourceFile, ty: SourceType) -> Option<Vec<SourceType>> {
    let mut members = Vec::new();
    file_sum_members(file, ty, &mut members, 0)?;
    Some(members)
}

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
        let member = file.substituted(*variant, &instance.arguments)?;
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

impl CheckedSourceFile {
    /// `ty` with each type parameter replaced by its entry of `arguments`. A type applied to
    /// parameters becomes the instance of it this file holds with the arguments; `None` when
    /// the file holds none.
    pub fn substituted(&self, ty: SourceType, arguments: &[SourceType]) -> Option<SourceType> {
        let id = match ty {
            SourceType::Generic { index } => return arguments.get(index as usize).copied(),
            SourceType::Aggregate { id } | SourceType::Sum { id } => id,
            other => return Some(other),
        };
        let instance = self.instances.get(id as usize)?;
        let made: Vec<SourceType> = instance
            .arguments
            .iter()
            .map(|argument| self.substituted(*argument, arguments))
            .collect::<Option<_>>()?;
        if made == instance.arguments {
            return Some(ty);
        }
        let found = self
            .instances
            .iter()
            .position(|other| other.head == instance.head && other.arguments == made)?
            as u32;
        Some(match ty {
            SourceType::Aggregate { .. } => SourceType::Aggregate { id: found },
            _ => SourceType::Sum { id: found },
        })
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
