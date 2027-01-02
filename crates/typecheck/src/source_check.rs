//! Direct, fail-closed source checker. No legacy AST or declaration interpretation is used.
use ast::*;
use diagnostic::code::SourceCheckCode;
use i256::I256;
use std::borrow::Cow;
use std::collections::BTreeSet;
use std::rc::Rc;

mod aggregates;
mod aliases;
mod array_repeat;
mod arrays;
mod artifact;
mod assign;
mod body;
mod borrowing_results;
mod borrowing_types;
mod calls;
mod case_guards;
mod chains;
mod claim_arithmetic;
mod code;
mod constants;
mod contracts;
mod declarations;
mod diagnostics;
mod display;
mod drain_loops;
mod element_loans;
mod element_writes;
mod eval;
mod explain;
mod extents;
mod forwarding;
mod function_values;
mod guards;
mod holding;
mod homes;
mod imported_traits;
mod imports;
mod inference;
mod instances;
mod integer_ops;
mod integers;
mod joins;
mod labeled_arrays;
pub mod layout_queries;
mod linear;
mod liveness;
mod loans;
mod loops;
mod modular;
mod module_imports;
mod modules;
mod numbers;
mod obligation;
mod open_numbers;
pub mod origins;
mod owned_memory;
mod places;
mod postconditions;
mod provisions;
mod range_bounds;
mod raw_pointers;
mod reconstruction;
pub mod regions;
mod returns;
mod rows;
mod scalars;
mod schema_annotations;
mod schema_validation;
mod sequences;
mod skipped_arms;
mod state;
mod summaries;
mod sums;
pub use display::show_type;
pub use sums::{NUMBER_CASE, NUMBER_SUFFIX};
mod symbols;
mod syntax_nodes;
#[cfg(test)]
mod tests;
mod trait_results;
mod variant_conditionals;
mod visibility;

use explain::Flaw;
use places::Place;
use raw_pointers::is_unchecked;
use state::{ModuleState, ProofState, ReplayState};
use trait_results::TraitResult;

pub use artifact::{
    ArtifactError, ArtifactIdentity, ArtifactReader, Classification, Compatibility, ItemChange,
    artifact_tag_name, classify_artifacts, classify_targets, dump_artifact, write_artifact,
};
pub use body::{
    CheckedArithmetic, CheckedSourceBody, CheckedSourceBodyExpr, CheckedSourceBodyKind,
    CheckedSourceCallee, CheckedSourceLoopCarry, CheckedSourceMatchArm, FOLD_FUEL, InfixOperator,
    MatchRegion, SelectRegion, constant_numbers,
};
pub use diagnostics::{
    SourceCheckFailure, SourceCheckNote, SourceCheckNoteKind, SourceFact, check_file_diagnostic,
};
pub use eval::{
    BodyResolver, Evaluated, Exact, FOLD_DEPTH, apply, compare, evaluate_body, evaluate_value,
    evaluate_value_with, exact_binary, interval, wrap_into,
};
pub use modules::{
    CheckedSourceModule, check_module, check_module_diagnostic, check_module_files,
    check_module_files_diagnostic,
};
pub use rows::flat_element;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceCheckError {
    Budget,
    Malformed,
    Unsupported,
    Duplicate,
    UnknownName,
    MissingBody,
    Type,
    Unproved,
    Overflow,
    UseAfterMove,
    Unconsumed,
    Privacy,
    /// `#wrap` marks something that is not a named integer domain.
    WrapTarget,
    /// `#unrestricted` marks something that is not a non-generic domain or record.
    UnrestrictedTarget,
    /// An `#unrestricted` record has a field that is not itself unrestricted.
    UnrestrictedField,
    /// A parameterised `has` member must be a method with `self` as its first parameter.
    MethodReceiver,
    /// A linear domain has no method that takes `self` and ends it.
    MissingTerminal,
    /// A linear type was passed to an `#unrestricted` generic type, which may only hold
    /// unrestricted things.
    UnrestrictedArgument,
    /// `#infix` names an unsupported operator or sits on a method that is not
    /// `name(self, rhs ...)`.
    InfixOperator,
    /// A `ref` or `mut` borrow was moved, ended, or returned, which only its owner may do.
    MoveOutOfBorrow,
    /// An `end` input was returned or otherwise escaped its ending boundary.
    EndEscape,
    /// Borrows or moves of one value conflict within a call, or shared access was
    /// lent exclusively.
    BorrowConflict,
    /// A `::` assignment names a place that is not a mutable binding: a `ref` borrow, an
    /// owned parameter, or a `:=` local.
    Immutable,
    /// A `::` assignment would replace a linear value, silently dropping it.
    OverwriteLinear,
    /// A borrow outlives its source: a view of a local is returned, or stored in a place that
    /// outlives it.
    BorrowEscape,
    /// An unchecked operation (viewing an address as an array, moving a linear value in or out
    /// of such a view) is in a function that is not marked `#unchecked`.
    MissingAcceptance,
    /// A function's callee outcomes multiply past `sums::WORLDS_MAX` combinations.
    WorldLimit,
}

impl SourceCheckError {
    /// The code of an error of this kind that says nothing more exact.
    pub fn code(self) -> SourceCheckCode {
        match self {
            Self::Budget => SourceCheckCode::CheckerBudgetSpent,
            Self::Malformed => SourceCheckCode::MalformedCode,
            Self::Unsupported => SourceCheckCode::NotSupported,
            Self::Duplicate => SourceCheckCode::DeclaredTwice,
            Self::UnknownName => SourceCheckCode::UnknownName,
            Self::MissingBody => SourceCheckCode::MissingBody,
            Self::Type => SourceCheckCode::TypeMismatch,
            Self::Unproved => SourceCheckCode::ClaimNotShown,
            Self::Overflow => SourceCheckCode::NumberTooLarge,
            Self::UseAfterMove => SourceCheckCode::UseAfterMove,
            Self::Unconsumed => SourceCheckCode::Unconsumed,
            Self::Privacy => SourceCheckCode::PrivateName,
            Self::WrapTarget | Self::UnrestrictedTarget => SourceCheckCode::MisplacedAttribute,
            Self::UnrestrictedField => SourceCheckCode::LinearField,
            Self::MethodReceiver => SourceCheckCode::MissingSelf,
            Self::MissingTerminal => SourceCheckCode::NoWayToEnd,
            Self::UnrestrictedArgument => SourceCheckCode::LinearTypeArgument,
            Self::InfixOperator => SourceCheckCode::InvalidOperatorMethod,
            Self::MoveOutOfBorrow => SourceCheckCode::MoveOutOfBorrow,
            Self::EndEscape => SourceCheckCode::EndEscape,
            Self::BorrowConflict => SourceCheckCode::BorrowConflict,
            Self::Immutable => SourceCheckCode::NotMutable,
            Self::OverwriteLinear => SourceCheckCode::OverwriteLinear,
            Self::BorrowEscape => SourceCheckCode::BorrowEscape,
            Self::MissingAcceptance => SourceCheckCode::NeedsUnchecked,
            Self::WorldLimit => SourceCheckCode::TooManyOutcomes,
        }
    }

    /// Whether what is known about the numbers in scope can explain it.
    pub fn is_about_numbers(self) -> bool {
        matches!(self, Self::Type | Self::Unproved | Self::Overflow)
    }
}

impl Capability {
    pub(super) fn from_marker(unrestricted: bool) -> Self {
        if unrestricted {
            Self::Unrestricted
        } else {
            Self::Linear
        }
    }
}

impl AggregateKind {
    pub(super) fn of(declaration: &TypeDeclaration) -> Self {
        match declaration.body.value {
            TypeBody::Domain(_) => Self::Domain,
            TypeBody::Is(_) => Self::Sum,
            TypeBody::Has(_) => Self::Record,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedSourceFile {
    /// Index into `functions` of the `#entry` function, when one is declared.
    pub entry: Option<u32>,
    pub functions: Vec<CheckedSourceFunction>,
    /// Executable bodies parallel to `functions`; `None` when a function uses a construct
    /// that is not recorded yet, so consumers fail closed instead of guessing.
    pub bodies: Vec<Option<CheckedSourceBody>>,
    pub aggregates: Vec<CheckedSourceAggregate>,
    pub instances: Vec<CheckedSourceInstance>,
    /// Non-fatal findings, in source order of discovery.
    pub notes: Vec<SourceCheckNote>,
    /// For each function (by index) whose body is `None`, why the recorder declined it. A
    /// function with no entry has none because it has no body to record (an instruction, or a
    /// bodiless trait method).
    pub declines: Vec<(u32, BodyDecline)>,
    /// Calls the recorder replaced by their value (the compile-time evaluation rule), as
    /// (calling function, callee): the dependency a recorded body no longer shows.
    pub folds: Vec<(u32, CheckedSourceCallee)>,
}

/// Why the recorder declined a body: the first construct it could not place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BodyDecline {
    pub kind: DeclineKind,
    /// The construct in words: `division `/``, `a loop`, `an assignment`.
    pub construct: String,
    pub span: Option<Span>,
    /// Index into the checked file list; present exactly when `span` is.
    pub file: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeclineKind {
    /// An operator the recorder does not record (division, bit operations).
    Operator,
    /// An expression form it does not place.
    Expression,
    /// A statement form it does not place.
    Statement,
    /// A domain conversion at a site it skips.
    Conversion,
    /// Declined, but at no construct it could name.
    Unplaced,
}

/// Nominal declarations and applications are local to this checked source snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedSourceAggregate {
    pub name: String,
    pub parameters: Vec<String>,
    pub fields: Vec<CheckedSourceField>,
    /// Empty for records; otherwise the distinct nominal alternatives of a sum alias.
    pub variants: Vec<SourceType>,
    /// Whether values may be copied and discarded. Only a written `#unrestricted`, whose
    /// fields the checker has verified, grants it; size and representation never do.
    pub capability: Capability,
    pub kind: AggregateKind,
    /// `#wrap` on a domain: a value outside its range converts to the congruent one
    /// inside it instead of being rejected.
    pub wrapping: bool,
    /// Beside each parameter, the type used when an application omits it (`alloc: Global`).
    /// Empty when no parameter has one.
    pub defaults: Vec<Option<SourceType>>,
    /// Beside each parameter, the trait an argument must provide (`element has Release`).
    /// Empty when no parameter has a bound.
    pub bounds: Vec<Option<String>>,
    /// The traits this type lists (`Type has Trait`), by name.
    pub provides: Vec<String>,
    /// Which borrows its own fields hold (`data ref T`, `data mut T`). A record with any is a
    /// *borrowing type*, a view: it owns nothing it borrows and needs no `release`.
    pub borrowing: Borrowing,
    /// Beside each parameter, the range of numbers it accepts when it is a compile-time
    /// number parameter (`capacity Length`), else `None`. Empty when no parameter is a number.
    pub numbers: Vec<Option<(I256, I256)>>,
    /// What a domain's declaration adds to its range (`and self % 4096 = 0`): every value
    /// converted into the domain must be shown to satisfy each.
    pub domain_claims: Vec<DomainClaim>,
    /// For a variant of a union that gives its variants values (`Debug = 'debug'`), this
    /// variant's value. `None` otherwise.
    pub discriminant: Option<Discriminant>,
}

/// The literal a variant is encoded as (`Success = 0`, `Debug = 'debug'`). An integer is the
/// variant's tag in memory; a text is data read from a table indexed by the tag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Discriminant {
    Integer(I256),
    Text(String),
}

/// One refinement of a domain declaration, with its constants worked out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DomainClaim {
    /// `self <operator> number`.
    Compare(BinaryOperator, I256),
    /// `self % modulus = 0`.
    Multiple(I256),
}

