//! The evaluator that runs recorded bodies with the full semantics of the language: lazy over
//! regions, generics as templates with a type environment, `while`, holes, effects forced then
//! refused, and every integer re-checked against the domain the checker recorded for it.
//!
//! It is the one evaluator: the checker's compile-time fold (`source_check::eval`) runs it over
//! a [`Resolved`] source, the interpreter over checked [`Modules`].

mod error;
mod handover;
mod interp;
mod source;
mod types;
mod value;

pub use error::Error;
pub use interp::{Interpreter, Limits, Outcome};
pub use source::{Info, Modules, Resolved, ResolvedAt, Source};
pub use types::RtType;
pub use value::{Tag, Value};
