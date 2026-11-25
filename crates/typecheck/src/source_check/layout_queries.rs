//! `#size(T)` and `#alignment(T)`: the bytes a value of `T` takes and the address multiple it
//! sits on, known at check time like `#target.register_bits`.
//!
//! A domain takes the fewest whole machine bytes (1, 2, 4, 8, 16, 32) its range needs, signed
//! when it reaches below zero; a pointer takes a register; a record places its fields largest
//! alignment first (declared order among equals), each on its own alignment, and rounds up to
//! the largest. For a type parameter nothing is known yet: the query is some positive number,
//! and a bound that must hold for every type has to hold for all of them. Sums and arrays are
//! not defined here yet.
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
                let bytes = I256::from(self.target.register_bits / 8);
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
            _ => Ok(None),
        }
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
/// the target the file was checked for, a record as [`record_layout_in_file`].
/// `None` where the checker defines no layout (sums, arrays).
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

/// Where one field of a record sits in its bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryPlace {
    pub offset: u64,
    pub size: u64,
    pub alignment: u64,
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