/// The access a `ref` or `mut` field holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BorrowKind {
    /// `ref T`: shared, read-only.
    Shared,
    /// `mut T`: exclusive, may write.
    Exclusive,
}

/// What a record's own fields borrow.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Borrowing {
    /// No `ref`/`mut` field: an ordinary value.
    #[default]
    None,
    Shared,
    Exclusive,
    /// Both `ref` and `mut` fields.
    Mixed,
}

/// What a value of a type may do. A type is linear unless it opts in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Capability {
    /// Must be consumed exactly once: no copying, no silent discarding.
    Linear,
    /// May be copied and discarded freely.
    Unrestricted,
}

/// How a nominal type is built, independently of what it may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AggregateKind {
    Record,
    /// A nominal alternation of other types.
    Sum,
    /// A named integer range: one hidden integer field and no written fields.
    Domain,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedSourceField {
    pub name: String,
    pub ty: SourceType,
    pub private: bool,
    /// `data ref T` / `data mut T`: the field holds a borrow of a `T` place, not a `T` value.
    /// `ty` stays `T`.
    pub borrow: Option<BorrowKind>,
    /// `data [element; len]`: the index of the sibling field `len` that is the array's length.
    /// The type is a `Slice`; each value proves its own extent equals `len`.
    pub length: Option<u32>,
}

/// How the address of a place is kept: a whole register.
fn address_type() -> SourceType {
    SourceType::Integer {
        lower: I256::ZERO,
        upper: I256::from(u64::MAX),
    }
}

impl CheckedSourceField {
    /// Whether the field holds the address of its place: lent `mut`, it is written there. An array
    /// is its address whoever holds it, and what is lent `ref` is held as a copy.
    pub fn holds_address(&self) -> bool {
        self.borrow == Some(BorrowKind::Exclusive) && !matches!(self.ty, SourceType::Array { .. })
    }

    /// Whether the field is memory the record owns, held by its address: `bytes [Byte; length]`.
    pub fn owns_memory(&self) -> bool {
        self.length.is_some() && self.borrow.is_none()
    }

    /// Whether the field is an array held by its address, whoever owns it.
    pub fn is_array_address(&self) -> bool {
        self.length.is_some()
            || self.borrow.is_some() && matches!(self.ty, SourceType::Array { .. })
    }

