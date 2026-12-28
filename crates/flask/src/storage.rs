use std::io;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct GinHome(PathBuf);

impl GinHome {
    pub fn new(path: PathBuf) -> Self {
        Self(path)
    }

    pub fn discover() -> io::Result<Self> {
        let path = std::env::var_os("GIN_HOME")
            .map(PathBuf::from)
            .or_else(|| dirs::home_dir().map(|home| home.join(".gin")))
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "cannot locate Gin home"))?;
        if !path.is_absolute() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "GIN_HOME must be absolute",
            ));
        }
        Ok(Self(path))
    }

    pub fn root(&self) -> &Path {
        &self.0
    }

    pub fn dependency(&self, name: &str, version: &semver::Version) -> io::Result<PathBuf> {
        if !crate::valid_package_name(name) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid registry package name",
            ));
        }
        Ok(self.0.join("cache/deps").join(format!("{name}@{version}")))
    }
}
