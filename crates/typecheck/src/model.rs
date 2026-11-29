//! Limits and target shared by the direct checker.

use target_lexicon::Triple;

/// The width of a machine register on `target`, in bits: the width of a pointer. `None` when the
/// triple does not say.
///
/// The compiler knows only primitive facts of the target: this and the triple, as `#target`
/// reports them. Anything else, such as the width of an index or the size of a type, is meant to
/// be worked out in Gin from them and from the declared ranges of types, so that it is written
/// once, in the language, not in the compiler.
pub fn register_bits(target: &Triple) -> Option<u32> {
    let width = target.pointer_width().ok()?;
    Some(u32::from(width.bits()))
}

/// The targets ginc builds for.
pub const SUPPORTED_TARGETS: [&str; 4] = [
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
    "aarch64-unknown-linux-gnu",
    "x86_64-unknown-linux-gnu",
];

/// Whether ginc builds for `target`: one of [`SUPPORTED_TARGETS`].
pub fn supported(target: &Triple) -> bool {
    SUPPORTED_TARGETS.contains(&target.to_string().as_str())
}

/// Explicit per-check resource limits, and the target a check answers `#target` for. Zero is
/// allowed for a limit and fails closed.
#[derive(Clone, Debug)]
pub struct Limits {
    /// Combined count of type declarations and value definitions.
    pub definitions_max: u32,
    pub parameters_max: u32,
    /// Dependency/expression visits, continuations, and proposition construction/copies per file.
    /// Also independently bounds input normalization visits/record-sized byte-work batches.
    /// Normalization storage bytes are bounded by this count times one declaration plus one pointer.
    pub work_max: u32,
    /// Ownership-flow visits, liveness sets, state snapshots, and joins per file.
    pub flow_work_max: u32,
    /// What `#target` reports. The host unless the caller says otherwise.
    pub target: Triple,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            definitions_max: 4096,
            parameters_max: 64,
            work_max: 100_000,
            flow_work_max: 1_000_000,
            target: Triple::host(),
        }
    }
}
