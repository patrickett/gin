use derive_more::Display;
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DependencyKind {
    Version { version: String },
    Path { path: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dependency {
    pub kind: DependencyKind,
}

impl Dependency {
    pub fn new(kind: DependencyKind) -> Self {
        Self { kind }
    }

    pub fn minimum(alias: &str, requirement: &crate::MinimumRequirement) -> Self {
        Self::new(DependencyKind::Version {
            version: requirement.manifest_value(alias),
        })
    }
}

#[derive(Debug, Clone, Display, PartialEq, Eq)]
#[display("{_0}")]
pub struct Author(pub String);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlaskConfig {
    pub name: String,
    pub description: Option<String>,
    pub version: String,
    pub(crate) keywords: Option<Vec<String>>,
    pub(crate) authors: Vec<Author>,
    pub(crate) repository: Option<String>,
    pub(crate) license: Option<Vec<String>>,
    pub(crate) bugs: Option<String>,
    pub(crate) funding: Option<Vec<String>>,
    /// `"library"` or full target triple (`arch-vendor-os`).
    pub target: Option<String>,
    pub(crate) dependencies: HashMap<String, Dependency>,
}

impl FlaskConfig {
    pub fn new(name: String, version: String) -> Self {
        Self {
            name,
            description: None,
            version,
            keywords: None,
            authors: vec![],
            repository: None,
            license: None,
            bugs: None,
            funding: None,
            target: None,
            dependencies: HashMap::new(),
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn version(&self) -> &str {
        &self.version
    }

    pub fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }

    pub fn authors(&self) -> &[Author] {
        &self.authors
    }

    pub fn target(&self) -> Option<&str> {
        self.target.as_deref()
    }

    /// The target the package is compiled for when no option names one: its `target:` when that
    /// names a machine, else the host. `library` and no key both mean the host.
    pub fn default_target(&self) -> crate::Triple {
        self.target()
            .filter(|target| *target != "library")
            .and_then(|target| crate::parse_target(target).ok())
            .unwrap_or_else(crate::Triple::host)
    }

    pub fn dependencies(&self) -> &HashMap<String, Dependency> {
        &self.dependencies
    }

    /// Find the package configuration and its root directory by walking up from `dir`.
    /// Returns `Some((config, root_dir))` when a `mod.flask` is found.
    pub fn find_package_config(dir: &std::path::Path) -> Option<(FlaskConfig, std::path::PathBuf)> {
        Self::discover(dir).ok().flatten()
    }

    pub fn discover(
        from: &std::path::Path,
    ) -> Result<Option<(FlaskConfig, std::path::PathBuf)>, String> {
        let Some(root) = Self::package_root(from) else {
            return Ok(None);
        };
        let path = Self::manifest_path(&root);
        std::fs::read_to_string(&path)
            .map_err(|error| error.to_string())
            .and_then(|raw| Self::parse_manifest(&raw).map_err(|error| error.to_string()))
            .map(|config| Some((config, root)))
            .map_err(|error| format!("{}: {error}", path.display()))
    }

    /// The nearest directory at or above `from` that has a manifest, whether or not it parses.
    pub fn package_root(from: &std::path::Path) -> Option<std::path::PathBuf> {
        from.ancestors()
            .find(|root| Self::manifest_path(root).is_file())
            .map(std::path::Path::to_path_buf)
    }

    pub fn registry_minimum_requirements(
        &self,
    ) -> Result<std::collections::BTreeMap<String, crate::MinimumRequirement>, crate::ResolutionError>
    {
        self.version_deps()
            .map(|(alias, version)| {
                crate::MinimumRequirement::parse(alias, version)
                    .map(|requirement| (alias.clone(), requirement))
            })
            .collect()
    }

    pub fn with_minimum_requirement(
        &self,
        alias: &str,
        requirement: crate::MinimumRequirement,
    ) -> Result<Self, crate::ResolutionError> {
        if !crate::valid_package_name(alias) {
            return Err(crate::ResolutionError(
                "minimum dependencies require mod.flask and a valid alias".into(),
            ));
        }
        requirement.validate()?;
        let mut next = self.clone();
        next.dependencies
            .insert(alias.to_owned(), Dependency::minimum(alias, &requirement));
        Ok(next)
    }

    pub fn with_minimum_floors(
        &self,
        resolution: &crate::PackageResolution,
    ) -> Result<Self, crate::ResolutionError> {
        let mut result = self.clone();
        let requirements = self.registry_minimum_requirements()?;
        for package in resolution.packages.values() {
            let alias = requirements
                .iter()
                .find(|(_, r)| r.name == package.name && r.version.major == package.version.major)
                .map(|(alias, _)| alias.clone())
                .unwrap_or_else(|| {
                    if result.dependencies.contains_key(&package.name) {
                        format!("{}_v{}", package.name, package.version.major)
                    } else {
                        package.name.clone()
                    }
                });
            if let Some(dependency) = result.dependencies.get(&alias) {
                let DependencyKind::Version { version } = &dependency.kind else {
                    return Err(crate::ResolutionError(format!(
                        "dependency alias collision: {alias}"
                    )));
                };
                let existing = crate::MinimumRequirement::parse(&alias, version)?;
                if existing.name != package.name || existing.version.major != package.version.major
                {
                    return Err(crate::ResolutionError(format!(
                        "dependency alias collision: {alias}"
                    )));
                }
            }
            let minimum = crate::MinimumRequirement {
                name: package.name.clone(),
                version: package.version.clone(),
            };
            result
                .dependencies
                .insert(alias.clone(), Dependency::minimum(&alias, &minimum));
        }
        Ok(result)
    }

    fn version_deps(&self) -> impl Iterator<Item = (&String, &String)> {
        self.dependencies
            .iter()
            .filter_map(|(alias, dependency)| match &dependency.kind {
                DependencyKind::Version { version } => Some((alias, version)),
                DependencyKind::Path { .. } => None,
            })
    }
}
