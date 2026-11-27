//! Checks Gin source modules and records typed bodies, ownership effects and call summaries.
//!
//! [`check_file`] checks a source file; [`check_module`] checks a module with dependencies.

mod model;
pub mod run;
pub mod source_check;
pub use source_check::layout_queries::{
    MemoryPlace, RecordMemoryLayout, SumEncoding, SumMemoryLayout, ValueRun, arithmetic_type,
    integer_node, layout_in_file, record_layout_in_file, sum_layout_in_file, sum_members_in_file,
};
pub use source_check::regions;

pub use interface_codec::{Expectation as ArtifactExpectation, ModuleId};
pub use model::{Limits, SUPPORTED_TARGETS, register_bits, supported};
pub use source_check::{
    AggregateKind, ArtifactError, ArtifactIdentity, ArtifactReader, BodyDecline, BodyResolver,
    BorrowKind, Borrowing, Capability, CheckedArithmetic, CheckedSourceAggregate,
    CheckedSourceBody, CheckedSourceBodyExpr, CheckedSourceBodyKind, CheckedSourceCallee,
    CheckedSourceField, CheckedSourceFile, CheckedSourceFunction, CheckedSourceInstance,
    CheckedSourceInstanceHead, CheckedSourceLoopCarry, CheckedSourceMatchArm, CheckedSourceModule,
    Classification, Compatibility, DeclineKind, Discriminant, DomainClaim, Evaluated, Exact,
    FOLD_DEPTH, InfixOperator, ItemChange, MatchRegion, MemoryOp, SelectRegion, SourceCheckError,
    SourceCheckFailure, SourceCheckNote, SourceCheckNoteKind, SourceFact, SourceType, apply,
    artifact_tag_name, check_file, check_file_diagnostic, check_module, check_module_diagnostic,
    check_module_files, check_module_files_diagnostic, classify_artifacts, classify_targets,
    compare, dump_artifact, evaluate_body, evaluate_value, evaluate_value_with, exact_binary,
    interval, wrap_into, write_artifact,
};
pub use target_lexicon::Triple;
