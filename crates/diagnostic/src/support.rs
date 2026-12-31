use crate::RelatedSpan;
use std::fmt::Display;

/// What a diagnostic gives its reader besides its claim.
///
/// The rule for every error: offer a fix, or back the claim with evidence. A message that only
/// says something is wrong leaves the reader to rediscover what the compiler already knew.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Support {
    /// What to change. It must compile when followed.
    Fix(String),
    Evidence(Evidence),
    /// Neither, which breaks the rule. For a message that comes from elsewhere without its
    /// reasons; `tools/ginc/tests/ui.rs` lists the errors that still end up here.
    Missing,
}

/// Why the claim is true, each shown at its own place in the report.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Evidence {
    /// What is true of the marked code itself: `found `)``.
    Here(String),
    /// Another place that makes it so: `declared here`, `moved here`.
    There(RelatedSpan),
    /// What the compiler had proved: `0 <= n <= 9`.
    Known(String),
}

impl Evidence {
    /// The facts the compiler had proved, `None` when there are none.
    pub fn known(facts: &[impl Display]) -> Option<Self> {
        let claims: Vec<String> = facts.iter().map(ToString::to_string).collect();
        (!claims.is_empty()).then(|| Self::Known(claims.join("; ")))
    }
}

/// A claim and what supports it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Explanation {
    pub message: String,
    pub support: Support,
    /// Evidence beyond `support`.
    pub evidence: Vec<Evidence>,
}

impl Explanation {
    /// `message` with a fix if there is one, and all the evidence for it.
    pub fn new(message: String, fix: Option<String>, mut evidence: Vec<Evidence>) -> Self {
        let support = match fix {
            Some(fix) => Support::Fix(fix),
            None if evidence.is_empty() => Support::Missing,
            None => Support::Evidence(evidence.remove(0)),
        };
        Self {
            message,
            support,
            evidence,
        }
    }
}
