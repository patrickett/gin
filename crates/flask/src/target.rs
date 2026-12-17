//! The `target:` a manifest names: `library`, or a full target triple.

pub use target_lexicon::Triple;
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("invalid target triple `{value}`: {reason}")]
pub struct TargetError {
    pub value: String,
    pub reason: String,
}

/// `raw` as a target triple: at least `arch-vendor-os`, each part one target-lexicon knows.
pub fn parse_target(raw: &str) -> Result<Triple, TargetError> {
    let raw = raw.trim();
    let refuse = |reason: String| TargetError {
        value: raw.to_string(),
        reason,
    };
    if raw.split('-').count() < 3 {
        return Err(refuse(
            "expected arch-vendor-os (at least three components)".into(),
        ));
    }
    raw.parse::<Triple>()
        .map_err(|error| refuse(error.to_string()))
}
