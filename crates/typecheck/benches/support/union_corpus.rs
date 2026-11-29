//! Representative unions for measuring sum layouts: the footprint test
//! (`tests/union_layout_footprint.rs`) and the speed benchmark (`benches/union_layout.rs`) read
//! the same cases.
//!
//! Each case is measured under two rules:
//!
//! - **baseline**: an 8-byte tag holding the member's 64-bit hash (the tag the backend passes in
//!   a register), then one payload area as large as the largest member, on the strictest
//!   alignment. This is the simplest rule that agrees with the register form, and what `#size`
//!   would have reported had sums been given a layout without this change.
//! - **current**: whatever `typecheck::sum_layout_in_file` decides: discriminant values, a
//!   niche, or a compact tag numbering the members.
//!
//! The backend does not store sums in memory yet, so the speed benchmark encodes values into
//! byte buffers itself, by each rule, and decodes them as a `when` would: find the member, then
//! read its data. Every case states what it expects, so a case that benefits and one that does
//! not are both visible.
#![allow(dead_code)]

use i256::I256;
use num_traits::ToPrimitive;
use typecheck::{Limits, SourceType, SumEncoding, SumMemoryLayout, check_file, sum_layout_in_file};

/// What a case expects of the current rule against the baseline.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Expect {
    /// The value takes at most `1 / factor` of the baseline's bytes.
    Smaller { factor: u64 },
    /// The value takes exactly the baseline's bytes: nothing to gain.
    Unchanged,
    /// The value takes exactly this many bytes.
    Exactly(u64),
}

pub struct Spec {
    /// Shown in reports and benchmark names.
    pub label: &'static str,
    /// The sum, as declared in [`SOURCE`].
    pub ty: &'static str,
    pub expect: Expect,
    /// Why this case gains or does not.
    pub why: &'static str,
}

pub const SOURCE: &str = "\
#unrestricted
Byte is in 0 to 255
#unrestricted
Short is in 0 to 65535
#unrestricted
Wide is in 0 to 18446744073709551615
#unrestricted
Small is in 0 to 200
#unrestricted
Almost is in 0 to 254
#unrestricted
Count32 is in 0 to 4294967295
#unrestricted
Index is in 0 to 4000000000
#unrestricted
Mixed has
    small Byte
    wide Wide
    short Short
#unrestricted
Packet has
    kind Byte
    length Short
#unrestricted
Failure is .Overflow or .DivideByZero
#unrestricted
Exit is .Fine = 0 or .Bad = 1 or .Worse = 300
#unrestricted
ByteResult is Byte or Failure
#unrestricted
MaybeSmall is Small or .Unknown
#unrestricted
AlmostResult is Almost or Failure
#unrestricted
Count32Result is Count32 or Failure
#unrestricted
MaybeIndex is Index or .Missing
#unrestricted
PacketOrEmpty is Packet or .Empty
#unrestricted
WideResult is Wide or Failure
#unrestricted
MixedOrEmpty is Mixed or .Empty
#unrestricted
Detailed is .Overflow or .Report(first Wide, second Wide)
#unrestricted
MaybeMaybe is .Some(value MaybeSmall) or .Nothing
#unrestricted
ByteResultOrNothing is .Some(value ByteResult) or .Nothing
#unrestricted
Status has
    state Failure
    length Short
#unrestricted
StatusOrEmpty is Status or .Empty
#unrestricted
Located has
    position Index
    hash Wide
#unrestricted
LocatedResult is Located or .Failed(code Count32)
#unrestricted
LocatedOrReport is Located or .Report(first Wide, second Wide)
#unrestricted
SmallOrData is Small or .Data(value Short)
";