    /// The type of what a value of the record keeps for the field: `ty`, or an address.
    pub fn stored(&self) -> SourceType {
        if self.holds_address() || self.owns_memory() {
            address_type()
        } else {
            self.ty
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedSourceInstance {
    pub head: CheckedSourceInstanceHead,
    pub arguments: Vec<SourceType>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CheckedSourceInstanceHead {
    Nominal {
        schema: u32,
    },
    Array {
        extent: u32,
    },
    /// An array whose extent is a property of each value, not of its type: `[element; len]`
    /// with `len` a sibling field, or a `.[0; n]` slice. Its length is tracked and proved per
    /// value (`Owner::extent`).
    Slice,
    /// `[element; capacity]` with `capacity` a number parameter not yet applied: the second
    /// argument is that parameter (`Generic`). Applying it to a number turns this into
    /// `Array { extent }`; see `numbers.rs`.
    Sized,
    Sequence,
    /// A function type: the last argument is its result, those before it its parameters.
    Function,
}

/// The name the code of `write: code as ...` is checked under: no written name can reach it.
pub const CODE_SUFFIX: &str = "#code";

impl CheckedSourceFunction {
    /// Whether this is only the code of a function that is machine code: worked out while
    /// compiling, never run.
    pub fn is_code_source(&self) -> bool {
        self.name.ends_with(CODE_SUFFIX)
    }
}

/// The code of a function, worked out by a Gin value while compiling: an array of numbers whose
/// memory image is an object file that defines the function under its symbol. The linker is
/// given the file as it is; the function is entered by a call in the platform's convention.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MachineCode {
    /// The bytes each number takes: 1, 2, 4 or 8.
    pub unit: u8,
    /// The numbers in order, each as the unsigned bits its bytes hold.
    pub units: Vec<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedSourceFunction {
    /// The trait this method came from, when a provided trait added it to its type rather than
    /// the type writing it.
    pub provided_by: Option<String>,
    /// `write: code as (file Word) Word`: this function has no body; the object file these bytes
    /// are defines it.
    pub code: Option<MachineCode>,
    /// The operator a `#infix` method implements; `a + b` dispatches here when the left
    /// operand has the type of the first parameter.
    pub infix: Option<InfixOperator>,
    /// A method named with a leading `_`: callable only inside the module that declares its type, so it is
    /// not exported with the type.
    pub private: bool,
    pub name: String,
    pub span: SpanId,
    pub parameters: Vec<SourceType>,
    /// The `mut` parameters, by index into `parameters`. A body hands back the value each
    /// holds when the function returns, after its result, in this order; a call gives
    /// each back to the place it was lent from.
    pub mutated: Vec<u32>,
    /// The parameters lent to the function whose place, by the header, may outlive the call in
    /// what it gives back: each is passed as the address of the place, typed so in `parameters`, and is
    /// not in `mutated`.
    pub addressed: Vec<u32>,
    pub type_parameters: Vec<String>,
    /// Beside each type parameter, the trait an argument must provide; empty when none has one.
    pub type_bounds: Vec<Option<String>>,
    /// The lengths the result is made of: `lengths[i]` is the number type parameter
    /// `type_parameters.len() + i` stands for, worked out from the written ones. In
    /// `[Byte; 361 + n + m]` it is `361 + n + m`. A caller works each out to know what it is
    /// given; a call never passes one.
    pub lengths: Vec<Length>,
    /// The range of each type parameter that is a number, by position (`None` for a type); empty
    /// when none is. The body was proved for numbers in them, so a call's must lie in them.
    pub number_ranges: Vec<Option<(I256, I256)>>,
    pub result: SourceType,
    /// A borrowing result travels as the address of its source place, not as a copied value.
    pub result_borrow: Option<BorrowKind>,
}

/// A number worked out from number parameters: `constant` plus each type parameter's number
/// times its coefficient. Its terms name type parameters by index, in increasing order, each
/// once and never with a zero coefficient.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Length {
    pub constant: I256,
    pub terms: Vec<(u32, I256)>,
}

impl Length {
    /// The number this length is when each type parameter is given `number(index)`; `None` when
    /// one is not known or the sum does not fit.
    pub fn value(&self, number: impl Fn(u32) -> Option<I256>) -> Option<I256> {
        self.terms
            .iter()
            .try_fold(self.constant, |sum, (index, coefficient)| {
                sum.checked_add(number(*index)?.checked_mul(*coefficient)?)
            })
    }
}

type FunctionInfo = std::collections::BTreeMap<(SpanId, Option<usize>), Option<state::CallInfo>>;

/// The contents of a text literal, in either quote: what is between the quotes, each escape the character it stands for.
/// `None` for a quote of its own kind inside, or a backslash that starts no escape.
pub(crate) fn quoted(written: &str) -> Option<Cow<'_, str>> {
    // A piece of a template ends at a `\(`, begins at the `)` of one, or both.
    let opens = written.strip_suffix("\\(");
    let quoted = opens.unwrap_or(written);
    let first = quoted
        .chars()
        .next()
        .filter(|c| matches!(c, '\'' | '"' | ')'))?;
    let text = &quoted[1..];
    let (text, quote) = match opens {
        // Its quote is not in the piece, and the scanner has already matched the two.
        Some(_) => (text, None),
        None => {
            let last = text.chars().last().filter(|c| matches!(c, '\'' | '"'))?;
            if first != ')' && first != last {
                return None;
            }
            (&text[..text.len() - 1], (first != ')').then_some(last))
        }
    };
    if !text.contains('\\') && !quote.is_some_and(|quote| text.contains(quote)) {
        return Some(Cow::Borrowed(text));
    }
    let mut contents = String::with_capacity(text.len());
    let mut rest = text.chars();
    while let Some(next) = rest.next() {
        contents.push(match next {
            '\\' => match rest.next()? {
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                '0' => '\0',
                '\\' => '\\',
                '"' => '"',
                '\'' => '\'',
                _ => return None,
            },
            _ if Some(next) == quote => return None,
            _ => next,
        });
    }
    Some(Cow::Owned(contents))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SourceType {
    Unit,
    Integer {
        lower: I256,
        upper: I256,
    },
    /// Index into the enclosing function or aggregate's type parameter list.
    Generic {
        index: u32,
    },
    /// Index into this checked file's instance arena, interpreted in that binder scope.
    Aggregate {
        id: u32,
    },
    /// A finite nominal sum application in the same instance arena as aggregates.
    Sum {
        id: u32,
    },
    /// Structural fixed-extent array application in the shared instance arena.
    Array {
        id: u32,
    },
    /// Structural heterogeneous positions in the shared instance arena.
    Sequence {
        id: u32,
    },
    /// `(word Word) Word`, in the shared instance arena: what each parameter is, then the result. Its
    /// values exist only while compiling, as the object file that defines the function.
    Function {
        id: u32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Value {
    lower: I256,
    upper: I256,
    identity: Option<u32>,
    ty: SourceType,
    owner: Option<usize>,
    available: bool,
    /// Static coverage view, independent of an owner's lazily selected active variant.
    sum: Option<u32>,
    /// Declared recursive positional view, independent of the original actual shape.
    structural: Option<SourceType>,
    /// Coverage uses the declared domain, independently of current scalar facts.
    integer_domain: Option<(I256, I256)>,
    /// `(base, offset)`: this number is the value `base` (an input's identity) held, plus
    /// `offset`. It is what lets a contract say `x :: x + 1` and have it proved exactly.
    affine: Option<(u32, I256)>,
    /// When this value is a handle (a place given where a `ref` / `mut` borrow is declared), the
    /// loan it holds on the borrowed place. See `loans.rs`.
    borrow: Option<loans::LoanRef>,
}

impl Value {
    fn unit() -> Self {
        Self {
            lower: I256::ZERO,
            upper: I256::ZERO,
            identity: None,
            ty: SourceType::Unit,
            owner: None,
            available: true,
            sum: None,
            structural: None,
            integer_domain: None,
            affine: None,
            borrow: None,
        }
    }

    fn integer(lower: I256, upper: I256) -> Self {
        assert!(lower <= upper);
        Self {
            lower,
            upper,
            identity: None,
            ty: SourceType::Integer { lower, upper },
            owner: None,
            available: true,
            sum: None,
            structural: None,
            integer_domain: Some((lower, upper)),
            affine: None,
            borrow: None,
        }
    }
}

type SymbolCache = std::collections::HashMap<(symbols::Sym, bool), Option<usize>>;

struct Checker<'a> {
    files: &'a [SourceFile],
    /// The modules this one imports from, by slot.
    dependencies: &'a [&'a CheckedSourceModule],
    /// By the span of a name given where a function type is wanted: the function, and that type.
    functions_given: std::collections::HashMap<SpanId, (usize, SourceType)>,
    /// The names of this check, interned. See `symbols.rs`.
    symbols: symbols::Interner,
    /// While a case written with its dot is resolved: a bare case name is refused.
    dotted_use: bool,
    /// The body recorded for the function being checked; `None` until recorded.
    body: Option<CheckedSourceBody>,
    /// A domain conversion happened in the body being checked; its recording would not
    /// show it, so no body is recorded.
    conversions_checked: u32,
    /// Each `when` with a case this world does not take that gives a number where a domain is
    /// wanted. The recording converts the value of the whole `when`, once.
    untaken_numbers: Vec<SpanId>,
    /// The bodies of the `for` loops this world checked once, for every pass: they are recorded
    /// once too, as each pass recorded would count its conversions again.
    loops_checked_once: Vec<SpanId>,
    /// Domain conversions the recorder reproduced; a body is recorded only when it matches
    /// what the checker did, so a conversion at a site the recorder skips fails closed.
    conversions_recorded: u32,
    /// Conversions the checker counted in every world of the function so far, and the recording
    /// a world made that no single world's count matched: the worlds together may.
    conversions_all_worlds: u32,
    /// Each conversion a world made, keyed by the branch choices it had made by then (not which
    /// outcome a callee gave) and its place among the world's conversions: worlds that share a
    /// stretch of path make the same conversions there, and the recording holds each once.
    conversion_events: Vec<(Option<SpanId>, u32)>,
    /// The conversions the current world has made at each site so far.
    world_sites: Vec<(Option<SpanId>, u32)>,
    /// Code some world of the function being checked ran, and code a world found it could not
    /// run: only what no world ran is reported as never running.
    reached: Vec<SpanId>,
    unreached: Vec<(SpanId, diagnostic::Explanation)>,
    unmatched_recording: Option<(CheckedSourceBody, u32, skipped_arms::Recorded)>,
    /// The branches proved never to run, whose conversions only the recording holds.
    skipped_arms: skipped_arms::SkippedArms,
    /// What every world of the function settled at each call and construction; nothing where two
    /// settled it differently.
    function_info: FunctionInfo,
    /// The recording of a body under way. Each starts empty and hands back what it found
    /// (`body::Recorded`), so nothing of one is seen by the next.
    recording: body::Recording<'a>,
    /// What `#target` reports.
    target: String,
    remaining: u32,
    flow_remaining: u32,
    /// The budget that ran out was the ownership-flow one, not the work one.
    flow_exhausted: bool,
    /// Where each local of the function being checked was last moved.
    moves: std::collections::HashMap<&'a str, SpanId>,
    /// Where each local of the function being checked says what it holds.
    declared: std::collections::HashMap<&'a str, SpanId>,
    /// Where each slot of each array was last moved, by the array's owner.
    slot_moves: std::collections::HashMap<(usize, u32), SpanId>,
    /// The function whose worlds are being enumerated, for naming it in `WorldLimit`.
    world_function: Option<&'a str>,
    /// The result each world of that function inferred, when it writes none, and the union the
    /// result was one case of.
    inferred_results: Vec<(SourceType, Option<u32>)>,
    /// The join of those results, checked as if written once the worlds disagree.
    inferred_override: Option<SourceType>,
    /// Worlds started for that function, and the index of the choice the latest one advanced.
    world_count: usize,
    world_advanced: usize,
    /// The lengths of that function, in the order its worlds first met them. Each world starts
    /// from them, so a length has one number in every world, and the recording, which holds
    /// what every world checked, means the same length by it wherever it is used.
    function_lengths: Vec<Length>,
    /// The expression most recently visited: where a conversion or a move happens, and where a
    /// failure that does not say is. Only what visits expressions sets it; a failure about
    /// another place says so itself (`Flaw::at`).
    visiting: Option<SpanId>,
    /// The decline and the folded calls of the function being checked, kept until it is published.
    recorded_decline: Option<BodyDecline>,
    recorded_folds: Vec<CheckedSourceCallee>,
    /// The calls written as statements, whose results nothing reads.
    discarded_calls: std::collections::HashSet<SpanId>,
    /// The statements among those that call a function.
    called_statements: std::collections::HashSet<SpanId>,
    /// Compile-time queries (`#size(T)`, `#alignment(T)`) the checker
    /// settled to one number, by the expression's span, for the recorder to emit as constants.
    query_values: Vec<(SpanId, I256)>,
    /// The `#unchecked` marker of the function being checked: the span of its name, and
    /// whether an unchecked operation used it.
    unchecked: bool,
    /// Whether the function being checked did, on any path, what only a marked one may.
    vouched: bool,
    /// Whether the claims of every type are compiled, so that a type can be held to them when it
    /// is named.
    claims_known: bool,
    /// The free functions written after `#unchecked`.
    unchecked_functions: Vec<&'a Binding>,
    unchecked_pending: Option<SpanId>,
    /// Inline nullary accessors a claim may name: (type, method, the field it returns).
    accessors: Vec<(String, String, String)>,
    /// The fields of the type whose claims are being compiled, and its schema index.
    claim_fields: Vec<&'a Binding>,
    /// Accessors of this module's types that are exactly `return self.field`.
    plain_accessors: Vec<(String, String)>,
    claim_schema: Option<usize>,
    /// The functions of types that record claims name (`Address.max`), by `Term::Later`.
    later_terms: Vec<&'a Expression>,
    parameters_max: u32,
    definitions_max: u32,
    module: ModuleState<'a>,
    proof: ProofState<'a>,
    replay: ReplayState,
    /// What each statement of the body being checked may still read (`liveness.rs`).
    liveness: liveness::Liveness<'a>,
}

type Result<T> = std::result::Result<T, Flaw>;

fn unary_symbol(operator: UnaryOperator) -> &'static str {
    match operator {
        UnaryOperator::Negate => "-",
        UnaryOperator::Not => "not",
        UnaryOperator::DomainOf => "domain of",
    }
}

fn literal_spelling(expression: &Expression) -> Result<&str> {
    match &expression.value {
        Expr::Literal(_, spelling) => Ok(spelling),
        _ => Err(Flaw::unexplained(SourceCheckError::Malformed)),
    }
}

/// The literal's value as a non-positive accumulator, so the most negative integer is
/// representable. The caller negates it for a non-negative literal.
fn decode_integer_accumulator(text: &str) -> Result<I256> {
    let (digits, radix) = match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        Some(digits) => (digits, 16),
        None => (text, 10),
    };
    let mut value = I256::ZERO;
    let mut previous_digit = false;
    for byte in digits.bytes() {
        if byte == b'_' {
            if !previous_digit {
                return Err(Flaw::unexplained(SourceCheckError::Malformed));
            }
            previous_digit = false;
            continue;
        }
        let digit = (byte as char)
            .to_digit(radix)
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
        value = value
            .checked_mul(I256::from(radix))
            .and_then(|v| v.checked_sub(I256::from(digit)))
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Overflow))?;
        previous_digit = true;
    }
    if !previous_digit {
        return Err(Flaw::unexplained(SourceCheckError::Malformed));
    }
    Ok(value)
}

