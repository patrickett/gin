//! Checks Gin source modules and records typed bodies, ownership effects and call summaries.
//!
//! [`check_file`] checks a source file; [`check_module`] checks a module with dependencies.

mod concrete;
pub use concrete::ConcreteType;
mod model;
pub mod run;
pub mod source_check;
pub use source_check::layout_queries::{
    MemoryPlace, RecordMemoryLayout, SumEncoding, SumMemoryLayout, ValueRun, arithmetic_type,
    integer_node, layout_in_file, record_layout_in_file, sum_layout_in_file, sum_members_in_file,
};
pub use source_check::origins::origins;
pub use source_check::regions;

pub use interface_codec::{Expectation as ArtifactExpectation, ModuleId};
pub use model::Limits;
pub use source_check::flat_element;
pub use source_check::{
    AggregateKind, ArtifactError, ArtifactIdentity, ArtifactReader, BodyDecline, BodyResolver,
    BorrowKind, Borrowing, Capability, CheckedArithmetic, CheckedSourceAggregate,
    CheckedSourceBody, CheckedSourceBodyExpr, CheckedSourceBodyKind, CheckedSourceCallee,
    CheckedSourceField, CheckedSourceFile, CheckedSourceFunction, CheckedSourceInstance,
    CheckedSourceInstanceHead, CheckedSourceLoopCarry, CheckedSourceMatchArm, CheckedSourceModule,
    Classification, Compatibility, DeclineKind, Discriminant, DomainClaim, Evaluated, Exact,
    FOLD_DEPTH, FOLD_FUEL, InfixOperator, ItemChange, Length, MachineCode, MatchRegion,
    NUMBER_CASE, NUMBER_SUFFIX, SelectRegion, SourceCheckError, SourceCheckFailure,
    SourceCheckNote, SourceCheckNoteKind, SourceFact, SourceType, apply, artifact_tag_name,
    check_file, check_file_diagnostic, check_module, check_module_diagnostic, check_module_files,
    check_module_files_diagnostic, classify_artifacts, classify_targets, compare, constant_numbers,
    dump_artifact, evaluate_body, evaluate_value, evaluate_value_with, exact_binary, interval,
    show_type, wrap_into, write_artifact,
};