pub const SPECS: &[Spec] = &[
    Spec {
        label: "no_data",
        ty: "Failure",
        expect: Expect::Smaller { factor: 8 },
        why: "members carry nothing: a 1-byte tag instead of 8",
    },
    Spec {
        label: "discriminants",
        ty: "Exit",
        expect: Expect::Smaller { factor: 4 },
        why: "values 0 to 300 are stored in 2 bytes",
    },
    Spec {
        label: "u8_full",
        ty: "ByteResult",
        expect: Expect::Smaller { factor: 8 },
        why: "u8 payload, no spare value: 1-byte tag + 1 byte",
    },
    Spec {
        label: "u8_niche",
        ty: "MaybeSmall",
        expect: Expect::Smaller { factor: 16 },
        why: "0..200 leaves 55 spare values: no tag at all",
    },
    Spec {
        label: "u8_niche_too_small",
        ty: "AlmostResult",
        expect: Expect::Smaller { factor: 8 },
        why: "0..254 spares 1 value but 2 are needed: falls back to a tag",
    },
    Spec {
        label: "u32_full",
        ty: "Count32Result",
        expect: Expect::Smaller { factor: 2 },
        why: "u32 payload: tag + 3 padding + 4",
    },
    Spec {
        label: "u32_niche",
        ty: "MaybeIndex",
        expect: Expect::Smaller { factor: 4 },
        why: "0..4e9 leaves ~295M spare values: no tag",
    },
    Spec {
        label: "small_record",
        ty: "PacketOrEmpty",
        expect: Expect::Smaller { factor: 2 },
        why: "a 4-byte record aligned to 2: tag + 1 padding + 4",
    },
    Spec {
        label: "u64_full",
        ty: "WideResult",
        expect: Expect::Unchanged,
        why: "an 8-aligned payload pads any tag out to 8",
    },
    Spec {
        label: "u64_record",
        ty: "MixedOrEmpty",
        expect: Expect::Unchanged,
        why: "a 16-byte, 8-aligned record: the tag still costs 8",
    },
    Spec {
        label: "two_u64",
        ty: "Detailed",
        expect: Expect::Unchanged,
        why: "16 bytes of 8-aligned data: the tag still costs 8",
    },
    Spec {
        label: "nested_niche",
        ty: "MaybeMaybe",
        expect: Expect::Exactly(1),
        why: "a union with a niche inside a case: its 54 unused values are spare",
    },
    Spec {
        label: "nested_tag",
        ty: "ByteResultOrNothing",
        expect: Expect::Exactly(2),
        why: "a tagged union inside a case: its tag's 253 unused values are spare",
    },
    Spec {
        label: "union_field",
        ty: "StatusOrEmpty",
        expect: Expect::Exactly(4),
        why: "a record field that is a union: its tag's unused values are spare",
    },
    Spec {
        label: "beside_niche",
        ty: "LocatedResult",
        expect: Expect::Exactly(16),
        why: "the 4-byte failure fits beside the niche in Index, inside the 16-byte record",
    },
    Spec {
        label: "beside_niche_too_big",
        ty: "LocatedOrReport",
        expect: Expect::Exactly(24),
        why: "the 16-byte report cannot avoid the niche: keeps a tag",
    },
    Spec {
        label: "niche_tie",
        ty: "SmallOrData",
        expect: Expect::Exactly(4),
        why: "data beside the niche ends at 4, as it does after a tag: the tag decodes faster",
    },
];

/// How one rule places a sum's values in bytes.
#[derive(Debug, Clone)]
pub struct Encoding {
    pub size: u64,
    pub alignment: u64,
    pub kind: Kind,
    /// Per member: where its data starts and how many bytes it has.
    pub members: Vec<(u64, u64)>,
}

#[derive(Debug, Clone)]
pub enum Kind {
    Alone,
    /// An 8-byte tag holding each member's 64-bit hash.
    Hash {
        tags: Vec<u64>,
    },
    /// A tag of `bytes` bytes holding the member's place.
    Index {
        bytes: u64,
    },
    /// A tag of `bytes` bytes holding each member's (signed) value.
    Values {
        bytes: u64,
        values: Vec<i64>,
    },
    /// The number at `offset` holds `lower..=upper` for `member`; the others follow `upper`.
    Niche {
        member: usize,
        offset: u64,
        bytes: u64,
        lower: u64,
        upper: u64,
    },
}

pub struct Case {
    pub spec: &'static Spec,
    pub baseline: Encoding,
    pub current: Encoding,
}

/// The type `ty` names in the checked `file`, found through a function that returns it.
fn named(file: &typecheck::CheckedSourceFile, function: &str) -> SourceType {
    file.functions
        .iter()
        .find(|candidate| candidate.name == function)
        .unwrap_or_else(|| panic!("no function {function}"))
        .result
}

