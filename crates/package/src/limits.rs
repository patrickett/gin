//! The checker budgets, the same for every tool.

use typecheck::Limits;

/// Limits for one source text that lies in no package: ten times the checker's work default,
/// enough for a document of a few thousand declarations.
pub fn file_limits(target: String) -> Limits {
    Limits {
        work_max: Limits::default().work_max * 10,
        target,
        ..Limits::default()
    }
}

/// Limits for each module of a package. A library module is many declarations in one file, and
/// every import copies the whole function table of its dependency (a client of `core.io` and
/// `core.string` holds ~4400 entries), so a package gets more of both than a single text does.
pub fn package_limits(target: String) -> Limits {
    Limits {
        work_max: Limits::default().work_max * 160,
        definitions_max: 65536,
        ..file_limits(target)
    }
}