/// Check one standalone snapshot using the same engine as [`check_module`].
/// The returned inspection data is not a trusted dependency interface.
pub fn check_file(
    source: &SourceFile,
    limits: crate::Limits,
) -> std::result::Result<CheckedSourceFile, SourceCheckError> {
    check_file_diagnostic(source, limits).map_err(|failure| failure.error)
}

impl<'a> Checker<'a> {
    #[cfg(test)]
    fn new(source: &'a SourceFile, limits: crate::Limits) -> Self {
        Self::new_module(std::slice::from_ref(source), limits)
    }

    fn new_module(files: &'a [SourceFile], limits: crate::Limits) -> Self {
        Self {
            files,
            dependencies: &[],
            symbols: symbols::Interner::default(),
            dotted_use: false,
            body: None,
            conversions_checked: 0,
            untaken_numbers: Vec::new(),
            loops_checked_once: Vec::new(),
            conversions_recorded: 0,
            conversions_all_worlds: 0,
            conversion_events: Vec::new(),
            world_sites: Vec::new(),
            reached: Vec::new(),
            unreached: Vec::new(),
            unmatched_recording: None,
            skipped_arms: skipped_arms::SkippedArms::default(),
            function_info: FunctionInfo::new(),
            recording: body::Recording::default(),
            moves: std::collections::HashMap::new(),
            declared: std::collections::HashMap::new(),
            slot_moves: std::collections::HashMap::new(),
            world_function: None,
            inferred_results: Vec::new(),
            inferred_override: None,
            world_count: 0,
            world_advanced: usize::MAX,
            function_lengths: Vec::new(),
            visiting: None,
            unchecked: false,
            vouched: false,
            claims_known: false,
            unchecked_functions: Vec::new(),
            unchecked_pending: None,
            accessors: Vec::new(),
            claim_fields: Vec::new(),
            plain_accessors: Vec::new(),
            claim_schema: None,
            later_terms: Vec::new(),
            recorded_decline: None,
            recorded_folds: Vec::new(),
            discarded_calls: std::collections::HashSet::new(),
            called_statements: std::collections::HashSet::new(),
            functions_given: std::collections::HashMap::new(),
            query_values: Vec::new(),
            target: limits.target.clone(),
            remaining: limits.work_max,
            flow_remaining: limits.flow_work_max,
            flow_exhausted: false,
            parameters_max: limits.parameters_max,
            definitions_max: limits.definitions_max,
            module: ModuleState::default(),
            proof: ProofState::default(),
            replay: ReplayState::default(),
            liveness: liveness::Liveness::default(),
        }
    }
}

impl<'a> Checker<'a> {
    fn binding_spans(&mut self, binding: &'a Binding) -> Result<()> {
        self.name(&binding.name)?;
        // A method written without `()` has a parameter list with no text.
        self.note_redundant_return(binding);
        Ok(())
    }

    fn charge(&mut self, amount: usize) -> Result<()> {
        prepay(&mut self.remaining, amount)
    }

    fn charge_product(&mut self, count: usize, width: usize) -> Result<()> {
        self.charge(
            count
                .checked_mul(width)
                .ok_or_else(|| Flaw::unexplained(SourceCheckError::Budget))?,
        )
    }

    fn charge_flow(&mut self) -> Result<()> {
        let Some(remaining) = self.flow_remaining.checked_sub(1) else {
            self.flow_exhausted = true;
            return Err(Flaw::unexplained(SourceCheckError::Budget));
        };
        self.flow_remaining = remaining;
        Ok(())
    }

    /// Whether a message may point at `id`: a tree nobody wrote has places but no text.
    fn is_located(&self, id: SpanId) -> bool {
        let written = self
            .files
            .get(id.file() as usize)
            .is_none_or(SourceFile::is_written);
        !self.span_of(id).is_empty() && (!written || self.text_of(id).is_some())
    }

    /// The span of `id` in the table of the file that issued it. Empty when unknown.
    fn span_of(&self, id: SpanId) -> Span {
        self.files
            .get(id.file() as usize)
            .map_or(Span::new(0, 0), |file| file.span_table.get(id))
    }