/// Check [`SOURCE`] and lay out every case by both rules.
pub fn load() -> Vec<Case> {
    let mut source = SOURCE.to_owned();
    for (index, spec) in SPECS.iter().enumerate() {
        source.push_str(&format!(
            "probe_{index}(value {ty}) {ty}: return value\n",
            ty = spec.ty
        ));
    }
    let parsed = parser::parse_strict(&source).expect("corpus parses");
    let file = check_file(&parsed, Limits::default()).expect("corpus checks");
    SPECS
        .iter()
        .enumerate()
        .map(|(index, spec)| {
            let ty = named(&file, &format!("probe_{index}"));
            let layout = sum_layout_in_file(&file, ty)
                .unwrap_or_else(|| panic!("{} has no layout", spec.ty));
            Case {
                spec,
                baseline: Encoding::hash_baseline(&layout),
                current: Encoding::current(&layout),
            }
        })
        .collect()
}

/// A well-mixed 64-bit number from `state`.
pub fn splitmix(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// Zero bytes after the last value, so a data word near the end is still a whole 8-byte load.
pub const PAD: usize = 8;

/// `W` little-endian bytes at `at`, as compiled code with a known width loads them: one load,
/// without the bounds check a slice index adds. That check costs more for a 4-byte load than for
/// a 1-byte one, which once made a 4-byte niche look slower than a 1-byte tag. Every read stays
/// inside the array (`PAD` covers a data word near the end), checked in debug builds, which
/// the footprint tests run.
#[inline(always)]
#[allow(unsafe_code)]
fn load_le<const W: usize>(bytes: &[u8], at: usize) -> u64 {
    debug_assert!(at + W <= bytes.len());
    let mut word = [0u8; 8];
    // SAFETY: `at + W` is within `bytes`, as asserted in debug builds.
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr().add(at), word.as_mut_ptr(), W) };
    u64::from_le_bytes(word)
}

#[inline(always)]
fn load8(bytes: &[u8], at: usize) -> u64 {
    load_le::<8>(bytes, at)
}

fn write(bytes: &mut [u8], at: usize, width: u64, value: u64) {
    let width = width.min(8) as usize;
    bytes[at..at + width].copy_from_slice(&value.to_le_bytes()[..width]);
}

/// The bytes of a member's data that a scan reads: at most one machine word.
fn word(size: u64) -> u64 {
    match size {
        0 => 0,
        1 | 2 | 4 => size,
        3 => 2,
        5..=7 => 4,
        _ => 8,
    }
}

impl Encoding {
    fn hash_baseline(layout: &SumMemoryLayout) -> Self {
        let largest = layout.members.iter().map(|m| m.size).max().unwrap_or(0);
        let strictest = layout
            .members
            .iter()
            .map(|m| m.alignment)
            .max()
            .unwrap_or(1);
        let offset = 8u64.next_multiple_of(strictest);
        let alignment = strictest.max(8);
        let mut state = 0x5eed;
        Encoding {
            size: (offset + largest).next_multiple_of(alignment),
            alignment,
            kind: Kind::Hash {
                tags: layout
                    .members
                    .iter()
                    .map(|_| splitmix(&mut state))
                    .collect(),
            },
            members: layout.members.iter().map(|m| (offset, m.size)).collect(),
        }
    }

    fn current(layout: &SumMemoryLayout) -> Self {
        let kind = match &layout.encoding {
            SumEncoding::Alone => Kind::Alone,
            SumEncoding::Tagged {
                bytes,
                values: false,
            } => Kind::Index { bytes: *bytes },
            SumEncoding::Tagged {
                bytes,
                values: true,
            } => Kind::Values {
                bytes: *bytes,
                // The corpus gives its values in order: 0, 1, 300.
                values: vec![0, 1, 300],
            },
            SumEncoding::Niche {
                member,
                offset,
                bytes,
                above,
                below,
            } => {
                let others = layout.members.len() as u64 - 1;
                assert!(
                    *bytes < 8 && others <= above.count(),
                    "the benchmark encodes the other members only above the carrier's values"
                );
                // The carrier holds what lies between the two runs.
                let (lower, upper) = (
                    (below.last + I256::ONE)
                        .to_u64()
                        .expect("non-negative niche"),
                    (above.first - I256::ONE)
                        .to_u64()
                        .expect("niche fits a word"),
                );
                Kind::Niche {
                    member: *member,
                    offset: *offset,
                    bytes: *bytes,
                    lower,
                    upper,
                }
            }
        };
        Encoding {
            size: layout.size,
            alignment: layout.alignment,
            kind,
            members: layout.members.iter().map(|m| (m.offset, m.size)).collect(),
        }
    }

