//! Helpers the tests of this crate share.

#![allow(dead_code)]
use flask::SecurityPolicy;

pub fn policy() -> SecurityPolicy {
    SecurityPolicy {
        now: 300_000,
        metadata_expires_at: 400_000,
        cooldown_seconds: 259_200,
    }
}
