//! Representative records for measuring field placement: the footprint test
//! (`tests/record_layout_footprint.rs`) and the speed benchmark (`benches/record_layout.rs`) read
//! the same cases.
//!
//! Each case is measured under two rules:
//!
//! - **declared**: fields in the order the record declares them, each on its own alignment, the
//!   record rounded up to the largest. Computed here, so it stays a fixed reference.
//! - **current**: whatever `typecheck::record_layout_in_file` decides.
//!
//! Reading a field costs the same under any placement (a constant offset), so a rule can only
//! win by the bytes it saves: where values stream from memory or are read in random order.
#![allow(dead_code)]

use typecheck::{
    Limits, MemoryPlace, RecordMemoryLayout, SourceType, check_file, record_layout_in_file,
};

pub struct Spec {
    /// Shown in reports and benchmark names.
    pub label: &'static str,
    /// The record, as declared in [`SOURCE`].
    pub ty: &'static str,
    /// The bytes a value takes under the current rule.
    pub size: u64,
    /// Why this case gains or does not.
    pub why: &'static str,
}

pub const SOURCE: &str = "\
#unrestricted
Byte is in 0 to 255
#unrestricted
Short is in 0 to 65535
#unrestricted
Count32 is in 0 to 4294967295
#unrestricted
Wide is in 0 to 18446744073709551615
#unrestricted
Packet has
    kind Byte
    length Short
#unrestricted
ByteWideShort has
    small Byte
    wide Wide
    short Short
#unrestricted
ByteWideByte has
    first Byte
    wide Wide
    last Byte
#unrestricted
Alternating has
    a Byte
    b Count32
    c Byte
    d Count32
#unrestricted
BytesAroundShort has
    first Byte
    short Short
    last Byte
#unrestricted
Nested has
    first Byte
    packet Packet
    wide Wide
    last Byte
#unrestricted
Sorted has
    wide Wide
    count Count32
    short Short
    byte Byte
#unrestricted
SameWidth has
    a Short
    b Short
    c Short
";

pub const SPECS: &[Spec] = &[
    Spec {
        label: "byte_wide_short",
        ty: "ByteWideShort",
        size: 16,
        why: "1 + 7 padding + 8 + 2 + 6 padding: the wide field first leaves 5",
    },
    Spec {
        label: "byte_wide_byte",
        ty: "ByteWideByte",
        size: 16,
        why: "both bytes after the wide field share its trailing padding",
    },
    Spec {
        label: "alternating",
        ty: "Alternating",
        size: 12,
        why: "each byte before a 4-byte field pads 3",
    },
    Spec {
        label: "bytes_around_short",
        ty: "BytesAroundShort",
        size: 4,
        why: "a byte before a 2-byte field pads 1, and the record rounds up",
    },
    Spec {
        label: "nested_record",
        ty: "Nested",
        size: 16,
        why: "a 4-byte record field placed among bytes and a wide field",
    },
    Spec {
        label: "sorted",
        ty: "Sorted",
        size: 16,
        why: "already largest alignment first: nothing to gain",
    },
    Spec {
        label: "same_width",
        ty: "SameWidth",
        size: 6,
        why: "one alignment: no padding to remove",
    },
];

pub struct Case {
    pub spec: &'static Spec,
    pub declared: Placement,
    pub current: Placement,
}

/// Where a rule puts each field, in declared order, and the stride of an array of them.
#[derive(Debug, Clone)]
pub struct Placement {
    pub size: u64,
    pub alignment: u64,
    pub fields: Vec<MemoryPlace>,
}

impl Placement {
    fn declared(record: &RecordMemoryLayout) -> Self {
        let (mut end, mut alignment) = (0u64, 1u64);
        let fields = record
            .fields
            .iter()
            .map(|field| {
                let offset = end.next_multiple_of(field.alignment);
                end = offset + field.size;
                alignment = alignment.max(field.alignment);
                MemoryPlace { offset, ..*field }
            })
            .collect();
        Placement {
            size: end.next_multiple_of(alignment),
            alignment,
            fields,
        }
    }

    fn current(record: &RecordMemoryLayout) -> Self {
        Placement {
            size: record.size,
            alignment: record.alignment,
            fields: record.fields.clone(),
        }
    }

    /// The bytes of `values` (one data word per field, per record) at this rule's offsets, then
    /// [`PAD`] zero bytes.
    pub fn encode(&self, values: &[Vec<u64>]) -> Vec<u8> {
        let stride = self.size as usize;
        let mut bytes = vec![0u8; stride * values.len() + PAD];
        for (index, record) in values.iter().enumerate() {
            for (place, data) in self.fields.iter().zip(record) {
                let at = index * stride + place.offset as usize;
                let width = word(place.size) as usize;
                bytes[at..at + width].copy_from_slice(&data.to_le_bytes()[..width]);
            }
        }
        bytes
    }

