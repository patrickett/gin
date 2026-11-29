//! What the compiler knows of a checked program beyond its types, and decides from it. The
//! backend acts on these answers and the tools (`ginlsp`, `ginterpreter`) show them, so what a
//! tool says is what the compiler does. Nothing here writes MLIR.
//!
//! * [`mono`]: generic functions made concrete, one instance per type arguments.
//! * [`registers`]: how each value travels in registers, a union's tag or niche among them.
//! * [`purity`]: what a function touches, whether it always returns, whether it may be copied
//!   into another module for inlining.
//! * [`branches`]: the two arms of a choice, and how likely its test is to hold.
//! * [`layouts`]: the register layouts of [`registers`], described for tools.

use typecheck::{CheckedSourceFile, CheckedSourceModule};

pub mod branches;
pub mod layouts;
pub mod mono;
pub mod purity;
pub mod registers;

/// One checked file, seen with the modules it calls into. Its methods are spread over the
/// modules above, by what they answer.
#[derive(Clone, Copy)]
pub struct Facts<'a> {
    pub file: &'a CheckedSourceFile,
    pub dependencies: &'a [&'a CheckedSourceModule],
    /// The file is a world (see [`mono`]), where the instances of every module are one set of ids.
    pub world: bool,
}

impl<'a> Facts<'a> {
    /// The module `dependency` of this one, seen as its own file.
    pub fn dependency(&self, dependency: u32) -> Option<Facts<'a>> {
        let module = self.dependencies.get(dependency as usize)?;
        Some(Facts {
            file: module.checked(),
            dependencies: &[],
            world: false,
        })
    }
}
