//! Limits shared by the direct checker.

/// Explicit per-check resource limits, and the target a check answers `#target` with. Zero is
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
    /// What `#target` reports: the triple the program is compiled for, as the text whoever
    /// compiles it names. The checker knows nothing of what it means.
    pub target: String,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            definitions_max: 4096,
            parameters_max: 64,
            work_max: 100_000,
            flow_work_max: 1_000_000,
            target: String::new(),
        }
    }
}
