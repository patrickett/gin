mod build_new;
mod build_output;
pub mod cli;
pub mod compile;
pub mod explain;
mod pipeline;
pub mod reporting;

/// The MLIR text of each capsule as the compiler lowers a package's modules (`root` is the
/// program, the others libraries), for tests that make capsules another way, such as reading
/// them back from interface artifacts.
#[doc(hidden)]
pub fn lower_capsules(
    capsules: &[&typecheck::CheckedSourceModule],
    root: usize,
) -> Result<Vec<(String, String)>, String> {
    build_new::lower_capsules(capsules, Some(root))
        .map(|lowered| lowered.texts)
        .map_err(|error| error.to_string())
}