    /// `count` values, drawn from `seed` the same way under every rule: (member, data word).
    pub fn draw(&self, current: &Encoding, count: usize, seed: u64) -> Vec<(usize, u64)> {
        let mut state = seed;
        (0..count)
            .map(|_| {
                let member = (splitmix(&mut state) % current.members.len() as u64) as usize;
                let width = word(current.members[member].1);
                let mut data = if width == 8 {
                    splitmix(&mut state)
                } else {
                    splitmix(&mut state) & ((1u64 << (8 * width)) - 1)
                };
                if let Kind::Niche {
                    member: carrier,
                    offset,
                    bytes,
                    lower,
                    upper,
                } = current.kind
                    && carrier == member
                    && let Some(shift) = current.niche_in_word(offset, bytes)
                {
                    let mask = ((1u64 << (8 * bytes)) - 1) << shift;
                    let held = lower + ((data & mask) >> shift) % (upper - lower + 1);
                    data = (data & !mask) | (held << shift);
                }
                (member, data)
            })
            .collect()
    }

    /// The bytes of `values` laid out by this rule, one value every `size` bytes, then
    /// [`PAD`] zero bytes so any data word can be read as a whole 8-byte load.
    pub fn encode(&self, values: &[(usize, u64)]) -> Vec<u8> {
        let stride = self.size as usize;
        let mut bytes = vec![0u8; stride * values.len() + PAD];
        for (index, &(member, data)) in values.iter().enumerate() {
            let base = index * stride;
            match &self.kind {
                Kind::Alone => {}
                Kind::Hash { tags } => write(&mut bytes, base, 8, tags[member]),
                Kind::Index { bytes: width } => write(&mut bytes, base, *width, member as u64),
                Kind::Values {
                    bytes: width,
                    values,
                } => write(&mut bytes, base, *width, values[member] as u64),
                Kind::Niche { .. } => {}
            }
            let (offset, size) = self.members[member];
            if size > 0 {
                write(&mut bytes, base + offset as usize, word(size), data);
            }
            // After the data: another member's data never covers the niche, and the carrier's
            // already holds a value in range when its data word covers it.
            if let Kind::Niche {
                member: carrier,
                offset,
                bytes: width,
                lower,
                upper,
            } = self.kind
            {
                let at = base + offset as usize;
                if member != carrier {
                    let rank = if member < carrier { member } else { member - 1 };
                    write(&mut bytes, at, width, upper + 1 + rank as u64);
                } else if self.niche_in_word(offset, width).is_none() {
                    write(&mut bytes, at, width, lower);
                }
            }
        }
        bytes
    }

    /// The bit shift of a niche at `offset` within its carrier's data word, or `None` when the
    /// data word does not reach it.
    fn niche_in_word(&self, offset: u64, bytes: u64) -> Option<u64> {
        let Kind::Niche { member, .. } = self.kind else {
            return None;
        };
        let (start, size) = self.members[member];
        let within = offset.checked_sub(start)?;
        (within + bytes <= word(size)).then_some(8 * within)
    }

    fn count_of(&self, bytes: &[u8]) -> usize {
        (bytes.len() - PAD)
            .checked_div(self.size as usize)
            .unwrap_or(0)
    }

    /// Per member: where its data word starts and the mask that keeps only its bytes.
    fn data_words(&self) -> Vec<(usize, u64)> {
        self.members
            .iter()
            .map(|&(offset, size)| {
                let width = word(size);
                let mask = if width >= 8 {
                    u64::MAX
                } else {
                    (1u64 << (8 * width)) - 1
                };
                (offset as usize, mask)
            })
            .collect()
    }

