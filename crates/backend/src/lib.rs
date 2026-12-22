//! Native backend for the new stack: MLIR context, MLIR text to object, and linking.
//! Independent of the legacy `codegen` crate.
//!
//! TODO(stretch): replace LLVM with code generation written in Gin. Machine descriptions
//! (`core.os.arm64`, `os.x86_64`) become values a program hands its code generator, so the target is
//! chosen by which root module is built. That removes `#target`, ginc's `--target` and every
//! triple this crate passes to `opt`, `llc` and `ld`.

mod batch;
mod emit;
mod process;
mod stack;

pub use emit::{NativeCompiler, Profile};
