use std::collections::BTreeMap;

use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::ResolutionError;
use crate::resolution::valid_sha256;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Release {
    pub name: String,
    pub version: Version,
    pub archive_sha256: String,
    pub published_at: u64,
    pub dependencies: BTreeMap<String, VersionReq>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minimum_dependencies: Option<BTreeMap<String, crate::MinimumRequirement>>,
}

impl Release {
    pub fn key(&self) -> String {
        format!("{}@{}", self.name, self.version)
    }

    pub fn verify_archive(&self, bytes: &[u8]) -> Result<(), RegistryError> {
        if format!("{:x}", Sha256::digest(bytes)) == self.archive_sha256 {
            Ok(())
        } else {
            Err(RegistryError::Integrity(self.key()))
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "kebab-case", deny_unknown_fields)]
pub enum ReleaseStatus {
    Quarantined,
    Eligible,
    Blocked { reason: String },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecurityEvent {
    pub revision: u64,
    pub release: String,
    pub status: ReleaseStatus,
}

#[derive(Clone, Copy, Debug)]
pub struct SecurityPolicy {
    pub now: u64,
    pub metadata_expires_at: u64,
    pub cooldown_seconds: u64,
}

impl SecurityPolicy {
    pub(crate) fn ensure_fresh(&self) -> Result<(), RegistryError> {
        if self.now >= self.metadata_expires_at {
            return Err(RegistryError::Expired);
        }
        Ok(())
    }
}

#[derive(Debug, Error)]
pub enum RegistryError {
    #[error("release `{0}` is immutable")]
    Immutable(String),
    #[error("invalid release record `{0}`")]
    InvalidRelease(String),
    #[error("unknown release `{0}`")]
    Missing(String),
    #[error("release `{0}` is blocked, quarantined, or still in cooldown")]
    Ineligible(String),
    #[error("release `{release}` is blocked: {reason}")]
    Blocked { release: String, reason: String },
    #[error("registry security metadata has expired")]
    Expired,
    #[error("release `{0}` failed integrity verification")]
    Integrity(String),
    #[error("{0}")]
    Resolution(#[from] ResolutionError),
    #[error("dependency resolution exceeded its search limit")]
    SearchLimit,
}

#[derive(Default)]
/// Callers must authenticate imported metadata before populating this catalog.
/// Eligibility checks do not verify signatures or provide durable storage.
pub struct Registry {
    releases: BTreeMap<String, BTreeMap<Version, Release>>,
    status: BTreeMap<String, ReleaseStatus>,
    events: Vec<SecurityEvent>,
}

impl Registry {
    pub(crate) fn releases_for(&self, name: &str) -> impl DoubleEndedIterator<Item = &Release> {
        self.releases
            .get(name)
            .into_iter()
            .flat_map(|versions| versions.values())
    }
    pub(crate) fn releases(&self) -> impl Iterator<Item = &Release> {
        self.releases
            .values()
            .flat_map(|versions| versions.values())
    }

    pub(crate) fn replace_events(&mut self, events: Vec<SecurityEvent>) {
        self.events = events;
    }
    pub fn security_events(&self) -> &[SecurityEvent] {
        &self.events
    }

    pub fn insert(&mut self, release: Release) -> Result<(), RegistryError> {
        if let Some(requirements) = &release.minimum_dependencies {
            if !release.dependencies.is_empty()
                || release.version.major == 0
                || !release.version.pre.is_empty()
            {
                return Err(RegistryError::InvalidRelease(release.key()));
            }
            for (alias, requirement) in requirements {
                if !crate::valid_package_name(alias) {
                    return Err(RegistryError::InvalidRelease(release.key()));
                }
                requirement.validate()?;
            }
        }
        if !crate::valid_package_name(&release.name)
            || !valid_sha256(&release.archive_sha256)
            || !release.version.build.is_empty()
            || release
                .version
                .pre
                .as_str()
                .bytes()
                .any(|b| b.is_ascii_uppercase())
        {
            return Err(RegistryError::InvalidRelease(release.key()));
        }
        let versions = self.releases.entry(release.name.clone()).or_default();
        if versions.contains_key(&release.version) {
            return Err(RegistryError::Immutable(release.key()));
        }
        self.status
            .insert(release.key(), ReleaseStatus::Quarantined);
        self.events.push(SecurityEvent {
            revision: self.events.len() as u64 + 1,
            release: release.key(),
            status: ReleaseStatus::Quarantined,
        });
        versions.insert(release.version.clone(), release);
        Ok(())
    }

    pub fn set_status(
        &mut self,
        name: &str,
        version: &Version,
        status: ReleaseStatus,
    ) -> Result<(), RegistryError> {
        let key = self.release(name, version)?.key();
        self.events.push(SecurityEvent {
            revision: self.events.len() as u64 + 1,
            release: key.clone(),
            status: status.clone(),
        });
        self.status.insert(key, status);
        Ok(())
    }

    pub fn release(&self, name: &str, version: &Version) -> Result<&Release, RegistryError> {
        self.releases
            .get(name)
            .and_then(|versions| versions.get(version))
            .ok_or_else(|| RegistryError::Missing(format!("{name}@{version}")))
    }

    pub fn check(&self, release: &Release, policy: SecurityPolicy) -> Result<(), RegistryError> {
        policy.ensure_fresh()?;
        if self.release(&release.name, &release.version)? != release {
            return Err(RegistryError::Integrity(release.key()));
        }
        if let Some(ReleaseStatus::Blocked { reason }) = self.status.get(&release.key()) {
            return Err(RegistryError::Blocked {
                release: release.key(),
                reason: reason.clone(),
            });
        }
        if self.status.get(&release.key()) != Some(&ReleaseStatus::Eligible)
            || policy
                .now
                .checked_sub(release.published_at)
                .is_none_or(|age| age < policy.cooldown_seconds)
        {
            return Err(RegistryError::Ineligible(release.key()));
        }
        Ok(())
    }
}