    fn ctx<'a>(&self, bytes: &'a [u8]) -> Ctx<'a> {
        Ctx {
            bytes,
            stride: self.size as usize,
            count: (bytes.len() - PAD) / self.size as usize,
            fields: self
                .fields
                .iter()
                .map(|place| (place.offset as usize, word(place.size) as usize))
                .collect(),
        }
    }

    /// `one_field`: the sum of the last declared field of every record, in order.
    pub fn sum_last(&self, bytes: &[u8]) -> u64 {
        let ctx = self.ctx(bytes);
        let (offset, width) = *ctx.fields.last().expect("a field");
        let mut sum = 0u64;
        for index in 0..ctx.count {
            sum = sum.wrapping_add(read_field(bytes, index * ctx.stride + offset, width));
        }
        sum
    }

    /// `all_fields`: the sum of every field of every record, in order.
    pub fn sum_all(&self, bytes: &[u8]) -> u64 {
        let ctx = self.ctx(bytes);
        let mut sum = 0u64;
        for index in 0..ctx.count {
            sum = sum.wrapping_add(ctx.record(index * ctx.stride));
        }
        sum
    }

    /// `lookup`: [`Self::sum_all`], visiting records in the order `indices` gives (random).
    pub fn lookup(&self, bytes: &[u8], indices: &[u32]) -> u64 {
        let ctx = self.ctx(bytes);
        let mut sum = 0u64;
        for &index in indices {
            sum = sum.wrapping_add(ctx.record(index as usize * ctx.stride));
        }
        sum
    }
}

struct Ctx<'a> {
    bytes: &'a [u8],
    stride: usize,
    count: usize,
    /// Per field, in declared order: its offset and the bytes a read takes.
    fields: Vec<(usize, usize)>,
}

impl Ctx<'_> {
    #[inline(always)]
    fn record(&self, base: usize) -> u64 {
        let mut sum = 0u64;
        for &(offset, width) in &self.fields {
            sum = sum.wrapping_add(read_field(self.bytes, base + offset, width));
        }
        sum
    }
}

/// Zero bytes after the last value.
pub const PAD: usize = 8;

/// The `width` bytes of a field at `at`, read as compiled code would: only those bytes, so a
/// field never reaches into the next record's cache line. Fields are read in the same order for
/// every record, so the branch on `width` is predicted.
#[inline(always)]
fn read_field(bytes: &[u8], at: usize, width: usize) -> u64 {
    match width {
        1 => u64::from(bytes[at]),
        2 => u64::from(u16::from_le_bytes(
            bytes[at..at + 2].try_into().expect("2 bytes"),
        )),
        4 => u64::from(u32::from_le_bytes(
            bytes[at..at + 4].try_into().expect("4 bytes"),
        )),
        _ => u64::from_le_bytes(bytes[at..at + 8].try_into().expect("8 bytes")),
    }
}

/// The bytes of a field a read takes: at most one machine word.
fn word(size: u64) -> u64 {
    match size {
        0 => 0,
        1 | 2 | 4 => size,
        3 => 2,
        5..=7 => 4,
        _ => 8,
    }
}

/// A well-mixed 64-bit number from `state`.
pub fn splitmix(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// `count` records of random field values, the same under every rule.
pub fn draw(placement: &Placement, count: usize, seed: u64) -> Vec<Vec<u64>> {
    let mut state = seed;
    (0..count)
        .map(|_| {
            placement
                .fields
                .iter()
                .map(|place| {
                    let width = word(place.size);
                    let data = splitmix(&mut state);
                    if width >= 8 {
                        data
                    } else {
                        data & ((1u64 << (8 * width)) - 1)
                    }
                })
                .collect()
        })
        .collect()
}

/// Indices into `count` values, in random order, the same for every rule.
pub fn shuffled(count: usize, seed: u64) -> Vec<u32> {
    let mut state = seed;
    (0..count)
        .map(|_| (splitmix(&mut state) % count as u64) as u32)
        .collect()
}

fn named(file: &typecheck::CheckedSourceFile, function: &str) -> SourceType {
    file.functions
        .iter()
        .find(|candidate| candidate.name == function)
        .unwrap_or_else(|| panic!("no function {function}"))
        .result
}

/// Check [`SOURCE`] and place every case by both rules.
pub fn load() -> Vec<Case> {
    let mut source = SOURCE.to_owned();
    for (index, spec) in SPECS.iter().enumerate() {
        source.push_str(&format!(
            "probe_{index}(value {ty}) {ty}: value\n",
            ty = spec.ty
        ));
    }
    let parsed = parser::parse_strict(&source).expect("corpus parses");
    let file = check_file(&parsed, Limits::default()).expect("corpus checks");
    SPECS
        .iter()
        .enumerate()
        .map(|(index, spec)| {
            let record = record_layout_in_file(&file, named(&file, &format!("probe_{index}")))
                .unwrap_or_else(|| panic!("{} has no layout", spec.ty));
            Case {
                spec,
                declared: Placement::declared(&record),
                current: Placement::current(&record),
            }
        })
        .collect()
}