    /// The written text of `id`, for a message to quote.
    fn text_of(&self, id: SpanId) -> Option<&'a str> {
        let files = self.files;
        let file = files.get(id.file() as usize)?;
        let span = file.span_table.get(id);
        if span.is_empty() {
            return None;
        }
        file.text.get(span.to_range())
    }

    fn name(&mut self, name: &'a Name) -> Result<&'a str> {
        self.charge(1)?;
        Ok(&name.value)
    }

    /// What `expression` says, for a message to quote: as written, or for a tree without text
    /// (an imported trait's default body) spelled from the tree, a longer part as `...`.
    fn quoted(&self, expression: &'a Expression) -> std::borrow::Cow<'a, str> {
        if let Some(text) = self.text_of(expression.span_id) {
            return text.into();
        }
        match &expression.value {
            Expr::Name(name) | Expr::Literal(_, name) => name.into(),
            Expr::Query { name, .. } => format!("#{}", name.value).into(),
            Expr::Member { base, name } => format!("{}.{}", self.quoted(base), name.value).into(),
            Expr::Select(select) if select.length.is_none() => format!(
                "{}.[{}]",
                self.quoted(&select.base),
                self.quoted(&select.index)
            )
            .into(),
            Expr::Call { callee, arguments } => {
                let given = if arguments.value.is_empty() {
                    ""
                } else {
                    "..."
                };
                format!("{}({given})", self.quoted(callee)).into()
            }
            _ => "...".into(),
        }
    }

    /// Refuses a prefix operator other than the one that may stand here.
    fn unary(&mut self, operator: &Spanned<UnaryOperator>, expected: UnaryOperator) -> Result<()> {
        if operator.value == expected {
            return Ok(());
        }
        let detail = format!("`{}` is expected here", unary_symbol(expected));
        let found = format!("this is `{}`", unary_symbol(operator.value));
        let here = explain::Support::Here(found);
        Err(self.explain(
            SourceCheckError::Malformed,
            SourceCheckCode::UnsupportedClaim,
            detail,
            here,
        ))
    }

    fn comparison(&mut self, operator: &Spanned<BinaryOperator>) -> Result<()> {
        match operator.value {
            BinaryOperator::Equal
            | BinaryOperator::Less
            | BinaryOperator::LessOrEqual
            | BinaryOperator::Greater
            | BinaryOperator::GreaterOrEqual
            | BinaryOperator::And => Ok(()),
            _ => Err(self
                .miswritten(
                    SourceCheckError::Unsupported,
                    SourceCheckCode::UnsupportedClaim,
                    format!(
                        "a claim compares two numbers, and `{}` does not",
                        operator.value.symbol()
                    ),
                    "use one of `=`, `<`, `<=`, `>` and `>=`",
                )
                .at(operator.span_id)),
        }
    }

    fn plain(&mut self, binding: &Binding) -> Result<()> {
        self.plain_with(binding, false)
    }

    /// A function header may name its result, for the claims of its `where` clause; a local may not.
    fn plain_with(&mut self, binding: &Binding, result_binder: bool) -> Result<()> {
        // Only a method may carry attributes, and only `#infix`, `#inline` and `#unchecked`, validated at
        // declaration.
        let attributes_ok = binding.attributes.is_empty()
            || (self.proof.receiver.is_some()
                && binding.attributes.iter().all(|attribute| {
                    matches!(
                        attribute.value,
                        FieldAttribute::Infix { .. }
                            | FieldAttribute::Inline { .. }
                            | FieldAttribute::Unchecked { .. }
                    )
                }));
        let extra = if !attributes_ok {
            "an attribute, which only a method takes"
        } else if binding.convention.is_some() {
            "`ref`, `mut` or `end`, which only a parameter takes"
        } else if binding.result_binder.is_some() && !result_binder {
            "a name for its result, which only a function has"
        } else {
            return Ok(());
        };
        let message = format!("`{}` has {extra}", binding.name.value);
        let flaw = self.miswritten(
            SourceCheckError::Unsupported,
            SourceCheckCode::ExtraInDeclaration,
            message,
            "remove it",
        );
        Err(flaw.at(binding.name.span_id))
    }

    /// Whether `#unchecked` is written before `binding`.
    fn is_marked(&self, binding: &'a Binding) -> bool {
        self.unchecked_functions
            .iter()
            .any(|other| std::ptr::eq(*other, binding))
            || binding
                .attributes
                .iter()
                .any(|attribute| matches!(attribute.value, FieldAttribute::Unchecked { .. }))
    }

    /// Refuses a marker on a function none of whose paths needed it: it would say that there is
    /// something here to look at.
    fn marker_needed(&mut self, binding: &'a Binding) -> Result<()> {
        if self.vouched || !self.is_marked(binding) {
            return Ok(());
        }
        let detail = format!(
            "`{}` is marked `#unchecked`, but all it does is checked",
            binding.name.value
        );
        Err(self
            .explain(
                SourceCheckError::Malformed,
                SourceCheckCode::MisplacedAttribute,
                detail,
                explain::Support::Fix("remove the marker".to_owned()),
            )
            .at(binding.name.span_id))
    }

    /// A function's body is where unchecked operations are accepted, and only when the
    /// function is marked `#unchecked`.
    fn function(
        &mut self,
        binding: &'a Binding,
        parameters_max: u32,
    ) -> Result<(Vec<SourceType>, SourceType)> {
        let unchecked = self.is_marked(binding);
        // The acceptance lasts for this body only, and not for whatever is checked after it.
        let outer = std::mem::replace(&mut self.unchecked, unchecked);
        let checked = self.function_body(binding, parameters_max);
        self.unchecked = outer;
        checked
    }

    fn function_body(
        &mut self,
        binding: &'a Binding,
        parameters_max: u32,
    ) -> Result<(Vec<SourceType>, SourceType)> {
        assert!(self.proof.summary.is_none());
        self.plain_with(binding, true)?;
        self.proof.begin_body();
        self.proof.lengths.clone_from(&self.function_lengths);
        self.conversions_checked = 0;
        self.untaken_numbers.clear();
        self.loops_checked_once.clear();
        self.world_sites.clear();
        self.skipped_arms.begin_world();
        self.implicit_type_parameters(binding)?;
        let checked_parameters = self.function_parameters(binding, parameters_max)?;
        self.open_lengths()?;
        // A result written as variants declares the variants as its own (`sums.rs`).
        // A provider that writes no result may take its trait's result list.
        let own = if binding.alternatives.is_empty()
            && !(sums::writes_no_result(binding) && self.proof.receiver_schema.is_some())
        {
            None
        } else {
            self.hidden_result(binding)?
        };
        let mut result = if let Some((sum, _)) = &own {
            Some(*sum)
        } else {
            let code = diagnostics::code_binding(binding).filter(|_| !self.proof.code_part);
            binding
                .annotation
                .as_ref()
                .or(code.and_then(|(_, _, result)| result))
                .map(|a| self.result_annotation(a))
                .transpose()?
        };
        result = self.trait_supplied_result(result)?;
        if let Some((sum, members)) = own {
            result = Some(sum);
            self.proof.variants = members;
        } else if !binding.alternatives.is_empty() {
            // A result written as variants is the declared sum of exactly those members.
            let mut members = vec![result.ok_or_else(|| {
                self.miswritten(
                    SourceCheckError::Unsupported,
                    SourceCheckCode::InvalidResultList,
                    "a list of results starts with a type",
                    "write a type before the first `or`",
                )
            })?];
            for alternative in &binding.alternatives {
                members.push(self.annotation_type(&alternative.value.annotation)?);
            }
            result = Some(self.generic_sum_of_members(&members)?);
            self.proof.variants = members;
        }
        if !binding.extra_results.is_empty() {
            // Several named results are the fields of one record.
            let first = binding.result_binder.as_ref().ok_or_else(|| {
                self.miswritten(
                    SourceCheckError::Unsupported,
                    SourceCheckCode::InvalidResultList,
                    "several results each need a name",
                    "name each one, as in `first Type, second Type`",
                )
            })?;
            let mut fields = vec![(
                self.name(first)?.to_owned(),
                result.ok_or_else(|| Flaw::unexplained(SourceCheckError::Unsupported))?,
            )];
            for extra in &binding.extra_results {
                let name = self.name(&extra.value.name)?.to_owned();
                if fields.iter().any(|(other, _)| *other == name) {
                    return Err(self.declared_twice(&extra.value.name, None));
                }
                fields.push((name, self.annotation_type(&extra.value.annotation)?));
            }
            result = Some(self.anonymous_record(binding, fields)?);
        }
        if self.proof.infer_result
            && result.is_none()
            && let Some(joined) = self.inferred_override
        {
            result = Some(joined);
        }
        let infer = self.proof.infer_result && result.is_none();
        // Machine code: what its function type says is all a caller may rely on. The code itself
        // is checked as a function of its own.
        let code = diagnostics::code_binding(binding);
        if !self.proof.code_part && code.is_some() {
            return self
                .declared_interface(checked_parameters, Some(result.unwrap_or(SourceType::Unit)));
        }
        let parameter_count = self.proof.names.len();
        if self.proof.abstract_trait.is_some() && binding.value.is_none() {
            // Only the signature is known; a call consumes its owners and yields the result.
            // A trait's claims on its variants are what every implementation provides.
            self.compile_variant_claims(binding)?;
            return self
                .declared_interface(checked_parameters, Some(result.unwrap_or(SourceType::Unit)));
        }
        let body = binding.value.as_ref().ok_or_else(|| {
            self.explain(
                SourceCheckError::MissingBody,
                SourceCheckCode::MissingBody,
                format!("`{}` needs a body", binding.name.value),
                explain::Support::Fix("write what it does after `:`".to_owned()),
            )
        })?;
        self.contract_entry(binding, parameter_count)?;
        self.proof.result_expected = result;
        let expression = match code {
            Some((code, _, _)) if self.proof.code_part => code,
            _ => &body.expression,
        };
        let outer = std::mem::take(&mut self.moves);
        let parameters = diagnostics::declared_parameters(binding).into_iter();
        let parameters = parameters.flat_map(|parameters| &parameters.value);
        let parameters = parameters.map(|one| (one.value.name.value.as_str(), one.span_id));
        let outer_declared = std::mem::replace(&mut self.declared, parameters.collect());
        let outer_slots = std::mem::take(&mut self.slot_moves);
        let returned = self
            .body(expression, result)
            .map_err(|error| self.declared_result(error, binding, expression, result))?;
        self.proof.returned = false;
        if let Some(value) = returned {
            self.return_guard(value)?;
        }
        // A claim speaks of the parameters and the result, not of what the body made.
        let locals = self
            .proof
            .names
            .split_off(parameter_count.min(self.proof.names.len()));
        self.claims_exit(binding, returned)?;
        self.proof.names.extend(locals);
        if let Some(value) = returned {
            self.release(value)?;
        }
        self.contract_exit()?;
        self.proof.effects = self.function_effects();
        // Text has no spelling, so a function that returns it has no result to write: the
        // result is the text itself.
        let infer = infer
            || (result.is_none() && returned.is_some_and(|actual| self.is_number_array(actual)));
        // A linear domain has no children to unpack, so its own methods are the only
        // place a value can end: dropping `self` there is the terminal exit.
        if self.receiver_is_domain()
            && let Some(&(name, receiver)) = self.proof.names.first()
            && name == "self"
        {
            self.release(receiver)?;
        }
        self.charge(self.proof.owners.len())?;
        let handle = self
            .proof
            .owners
            .iter()
            .flat_map(|owner| &owner.lent)
            .find_map(|loan| loan.emptied.clone());
        let emptied = handle.or_else(|| {
            self.proof
                .parameter_roles
                .iter()
                .zip(&self.proof.parameter_passing)
                .filter(|(role, _)| matches!(role, calls::Parameter::Value(_)))
                .zip(&self.proof.names)
                .find(|((_, passing), (_, value))| {
                    **passing == calls::Passing::Mut && value.owner.is_some() && !value.available
                })
                .map(|(_, (name, _))| (*name).to_owned())
        });
        if let Some(name) = emptied {
            return Err(self.still_empty(&name));
        }
        if let Some(owner) = self.proof.owners.iter().position(|owner| owner.owed.live) {
            return Err(self.never_ended(owner, binding));
        }
        self.moves = outer;
        self.declared = outer_declared;
        self.slot_moves = outer_slots;
        self.proof.names.truncate(parameter_count);
        self.conversions_recorded = 0;
        self.skipped_arms.begin_recording();
        let typed = if infer {
            returned.map(|actual| actual.ty).or(result)
        } else {
            result
        };
        self.proof.addressed = self.addressed_parameters(typed);
        self.follow_traits(&binding.name.value)?;
        let recorded = self.record_body(binding, parameter_count, typed);
        let untaken = self.untaken_numbers.len() as u32;
        let converted = self.conversions_recorded == self.conversions_checked
            || self.conversions_recorded == self.conversions_checked + untaken
            || self.skipped_arms.in_world().is_some_and(|passed_over| {
                self.conversions_recorded == self.conversions_checked + passed_over
            });
        // A recorder that declined names its own construct; a count mismatch is only the
        // cause when a body was recorded.
        let declined = recorded.body.is_none();
        // A world explores one path: a conversion in a branch it does not take is not counted
        // there, though the recording holds every branch. A world whose count matches is the
        // recording; one that does not leaves what an earlier world recorded.
        self.conversions_all_worlds = {
            let mut distinct = self.conversion_events.clone();
            distinct.sort();
            distinct.dedup();
            distinct.len() as u32
        };
        if converted {
            self.body = recorded.body;
        } else if let Some(body) = recorded.body {
            self.unmatched_recording = Some((
                body,
                self.conversions_recorded,
                self.skipped_arms.recorded(),
            ));
        }
        // Provenance for whoever consumes the file: why there is no body, and which calls the
        // recorder folded into values. Kept for the last world, as the body is.
        self.recorded_folds = recorded.folds;
        self.recorded_decline = if self.body.is_some() {
            None
        } else if !converted && !(declined && recorded.decline.is_some()) {
            Some(self.decline_of(
                DeclineKind::Conversion,
                "a domain conversion the recorder does not reproduce",
                binding.name.span_id,
            ))
        } else {
            recorded.decline.or_else(|| {
                Some(match recorded.at {
                    Some(at) => self.decline_of(
                        DeclineKind::Statement,
                        "a statement the recorder does not place",
                        at,
                    ),
                    None => self.decline_of(
                        DeclineKind::Unplaced,
                        "a construct the recorder could not name",
                        binding.name.span_id,
                    ),
                })
            })
        };

        if infer && let Some(actual) = returned {
            // The returned value's own type, for example the interval `a + b` ranges over.
            result = Some(actual.ty);
            self.inferred_results.push((actual.ty, actual.sum));
        }
        match (result, returned) {
            (Some(expected), Some(actual)) if infer => {
                self.compatible(expected, actual.ty)?;
            }
            (Some(expected), Some(actual)) => {
                self.compatible(expected, actual.ty)?;
                // A result the trait supplied has no written annotation to refine.
                // A claim may name the result (`r in 0 to 9 and r >= x`): it is in scope there.
                if let Some(annotation) = binding.annotation.as_ref() {
                    let names = self.proof.names.len();
                    if let Some(name) = &binding.result_binder {
                        self.proof.names.push((name.value.as_str(), actual));
                    }
                    let proved = self.refinements(annotation, actual);
                    self.proof.names.truncate(names);
                    proved?;
                }
            }
            (None, None) => {}
            (Some(SourceType::Unit), None) => {}
            _ => return Err(self.result_presence(result, returned, binding)),
        }
        // Original parameter owners retain their child origins after consumption.
        // Capture now so the interface contains only paths actually inspected by
        // the body, not the Cartesian product of every declared sum field.
        let inputs = self.summary_inputs()?;
        self.proof.summary = Some(self.summarize(&inputs, returned)?);
        self.check_end_inputs()?;
        let result = match result {
            Some(value) => value,
            None => SourceType::Unit,
        };
        Ok((checked_parameters, result))
    }

    /// A function with no body to verify: it consumes its inputs and yields a fresh value of
    /// its declared result, which is everything a caller may rely on.
    fn declared_interface(
        &mut self,
        parameters: Vec<SourceType>,
        result: Option<SourceType>,
    ) -> Result<(Vec<SourceType>, SourceType)> {
        let result = result.ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
        self.proof.addressed = self.addressed_parameters(Some(result));
        let inputs: Vec<Value> = self.proof.names.iter().map(|(_, value)| *value).collect();
        self.charge(inputs.len())?;
        for value in inputs {
            self.release(value)?;
            if let Some(owner) = value.owner {
                self.proof.owners[owner].owed.drained = true;
            }
        }
        let inputs = self.summary_inputs()?;
        // A result written as variants is one of them: one world each.
        let members = if self.proof.variants.is_empty() {
            vec![result]
        } else {
            self.proof.variants.clone()
        };
        for (index, member) in members.into_iter().enumerate() {
            let returned = self.input_value(member)?;
            self.release(returned)?;
            if let Some(owner) = returned.owner {
                self.proof.owners[owner].owed.drained = true;
            }
            let summary = self.summarize(&inputs, Some(returned))?;
            if index == 0 {
                self.proof.summary = Some(summary);
            } else {
                self.proof.member_summaries.push(summary);
            }
        }
        Ok((parameters, result))
    }

    /// An `end` input must be ended here: it may not come back out through the result,
    /// whether directly or through an alias or a child. Dropping it is already refused.
    fn check_end_inputs(&mut self) -> Result<()> {
        if !self.proof.parameter_passing.contains(&calls::Passing::End) {
            return Ok(());
        }
        let dispositions = self
            .proof
            .summary
            .as_ref()
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?
            .dispositions
            .clone();
        self.charge(dispositions.len())?;
        let values = self
            .proof
            .parameter_roles
            .iter()
            .zip(&self.proof.parameter_passing)
            .filter(|(role, _)| matches!(role, calls::Parameter::Value(_)))
            .map(|(_, passing)| *passing);
        let escaped = values.zip(&dispositions).any(|(passing, disposition)| {
            passing == calls::Passing::End && *disposition == summaries::Disposition::Returned
        });
        if escaped {
            return Err(self.miswritten(
                SourceCheckError::EndEscape,
                SourceCheckCode::EndEscape,
                "a parameter marked `end` is ended here, and this gives it back",
                "end it here, or take it without `end`",
            ));
        }
        Ok(())
    }

    fn function_parameters(
        &mut self,
        binding: &'a Binding,
        parameters_max: u32,
    ) -> Result<Vec<SourceType>> {
        let declared = match self.proof.code_part {
            true => None,
            false => diagnostics::declared_parameters(binding),
        };
        let Some(parameters) = declared else {
            return Ok(Vec::new());
        };
        self.charge(parameters.value.len())?;
        if parameters.value.len() > parameters_max as usize {
            return Err(Flaw::unexplained(SourceCheckError::Budget));
        }
        let mut checked_parameters = Vec::new();
        for parameter in &parameters.value {
            let written = parameter.convention.as_ref();
            let parameter = &parameter.value;
            if parameter.default.is_some() {
                let detail = "a parameter has no default value".to_owned();
                let support =
                    explain::Support::Fix("remove it, and give the value in each call".to_owned());
                return Err(self.explain(
                    SourceCheckError::Unsupported,
                    SourceCheckCode::InvalidParameter,
                    detail,
                    support,
                ));
            }
            let passing = self.parameter_passing(written)?;
            let unnamed = parameter.name.value.is_empty();
            let name = match unnamed {
                true => "",
                false => self.name(&parameter.name)?,
            };
            if declarations::receiver_annotation(parameter.annotation.as_ref())
                && name == "self"
                && checked_parameters.is_empty()
                && let Some(receiver) = self.proof.receiver
            {
                // A method's bare `self` is the receiver: owned unless it says `ref`/`mut`.
                let mut value = self.input_value(receiver)?;
                if let Some(annotation) = parameter.annotation.as_ref() {
                    value = self.requirements(annotation, name, value)?;
                }
                self.set_passing(value, passing);
                self.insert(name, value)
                    .map_err(|error| self.parameter_again(error, binding, parameter))?;
                if passing == calls::Passing::Mut {
                    self.mark_assignable(name);
                }
                self.charge(2)?;
                checked_parameters.push(value.ty);
                self.proof
                    .parameter_roles
                    .push(calls::Parameter::Value(value.ty));
                self.proof.parameter_passing.push(passing);
                continue;
            }
            // `capacity Length` used as `[element; capacity]` is a compile-time number.
            if let Some(written) = parameter.annotation.as_ref()
                && passing == calls::Passing::Owner
                && parameter.convention.is_none()
                && Self::number_shaped(&written.value)
                && !matches!(&written.value, Annotation::Expression(e) if matches!(&e.value, Expr::Name(n) if n == "Type"))
                && numbers::names_array_length(binding, name)
            {
                if self.proof.generics.contains(&name) || self.proof.names.contains(name) {
                    return Err(self.declared_twice(&parameter.name, None));
                }
                let (lower, upper) = self
                    .annotation_range(written)?
                    .ok_or_else(|| Flaw::unexplained(SourceCheckError::Unsupported))?;
                let index = self.proof.generics.len() as u32;
                self.proof.generics.push(name);
                let value = self.fresh_value(SourceType::Integer { lower, upper })?;
                self.proof.numbers.push(numbers::NumberParam {
                    index,
                    lower,
                    upper,
                    value: Some(value),
                });
                self.number_requirements(written, name)?;
                self.charge(1)?;
                self.proof.parameter_roles.push(calls::Parameter::Type);
                self.proof.parameter_passing.push(passing);
                continue;
            }
            // A bare name is a type parameter, as `element Type` is.
            let bare = parameter.annotation.is_none();
            let annotation = parameter.annotation.as_ref();
            // `element has Release`: a type parameter that provides the trait.
            let bound = match annotation.map(|a| &a.value) {
                Some(Annotation::Bound { bound, .. }) if parameter.convention.is_none() => {
                    Some(bound)
                }
                _ => None,
            };
            if bare
                || bound.is_some()
                || self.metatype(
                    annotation.ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?,
                )?
            {
                // A method may add a bound to a parameter of its type: `copy(self ref, element has
                // Copy)`. It is no new parameter, and a call checks it against the receiver's type.
                if let Some(bound) = bound
                    && self.proof.receiver.is_some()
                    && let Some(existing) =
                        self.proof.generics.iter().position(|other| *other == name)
                {
                    self.proof.bounds.push((existing as u32, bound));
                    self.proof.added_bounds.push(name);
                    self.charge(1)?;
                    continue;
                }
                if let Some(bound) = bound {
                    self.proof
                        .bounds
                        .push((self.proof.generics.len() as u32, bound));
                }
                if self.proof.generics.contains(&name) || self.proof.names.contains(name) {
                    return Err(self.declared_twice(&parameter.name, None));
                }
                if passing != calls::Passing::Owner {
                    let detail = "a type parameter is a type, so it is not lent".to_owned();
                    let support =
                        explain::Support::Fix("write it without `ref` or `mut`".to_owned());
                    return Err(self.explain(
                        SourceCheckError::Unsupported,
                        SourceCheckCode::MisplacedBorrow,
                        detail,
                        support,
                    ));
                }
                self.proof.generics.push(name);
                self.charge(1)?;
                self.proof.parameter_roles.push(calls::Parameter::Type);
                self.proof.parameter_passing.push(passing);
                continue;
            }
            let annotation = annotation.ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
            let ty = self.annotation_type(annotation)?;
            let mut value = self.input_value(ty)?;
            value = self.requirements(annotation, name, value)?;
            if matches!(value.ty, SourceType::Integer { .. }) {
                value.integer_domain = Some((value.lower, value.upper));
            }
            self.set_passing(value, passing);
            if unnamed {
                self.proof.names.push((name, value));
            } else {
                self.insert(name, value)
                    .map_err(|error| self.parameter_again(error, binding, parameter))?;
            }
            if passing == calls::Passing::Mut {
                self.mark_assignable(name);
            }
            self.charge(2)?;
            let parameter_type = if matches!(ty, SourceType::Sum { .. }) {
                ty
            } else {
                value.ty
            };
            checked_parameters.push(parameter_type);
            self.proof
                .parameter_roles
                .push(calls::Parameter::Value(parameter_type));
            self.proof.parameter_passing.push(passing);
        }
        Ok(checked_parameters)
    }

    /// How a parameter takes its argument: an owner unless it writes `ref`, `mut`, or
    /// `end`. Group paths have no meaning here.
    fn parameter_passing(
        &mut self,
        written: Option<&Spanned<ParameterConvention>>,
    ) -> Result<calls::Passing> {
        let Some(convention) = written else {
            return Ok(calls::Passing::Owner);
        };
        let keyword = &convention.value.keyword;
        if convention.value.group.is_some() {
            return Err(self
                .miswritten(
                    SourceCheckError::Unsupported,
                    SourceCheckCode::NotSupported,
                    "naming where a borrow comes from is not supported",
                    "write only `ref` or `mut`",
                )
                .at(convention.span_id));
        }
        Ok(match keyword.value {
            Convention::Ref => calls::Passing::Ref,
            Convention::Mut => calls::Passing::Mut,
            Convention::End => calls::Passing::End,
        })
    }

    /// Mark the owner of a freshly bound parameter with how it was passed. Aliases share
    /// the owner, so they inherit the restriction.
    fn set_passing(&mut self, value: Value, passing: calls::Passing) {
        if let Some(owner) = value.owner {
            self.proof.owners[owner].passing = passing;
        }
    }

    /// Allow `::` to reassign `name`, which was just bound.
    pub(super) fn mark_assignable(&mut self, name: &'a str) {
        self.proof.assignable.insert(name);
    }

    fn insert(&mut self, name: &'a str, mut value: Value) -> Result<()> {
        self.proof.assignable.remove(name);
        self.charge(name.len() + 2)?;
        if self.proof.names.contains(name) {
            return Err(self.name_taken(name));
        }
        if self.proof.generics.contains(&name) {
            return Err(self.name_taken(name));
        }
        // A computed interval needs one identity at binding time, shared by all
        // subsequent aliases. Literal singletons keep their existing identity policy.
        // This does not infer any relation back to an expression's operands.
        if matches!(value.ty, SourceType::Integer { .. })
            && value.identity.is_none()
            && value.lower != value.upper
        {
            value.identity = self.fresh_value(value.ty)?.identity;
        }
        if let Some(owner) = value.owner
            && value.borrow.is_none()
        {
            self.charge_flow()?;
            self.obligate(owner);
        }
        self.proof.names.push((name, value));
        Ok(())
    }

    fn requirements(
        &mut self,
        annotation: &'a Spanned<Annotation>,
        subject: &'a str,
        value: Value,
    ) -> Result<Value> {
        if !matches!(
            annotation.value,
            Annotation::Domain { .. } | Annotation::Refined { .. }
        ) {
            return Ok(value);
        }
        self.charge_product(self.proof.names.len() + 1, 2)?;
        let mut names: Vec<_> = self.proof.names.iter().map(|(name, _)| *name).collect();
        // The parameter being declared is the subject of its own claims.
        names.push(subject);
        let mut values: Vec<_> = self.proof.names.iter().map(|(_, value)| *value).collect();
        let slot = values.len();
        values.push(value);
        let mut constraints = Vec::new();
        // A claim about a field of the subject (`buffer.length < cap`) reads the subject's type.
        self.proof.names.push((subject, value));
        let term = contracts::Term::Slot(slot);
        let compiled = self.compile_constraints(annotation, &term, &names, &mut constraints);
        self.proof.names.pop();
        compiled?;
        self.constraints(&constraints, &mut values, true)
            .map_err(|error| self.impossible(error, annotation, subject, value))?;
        Ok(values[slot])
    }

    /// What is claimed of the number parameter `name`, which is no value of the call: assumed of
    /// the number itself.
    fn number_requirements(
        &mut self,
        annotation: &'a Spanned<Annotation>,
        name: &'a str,
    ) -> Result<()> {
        let subject = self.number_term(name)?;
        self.charge_product(self.proof.names.len() + 1, 2)?;
        let names: Vec<_> = self.proof.names.iter().map(|(name, _)| *name).collect();
        let mut values: Vec<_> = self.proof.names.iter().map(|(_, value)| *value).collect();
        let mut constraints = Vec::new();
        self.compile_constraints(annotation, &subject, &names, &mut constraints)?;
        self.constraints(&constraints, &mut values, true)
    }

    fn bounds(&mut self, annotation: &'a Spanned<Annotation>) -> Result<Value> {
        let Annotation::Domain {
            is_keyword: None,
            domain,
        } = &annotation.value
        else {
            return Err(Flaw::unexplained(SourceCheckError::Unsupported));
        };
        let (lower, upper) = self.domain_bounds(domain)?;
        Ok(Value {
            lower,
            upper,
            identity: None,
            ty: SourceType::Integer { lower, upper },
            owner: None,
            available: true,
            sum: None,
            structural: None,
            integer_domain: Some((lower, upper)),
            affine: None,
            borrow: None,
        })
    }

    /// The bounds of a written `in L to U` with constant ends.
    pub(super) fn domain_bounds(
        &mut self,
        domain: &'a Spanned<TypeDomain>,
    ) -> Result<(I256, I256)> {
        // `in domain of Byte`: the range a declared domain holds. A bare `in Byte` is refused: a
        // domain is a value its range constrains, not a range.
        if let DomainBase::Expression(expression) = &domain.base.value {
            let scope = self.generic_scope();
            return match self.resolve_type(expression, &scope)? {
                SourceType::Integer { lower, upper } => Ok((lower, upper)),
                other if self.domain_bounds_of(other).is_some() => {
                    let detail = "a domain is a value its range constrains, not a range".to_owned();
                    Err(self.explain(
                        SourceCheckError::Type,
                        SourceCheckCode::InvalidRange,
                        detail,
                        explain::Support::Fix(
                            "write `in domain of` it for the range it holds".to_owned(),
                        ),
                    ))
                }
                _ => Err(self.range_wanted(SourceCheckError::Type, expression.span_id)),
            };
        }
        let DomainBase::Range { lower, upper, .. } = &domain.base.value else {
            return Err(self.range_wanted(SourceCheckError::Unsupported, domain.span_id));
        };
        let lower = self.expression(lower)?;
        let upper = self.expression(upper)?;
        self.scalar(lower)?;
        self.scalar(upper)?;
        if lower.identity.is_some()
            || upper.identity.is_some()
            || lower.lower != lower.upper
            || upper.lower != upper.upper
        {
            let detail = "the ends of a range are numbers known while compiling".to_owned();
            let support =
                explain::Support::Fix("use a number or a constant for each end".to_owned());
            return Err(self.explain(
                SourceCheckError::Unsupported,
                SourceCheckCode::NotAConstant,
                detail,
                support,
            ));
        }
        if lower.lower > upper.upper {
            let detail = format!(
                "no number is in {} to {}: the lower end is above the upper end",
                lower.lower, upper.upper
            );
            return Err(self
                .explain(
                    SourceCheckError::Type,
                    SourceCheckCode::EmptyRange,
                    detail,
                    explain::Support::Fix("write the smaller number first".to_owned()),
                )
                .at(domain.base.span_id));
        }
        Ok((lower.lower, upper.upper))
    }

    fn refinements(&mut self, annotation: &'a Spanned<Annotation>, value: Value) -> Result<()> {
        // `in 0 to 9 and < 5` and `Length and < 5` are claimed the same way.
        let refinements = match &annotation.value {
            Annotation::Domain { domain, .. } => &domain.refinements,
            Annotation::Refined {
                base: Some(_),
                refinements,
            } => refinements,
            _ => return Ok(()),
        };
        self.charge(refinements.len())?;
        for refinement in refinements {
            match &refinement.predicate.value {
                RefinementPredicate::ImplicitComparison { operator, right } => {
                    self.comparison(operator)?;
                    let limit = self.expression(right)?;
                    self.compare(operator.value, value, limit)
                        .map_err(|error| self.unproved_limit(error, operator, right, value))?;
                }
                RefinementPredicate::Expression(expression) => self.prove(expression, None)?,
                RefinementPredicate::ImplicitDomain(domain) => {
                    // `and in L to U` is `>= L` and `<= U` on the annotated value.
                    let DomainBase::Range { lower, upper, .. } = &domain.base.value else {
                        return Err(
                            self.range_wanted(SourceCheckError::Unsupported, domain.span_id)
                        );
                    };
                    let lower = self.expression(lower)?;
                    let upper = self.expression(upper)?;
                    self.compare(BinaryOperator::GreaterOrEqual, value, lower)
                        .and_then(|()| self.compare(BinaryOperator::LessOrEqual, value, upper))
                        .map_err(|error| self.not_within(error, value, lower, upper))?;
                }
            }
        }
        Ok(())
    }

    fn body(
        &mut self,
        expression: &'a Expression,
        expected: Option<SourceType>,
    ) -> Result<Option<Value>> {
        self.liveness.prepare(expression);
        let root = Self::lend_task(expression, expected, self.proof.result_borrow);
        let value = self.evaluate_from(root, expected)?;
        if value.ty == SourceType::Unit {
            Ok(None)
        } else {
            Ok(Some(value))
        }
    }

    /// A local's declared type, and the borrow it holds when its type is written `ref T` /
    /// `mut T`.
    fn local_type(
        &mut self,
        local: &'a Binding,
    ) -> Result<(Option<SourceType>, Option<BorrowKind>)> {
        self.plain(local)?;
        if local.parameters.is_some() || local.contract.is_some() {
            let function = local.parameters.is_some();
            let detail = if function {
                "a function cannot be declared inside another"
            } else {
                "a local makes no claims of its own"
            };
            let fix = if function {
                "declare it outside this function"
            } else {
                "remove its `where`"
            };
            let support = explain::Support::Fix(fix.to_owned());
            return Err(self.explain(
                SourceCheckError::Unsupported,
                if function {
                    SourceCheckCode::NestedFunction
                } else {
                    SourceCheckCode::UnsupportedClaim
                },
                detail.to_owned(),
                support,
            ));
        }
        self.name(&local.name)?;
        let body = local
            .value
            .as_ref()
            .ok_or_else(|| self.without_value(local))?;
        let Some(annotation) = &local.annotation else {
            return Ok((None, None));
        };
        if let Some((ty, kind)) = self.borrow_annotation(annotation, true)? {
            self.bound_as_borrow(
                &local.name.value,
                kind,
                body.operator.value,
                Some(annotation.span_id),
                &body.expression,
            )?;
            return Ok((Some(ty), Some(kind)));
        }
        Ok((Some(self.annotation_type(annotation)?), None))
    }

    fn expression(&mut self, root: &'a Expression) -> Result<Value> {
        self.charge(1)?;
        let mut tasks = vec![(root, false)];
        let mut values: Vec<Value> = Vec::new();
        while let Some((expression, visited)) = tasks.pop() {
            self.charge(1)?;
            match &expression.value {
                Expr::Name(name) => {
                    values.push(self.local(name, expression.span_id)?);
                }
                Expr::Literal(LiteralKind::Integer, _) => {
                    let text = literal_spelling(expression)?;
                    let number = self.integer(text, false)?;
                    values.push(Value::integer(number, number));
                }
                Expr::Group(child) => {
                    self.charge(1)?;
                    tasks.push((child, false));
                }
                Expr::Unary { operator, operand } => {
                    self.unary(operator, UnaryOperator::Negate)?;
                    if let Expr::Literal(LiteralKind::Integer, _) = operand.value {
                        let text = literal_spelling(operand)?;
                        let number = self.integer(text, true)?;
                        values.push(Value::integer(number, number));
                    } else if !visited {
                        self.charge(2)?;
                        tasks.push((expression, true));
                        tasks.push((operand, false));
                    } else {
                        let value = values
                            .pop()
                            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
                        self.scalar(value)?;
                        let lower = value
                            .upper
                            .checked_neg()
                            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Overflow))?;
                        let upper = value
                            .lower
                            .checked_neg()
                            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Overflow))?;
                        values.push(Value::integer(lower, upper));
                    }
                }
                Expr::Member { base, name } => {
                    values.push(self.projection(base, name)?);
                }
                // `piece.start + 1` in a claim: `+ - *` over numbers, related to their operands.
                Expr::Binary {
                    left,
                    operator,
                    right,
                } if CheckedArithmetic::from_operator(operator.value).is_some() => {
                    if visited {
                        let right = values
                            .pop()
                            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
                        let left = values
                            .pop()
                            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
                        let left = self.open_number(left)?;
                        let right = self.open_number(right)?;
                        let arithmetic = CheckedArithmetic::from_operator(operator.value)
                            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
                        values.push(self.arithmetic(arithmetic, left, right)?);
                    } else {
                        self.charge(3)?;
                        tasks.push((expression, true));
                        tasks.push((right, false));
                        tasks.push((left, false));
                    }
                }
                Expr::Select(select) => {
                    if visited {
                        let index = values
                            .pop()
                            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))?;
                        values.push(self.array_select(select, index)?);
                    } else {
                        self.charge(2)?;
                        tasks.push((expression, true));
                        tasks.push((&select.index, false));
                    }
                }
                Expr::NumericSelect(select) => {
                    let index = self.numeric_select_index(select)?;
                    values.push(self.position_select(&select.base, index)?);
                }
                _ => {
                    let detail =
                        "this is not something a claim or a range can be written with".to_owned();
                    let support = explain::Support::Fix(
                        "use names, fields, numbers and `+`, `-`, `*`".to_owned(),
                    );
                    return Err(self.explain(
                        SourceCheckError::Unsupported,
                        SourceCheckCode::UnsupportedClaim,
                        detail,
                        support,
                    ));
                }
            }
        }
        values
            .pop()
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Malformed))
    }

    fn local(&mut self, name: &str, span: SpanId) -> Result<Value> {
        self.charge(name.len())?;
        if let Some(number) = self.number_value(name) {
            return self.scalar_facts(number);
        }
        let Some(index) = self.local_position(name)? else {
            // Not a local: a module constant is a number known now.
            let value = self.constant_number(name, span)?;
            return self.scalar_facts(Value::integer(value, value));
        };
        let value = self.proof.names[index].1;
        self.array_complete(value)?;
        if value.borrow.is_some() {
            if let Some(taken) = self.empty_handle(name, index)? {
                return self.scalar_facts(taken);
            }
            // A handle is a borrow: reading it copies what it may copy and moves nothing.
            let copy = self.handle_read(value)?;
            return self.scalar_facts(copy);
        }
        if let Some(owner) = value.owner {
            self.charge_flow()?;
            // Moving or ending the local while a loan on it is live is refused.
            if self.proof.owners[owner].unrestricted {
                self.read_guard(value)?;
            } else {
                self.move_guard(value, name)?;
            }
            // A borrow may be read only by copying: moving, ending or returning it is the
            // owner's right, never the borrower's.
            // An exclusive borrow may be emptied for a moment: the value is moved out here and
            // the place is owed a new one before the function leaves or uses it again.
            if self.proof.owners[owner].passing == calls::Passing::Ref
                && !self.proof.owners[owner].unrestricted
            {
                return Err(self.only_lent(name));
            }
            // Reading an unrestricted value copies it; the binding stays available.
            if !self.proof.owners[owner].unrestricted {
                if !value.available {
                    return Err(self.already_moved(name));
                }
                self.mark_moved(index, Some(span));
                self.proof.owners[owner].owed.live = false;
                // What leaves an exclusive borrow is owned by whoever took it: the borrowed
                // place keeps its own record, empty, and the value gets a fresh obligation.
                if self.proof.owners[owner].passing == calls::Passing::Mut {
                    let taken = self.clone_owner(owner)?;
                    self.proof.owners[taken].passing = calls::Passing::Owner;
                    if matches!(value.ty, SourceType::Generic { .. }) {
                        self.proof.owners[taken].owed.drained = true;
                    }
                    return self.scalar_facts(Value {
                        owner: Some(taken),
                        ..value
                    });
                }
            }
        }
        self.scalar_facts(value)
    }

    fn local_position(&mut self, name: &str) -> Result<Option<usize>> {
        self.charge(name.len() + 1)?;
        Ok(self.proof.names.position(name))
    }

    fn integer(&mut self, text: &str, negative: bool) -> Result<I256> {
        self.charge(text.len())?;
        let value = decode_integer_accumulator(text).map_err(|error| {
            let (code, detail, fix) = match error.kind {
                SourceCheckError::Overflow => (
                    SourceCheckCode::NumberTooLarge,
                    "this number is too large for the compiler to work with",
                    "use a smaller number",
                ),
                _ => (
                    SourceCheckCode::MalformedNumber,
                    "this number is not written as the language has it",
                    "put each `_` between two digits, as in `1_000`",
                ),
            };
            let support = explain::Support::Fix(fix.to_owned());
            self.explain(error.kind, code, detail.to_owned(), support)
        })?;
        if negative {
            Ok(value)
        } else {
            value.checked_neg().ok_or_else(|| {
                let detail = "this number is too large for the compiler to work with".to_owned();
                let support = explain::Support::Fix("use a smaller number".to_owned());
                self.explain(
                    SourceCheckError::Overflow,
                    SourceCheckCode::NumberTooLarge,
                    detail,
                    support,
                )
            })
        }
    }

    fn prove(&mut self, root: &'a Expression, binding: Option<&'a Binding>) -> Result<()> {
        self.charge(1)?;
        let mut pending = vec![root];
        while let Some(expression) = pending.pop() {
            match &expression.value {
                Expr::Group(child) => {
                    self.charge(1)?;
                    pending.push(child);
                }
                Expr::Binary {
                    left,
                    operator,
                    right,
                } => {
                    self.comparison(operator)?;
                    if operator.value == BinaryOperator::And {
                        self.charge(2)?;
                        pending.push(right);
                        pending.push(left);
                    } else {
                        let known = (self.expression(left)?, self.expression(right)?);
                        self.compare(operator.value, known.0, known.1)
                            .map_err(|error| {
                                self.unproved_claim(error, expression, known, binding)
                            })?;
                    }
                }
                _ => {
                    return Err(
                        self.claim_wanted(SourceCheckError::Unsupported, expression.span_id)
                    );
                }
            }
        }
        Ok(())
    }

    fn compare(&mut self, operator: BinaryOperator, left: Value, right: Value) -> Result<()> {
        // A claim over a field of a domain type speaks of the number the domain holds.
        let left = self.domain_number(left)?;
        let right = self.domain_number(right)?;
        let left = self.scalar_facts(left)?;
        let right = self.scalar_facts(right)?;
        self.scalar(left)?;
        self.scalar(right)?;
        if let (Some(left), Some(right)) = (left.identity, right.identity)
            && (self.entails(operator, left, right)?
                || self.linear_entails(operator, left, right)?)
        {
            return Ok(());
        }
        // Against a constant, the interval the relations imply is the one to compare.
        let tighten = |checker: &mut Self, mut value: Value| -> Result<Value> {
            if let Some(identity) = value.identity
                && let Some((lower, upper)) = checker.linear_bounds(identity)?
            {
                value.lower = value.lower.max(lower);
                value.upper = value.upper.min(upper);
            }
            Ok(value)
        };
        let (left, right) = if left.identity.is_some() != right.identity.is_some() {
            (tighten(self, left)?, tighten(self, right)?)
        } else {
            (left, right)
        };
        let identical = left.identity.is_some() && left.identity == right.identity;
        let valid = match operator {
            BinaryOperator::Equal => {
                identical
                    || (left.lower == left.upper
                        && left.lower == right.lower
                        && right.lower == right.upper)
            }
            BinaryOperator::Less => left.upper < right.lower,
            BinaryOperator::LessOrEqual => identical || left.upper <= right.lower,
            BinaryOperator::Greater => left.lower > right.upper,
            BinaryOperator::GreaterOrEqual => identical || left.lower >= right.upper,
            _ => return Err(Flaw::unexplained(SourceCheckError::Unsupported)),
        };
        if valid {
            Ok(())
        } else {
            Err(Flaw::unexplained(SourceCheckError::Unproved))
        }
    }
}

impl Checker<'_> {
    /// Count one conversion of the world being checked, at the expression being evaluated: the
    /// recording holds each conversion site once, and worlds that run the same site make the same
    /// conversion there, whatever outcome a callee gave to get them there.
    pub(super) fn count_conversion(&mut self) {
        self.conversions_checked += 1;
        let site = self.visiting;
        let nth = match self.world_sites.iter_mut().find(|(at, _)| *at == site) {
            Some((_, count)) => {
                *count += 1;
                *count - 1
            }
            None => {
                self.world_sites.push((site, 1));
                0
            }
        };
        self.conversion_events.push((site, nth));
    }
}

fn prepay(remaining: &mut u32, amount: usize) -> Result<()> {
    let amount = u32::try_from(amount).map_err(|_| Flaw::unexplained(SourceCheckError::Budget))?;
    *remaining = remaining
        .checked_sub(amount)
        .ok_or_else(|| Flaw::unexplained(SourceCheckError::Budget))?;
    Ok(())
}
