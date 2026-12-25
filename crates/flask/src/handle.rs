use crate::FlaskConfig;
use std::{
    io::Write,
    ops::Deref,
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
};
use thiserror::Error;

#[derive(Debug, Error)]
#[non_exhaustive]
pub enum ConfigError {
    #[error("IO error: {0}")]
    Io(std::io::Error),
    #[error("Flask config not found in or above {searched_from}")]
    NotFound { searched_from: PathBuf },
}

#[derive(Debug, Clone)]
pub struct FlaskConfigHandle {
    inner: Arc<RwLock<FlaskConfigHandleInner>>,
}

#[derive(Debug)]
pub struct FlaskConfigHandleInner {
    pub config: FlaskConfig,
    pub source_dir: PathBuf,
}

#[derive(Debug)]
pub struct FlaskConfigReadGuard<'a> {
    guard: std::sync::RwLockReadGuard<'a, FlaskConfigHandleInner>,
}

impl Deref for FlaskConfigReadGuard<'_> {
    type Target = FlaskConfigHandleInner;

    fn deref(&self) -> &Self::Target {
        &self.guard
    }
}

impl FlaskConfigHandle {
    fn persist_update(&self, path: &Path, raw: &str, updated: &str) -> Result<(), ConfigError> {
        let next = FlaskConfig::parse_manifest(updated)
            .map_err(|e| ConfigError::Io(std::io::Error::other(e)))?;
        let mut tmp =
            tempfile::NamedTempFile::new_in(self.source_dir()).map_err(ConfigError::Io)?;
        tmp.write_all(updated.as_bytes()).map_err(ConfigError::Io)?;
        tmp.as_file()
            .set_permissions(
                std::fs::metadata(path)
                    .map_err(ConfigError::Io)?
                    .permissions(),
            )
            .map_err(ConfigError::Io)?;
        if std::fs::read_to_string(path).map_err(ConfigError::Io)? != raw {
            return Err(ConfigError::Io(std::io::Error::other(
                "manifest changed during operation",
            )));
        }
        tmp.persist(path).map_err(|e| ConfigError::Io(e.error))?;
        self.inner
            .write()
            .expect("FlaskConfig RwLock should not be poisoned")
            .config = next;
        Ok(())
    }

    /// Load config from a directory, searching upward for mod.flask.
    pub fn load(from_dir: &Path) -> Result<Self, ConfigError> {
        let (config, source_dir) = FlaskConfig::discover(from_dir)
            .map_err(|e| ConfigError::Io(std::io::Error::other(e)))?
            .ok_or_else(|| ConfigError::NotFound {
                searched_from: from_dir.to_path_buf(),
            })?;
        Ok(Self {
            inner: Arc::new(RwLock::new(FlaskConfigHandleInner { config, source_dir })),
        })
    }

    pub fn read(&self) -> FlaskConfigReadGuard<'_> {
        FlaskConfigReadGuard {
            guard: self
                .inner
                .read()
                .expect("FlaskConfig RwLock should not be poisoned"),
        }
    }

    pub fn source_dir(&self) -> PathBuf {
        self.inner
            .read()
            .expect("FlaskConfig RwLock should not be poisoned")
            .source_dir
            .clone()
    }

    fn read_unmodified_config(&self) -> Result<(PathBuf, String), ConfigError> {
        let path = FlaskConfig::manifest_path(&self.source_dir());
        let raw = std::fs::read_to_string(&path).map_err(ConfigError::Io)?;
        let current = FlaskConfig::parse_manifest(&raw)
            .map_err(|e| ConfigError::Io(std::io::Error::other(e)))?;
        if current != self.read().config {
            return Err(ConfigError::Io(std::io::Error::other(
                "manifest changed during operation",
            )));
        }
        Ok((path, raw))
    }

    pub fn update_minimums(
        &self,
        requirements: &std::collections::BTreeMap<String, crate::MinimumRequirement>,
    ) -> Result<(), ConfigError> {
        let (path, raw) = self.read_unmodified_config()?;
        let mut updated = raw.clone();
        for (alias, requirement) in requirements {
            requirement
                .validate()
                .map_err(|e| ConfigError::Io(std::io::Error::other(e)))?;
            updated = crate::manifest::set_entry(
                &updated,
                "#dependencies",
                alias,
                &requirement.manifest_value(alias),
            )
            .map_err(|e| ConfigError::Io(std::io::Error::other(e)))?;
        }
        self.persist_update(&path, &raw, &updated)
    }

    pub fn add_path(&self, alias: &str, dependency: &str) -> Result<(), ConfigError> {
        let (path, raw) = self.read_unmodified_config()?;
        let value = serde_json::to_string(dependency).expect("strings serialize");
        let updated = crate::manifest::set_entry(&raw, "#dependencies", alias, &value)
            .map_err(|e| ConfigError::Io(std::io::Error::other(e)))?;
        self.persist_update(&path, &raw, &updated)
    }
}