    /// Run `op` with this rule's decoder, its tag (or niche) width fixed at compile time as
    /// compiled code would have it.
    fn dispatch<O: Op>(&self, op: &O, bytes: &[u8]) -> u64 {
        let ctx = Ctx {
            bytes,
            stride: self.size as usize,
            count: self.count_of(bytes),
            words: self.data_words(),
        };
        match &self.kind {
            Kind::Alone => op.run(&ctx, &Alone),
            Kind::Hash { tags } => op.run(&ctx, &Hash { tags: tags.clone() }),
            Kind::Index { bytes: width } => match width {
                1 => op.run(&ctx, &Index::<1>),
                2 => op.run(&ctx, &Index::<2>),
                4 => op.run(&ctx, &Index::<4>),
                _ => op.run(&ctx, &Index::<8>),
            },
            Kind::Values {
                bytes: width,
                values,
            } => {
                let values: Vec<u64> = values.iter().map(|v| *v as u64).collect();
                match width {
                    1 => op.run(&ctx, &Values::<1> { values }),
                    2 => op.run(&ctx, &Values::<2> { values }),
                    4 => op.run(&ctx, &Values::<4> { values }),
                    _ => op.run(&ctx, &Values::<8> { values }),
                }
            }
            Kind::Niche {
                member,
                offset,
                bytes: width,
                lower,
                upper,
            } => {
                let (carrier, offset, lower, upper) = (*member, *offset as usize, *lower, *upper);
                match width {
                    1 => op.run(
                        &ctx,
                        &Niche::<1> {
                            carrier,
                            offset,
                            lower,
                            upper,
                        },
                    ),
                    2 => op.run(
                        &ctx,
                        &Niche::<2> {
                            carrier,
                            offset,
                            lower,
                            upper,
                        },
                    ),
                    4 => op.run(
                        &ctx,
                        &Niche::<4> {
                            carrier,
                            offset,
                            lower,
                            upper,
                        },
                    ),
                    _ => op.run(
                        &ctx,
                        &Niche::<8> {
                            carrier,
                            offset,
                            lower,
                            upper,
                        },
                    ),
                }
            }
        }
    }

    /// `match`: decode every value in order as a `when` would (find the member, read its data)
    /// and fold them into a checksum of the member's place plus its data word. Equal under every
    /// rule for the same drawn values.
    pub fn scan(&self, bytes: &[u8]) -> u64 {
        self.dispatch(&Match, bytes)
    }

    /// `count`: how many values are member 0 (`is .Overflow`), reading only what tells members
    /// apart.
    pub fn count_first(&self, bytes: &[u8]) -> u64 {
        self.dispatch(&CountFirst, bytes)
    }

    /// `lookup`: [`Self::scan`], visiting values in the order `indices` gives (random), so each
    /// value read may miss the cache.
    pub fn lookup(&self, bytes: &[u8], indices: &[u32]) -> u64 {
        self.dispatch(&Lookup { indices }, bytes)
    }

    /// A short name for reports: `tag8+hash`, `tag1`, `niche`, ...
    pub fn describe(&self) -> String {
        match &self.kind {
            Kind::Alone => "alone".to_owned(),
            Kind::Hash { .. } => "tag8 hash".to_owned(),
            Kind::Index { bytes } => format!("tag{bytes} index"),
            Kind::Values { bytes, .. } => format!("tag{bytes} values"),
            Kind::Niche { .. } => "niche".to_owned(),
        }
    }
}

/// Indices into `count` values, in random order, the same for every rule.
pub fn shuffled(count: usize, seed: u64) -> Vec<u32> {
    let mut state = seed;
    (0..count)
        .map(|_| (splitmix(&mut state) % count as u64) as u32)
        .collect()
}

/// What every operation needs of an encoded array.
struct Ctx<'a> {
    bytes: &'a [u8],
    stride: usize,
    count: usize,
    words: Vec<(usize, u64)>,
}

impl Ctx<'_> {
    /// The data word of `member` in the value at `base`: one 8-byte load and a mask, whatever
    /// the member, so no rule pays for branching on data widths.
    #[inline(always)]
    fn data(&self, base: usize, member: usize) -> u64 {
        let (offset, mask) = self.words[member];
        load8(self.bytes, base + offset) & mask
    }
}

/// Which member the value at `base` is. Every decoder selects without branching, so members in
/// random order cost no mispredictions under any rule, and rules differ only by the bytes they
/// read and the arithmetic they do.
trait Decode {
    fn member(&self, bytes: &[u8], base: usize) -> usize;

