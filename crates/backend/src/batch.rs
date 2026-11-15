use crate::emit::codegen_internal;
use crate::{NativeCompiler, Profile};
use diagnostic::Diagnostic;
use std::path::Path;

const MODULES_PER_BATCH_MAX: usize = 32;
const COMPILER_WORKERS_MAX: usize = 4;
const SPLIT_MARKER: &str = "// gin-native-module-boundary";

impl NativeCompiler {
    pub fn native_from_mlir_texts(
        &self,
        modules: &[(&str, &Path)],
        profile: Profile,
        fast: bool,
        target: Option<&str>,
    ) -> (bool, Vec<Diagnostic>) {
        let _profile = compiler_profile::span(compiler_profile::Phase::NativeEmission);
        let mut symptoms = Vec::new();
        let destinations: std::collections::BTreeSet<_> =
            modules.iter().map(|(_, path)| path).collect();
        if destinations.len() != modules.len() {
            symptoms.push(codegen_internal("object output paths must be distinct"));
            return (false, symptoms);
        }
        for batch in modules.chunks(MODULES_PER_BATCH_MAX) {
            let prepared: Option<Vec<_>> = batch
                .iter()
                .map(|(text, _)| self.prepare_mlir_text(text, profile, fast, &mut symptoms))
                .collect();
            let Some(prepared) = prepared else {
                return (false, symptoms);
            };
            let Some(translated) = self.translate_batch(&prepared, &mut symptoms) else {
                return (false, symptoms);
            };
            if !compile_batch(&translated, batch, profile, fast, target, &mut symptoms) {
                return (false, symptoms);
            }
        }
        (true, symptoms)
    }

    fn translate_batch(
        &self,
        modules: &[String],
        symptoms: &mut Vec<Diagnostic>,
    ) -> Option<Vec<String>> {
        assert!(!modules.is_empty());
        assert!(modules.len() <= MODULES_PER_BATCH_MAX);
        let _profile = compiler_profile::span(compiler_profile::Phase::LlvmLowering);
        if modules.len() == 1 || modules.iter().any(|text| text.contains(SPLIT_MARKER)) {
            return modules
                .iter()
                .map(|text| self.mlir_to_llvm_ir(text, None, symptoms))
                .collect();
        }
        let separator = format!("\n{SPLIT_MARKER}\n");
        let input = modules.join(&separator);
        let output = self.mlir_to_llvm_ir(&input, Some(SPLIT_MARKER), symptoms)?;
        let translated: Vec<_> = output.split(&separator).map(str::to_owned).collect();
        if translated.len() != modules.len() {
            symptoms.push(codegen_internal(format!(
                "mlir-translate returned {} modules for {} inputs",
                translated.len(),
                modules.len()
            )));
            return None;
        }
        Some(translated)
    }
}

fn compile_batch(
    translated: &[String],
    modules: &[(&str, &Path)],
    profile: Profile,
    fast: bool,
    target: Option<&str>,
    symptoms: &mut Vec<Diagnostic>,
) -> bool {
    assert_eq!(translated.len(), modules.len());
    assert!(modules.len() <= MODULES_PER_BATCH_MAX);
    let workers = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(COMPILER_WORKERS_MAX)
        .min(modules.len());
    let context = compiler_profile::Context::current();
    let results = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|worker| {
                let context = context.clone();
                scope.spawn(move || {
                    let _context = context.as_ref().map(compiler_profile::Context::enter);
                    (worker..modules.len())
                        .step_by(workers)
                        .map(|index| {
                            let _profile =
                                compiler_profile::span(compiler_profile::Phase::ObjectEmission);
                            let mut symptoms = Vec::new();
                            let emitted = NativeCompiler::compile_llvm_ir_to_object(
                                &translated[index],
                                modules[index].1,
                                profile,
                                fast,
                                target,
                                &mut symptoms,
                            );
                            (index, emitted, symptoms)
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        let mut results: Vec<_> = handles
            .into_iter()
            .flat_map(|handle| {
                handle
                    .join()
                    .expect("object compiler worker must not panic")
            })
            .collect();
        results.sort_by_key(|(index, _, _)| *index);
        results
    });
    let mut emitted = true;
    for (_, success, diagnostics) in results {
        emitted &= success;
        symptoms.extend(diagnostics);
    }
    emitted
}
