//! Syntax trees built directly, for tests of what comes after the parser.
//!
//! ```
//! use ast_build::{function, name, ret, source, within};
//!
//! let double = function("double")
//!     .param("n", within(0, 9))
//!     .gives(within(0, 18))
//!     .body([ret(name("n") + "n")]);
//! let file = source().with(double);
//! assert_eq!(&*file.written().text, "double(n in 0 to 9) in 0 to 18:\n    return n + n\n");
//! assert!(!file.tree().is_written());
//! ```

mod declaration;
mod expression;
mod outline;
mod statement;
mod writer;

pub use declaration::{
    Declaration, Function, Marker, Promise, Record, Source, Union, constant, function, holds,
    leaves, numbers, record, source, union,
};
pub use expression::{
    E, Ty, binary, case, domain_of, given, group, int, name, pick, providing, tuple, unit, within,
};
pub use outline::outline;
pub use statement::{
    Arm, Choice, Loop, Pattern, S, Taken, assign, bind, bind_as, fix, for_each, for_range, on,
    otherwise, ret, ret_nothing, take, update, when, when_else, when_is, while_true,
};
use writer::Writer;