    /// Whether the value at `base` is member 0, tested as compiled `is` would: one compare,
    /// without finding which member it is otherwise.
    #[inline(always)]
    fn is_first(&self, bytes: &[u8], base: usize) -> bool {
        self.member(bytes, base) == 0
    }
}

struct Alone;
impl Decode for Alone {
    #[inline(always)]
    fn member(&self, _: &[u8], _: usize) -> usize {
        0
    }
}

/// Compare the 8-byte tag against every member's hash.
struct Hash {
    tags: Vec<u64>,
}
impl Decode for Hash {
    #[inline(always)]
    fn member(&self, bytes: &[u8], base: usize) -> usize {
        let tag = load8(bytes, base);
        let mut member = 0;
        for (place, wanted) in self.tags.iter().enumerate() {
            member |= place & 0usize.wrapping_sub(usize::from(tag == *wanted));
        }
        member
    }

    #[inline(always)]
    fn is_first(&self, bytes: &[u8], base: usize) -> bool {
        load8(bytes, base) == self.tags[0]
    }
}

/// The tag is the member's place.
struct Index<const W: usize>;
impl<const W: usize> Decode for Index<W> {
    #[inline(always)]
    fn member(&self, bytes: &[u8], base: usize) -> usize {
        load_le::<W>(bytes, base) as usize
    }
}

/// Compare the tag against every member's value.
struct Values<const W: usize> {
    values: Vec<u64>,
}
impl<const W: usize> Decode for Values<W> {
    #[inline(always)]
    fn member(&self, bytes: &[u8], base: usize) -> usize {
        let value = load_le::<W>(bytes, base);
        let mut member = 0;
        for (place, wanted) in self.values.iter().enumerate() {
            member |= place & 0usize.wrapping_sub(usize::from(value == *wanted));
        }
        member
    }

    #[inline(always)]
    fn is_first(&self, bytes: &[u8], base: usize) -> bool {
        load_le::<W>(bytes, base) == self.values[0]
    }
}

/// In range: the carrier. Above: the others, in order.
struct Niche<const W: usize> {
    carrier: usize,
    offset: usize,
    lower: u64,
    upper: u64,
}
impl<const W: usize> Decode for Niche<W> {
    #[inline(always)]
    fn member(&self, bytes: &[u8], base: usize) -> usize {
        let value = load_le::<W>(bytes, base + self.offset);
        let inside = value.wrapping_sub(self.lower) <= self.upper - self.lower;
        let rank = value.wrapping_sub(self.upper + 1) as usize;
        let other = rank.wrapping_add(usize::from(rank >= self.carrier));
        if inside { self.carrier } else { other }
    }

    #[inline(always)]
    fn is_first(&self, bytes: &[u8], base: usize) -> bool {
        let value = load_le::<W>(bytes, base + self.offset);
        if self.carrier == 0 {
            value.wrapping_sub(self.lower) <= self.upper - self.lower
        } else {
            value == self.upper + 1
        }
    }
}

/// One operation over an encoded array, compiled once per decoder.
trait Op {
    fn run<D: Decode>(&self, ctx: &Ctx<'_>, decode: &D) -> u64;
}

struct Match;
impl Op for Match {
    fn run<D: Decode>(&self, ctx: &Ctx<'_>, decode: &D) -> u64 {
        let mut sum = 0u64;
        for index in 0..ctx.count {
            let base = index * ctx.stride;
            let member = decode.member(ctx.bytes, base);
            sum = sum
                .wrapping_add(member as u64)
                .wrapping_add(ctx.data(base, member));
        }
        sum
    }
}

struct CountFirst;
impl Op for CountFirst {
    fn run<D: Decode>(&self, ctx: &Ctx<'_>, decode: &D) -> u64 {
        let mut found = 0u64;
        for index in 0..ctx.count {
            found += u64::from(decode.is_first(ctx.bytes, index * ctx.stride));
        }
        found
    }
}

struct Lookup<'a> {
    indices: &'a [u32],
}
impl Op for Lookup<'_> {
    fn run<D: Decode>(&self, ctx: &Ctx<'_>, decode: &D) -> u64 {
        let mut sum = 0u64;
        for &index in self.indices {
            let base = index as usize * ctx.stride;
            let member = decode.member(ctx.bytes, base);
            sum = sum
                .wrapping_add(member as u64)
                .wrapping_add(ctx.data(base, member));
        }
        sum
    }
}
