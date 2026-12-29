use crate::emit::{codegen_internal, write_object};
use crate::llvm::LlvmModule;
use crate::{NativeCompiler, Profile};
use diagnostic::Diagnostic;
use std::path::Path;

const MODULES_PER_BATCH_MAX: usize = 32;
const COMPILER_WORKERS_MAX: usize = 4;
/// LLVM's passes recurse over a function, so a worker gets more than a thread has by default.
const WORKER_STACK_BYTES: usize = 16 * 1024 * 1024;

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
            let lowered: Option<Vec<_>> = batch
                .iter()
                .map(|(text, _)| self.lower_text(text, profile, fast, &mut symptoms))
                .collect();
            let Some(lowered) = lowered else {
                return (false, symptoms);
            };
            if !compile_batch(lowered, batch, profile, fast, target, &mut symptoms) {
                return (false, symptoms);
            }
        }
        (true, symptoms)
    }
}

/// Each worker takes every `workers`th module.
fn compile_batch(
    lowered: Vec<LlvmModule>,
    modules: &[(&str, &Path)],
    profile: Profile,
    fast: bool,
    target: Option<&str>,
    symptoms: &mut Vec<Diagnostic>,
) -> bool {
    assert_eq!(lowered.len(), modules.len());
    assert!(modules.len() <= MODULES_PER_BATCH_MAX);
    let workers = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(COMPILER_WORKERS_MAX)
        .min(modules.len());
    let mut shares: Vec<Vec<_>> = (0..workers).map(|_| Vec::new()).collect();
    for (index, module) in lowered.into_iter().enumerate() {
        shares[index % workers].push((index, module));
    }
    let context = compiler_profile::Context::current();
    let mut failures: Vec<_> = std::thread::scope(|scope| {
        let handles: Vec<_> = shares
            .into_iter()
            .map(|share| {
                let context = context.clone();
                let worker = std::thread::Builder::new().stack_size(WORKER_STACK_BYTES);
                let compile = move || {
                    let _context = context.as_ref().map(compiler_profile::Context::enter);
                    share
                        .into_iter()
                        .filter_map(|(index, module)| {
                            let _profile =
                                compiler_profile::span(compiler_profile::Phase::ObjectEmission);
                            write_object(module, modules[index].1, profile, fast, target)
                                .err()
                                .map(|failure| (index, failure))
                        })
                        .collect::<Vec<_>>()
                };
                worker
                    .spawn_scoped(scope, compile)
                    .expect("a compiler worker starts")
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|handle| {
                handle
                    .join()
                    .expect("object compiler worker must not panic")
            })
            .collect()
    });
    failures.sort_by_key(|(index, _)| *index);
    let emitted = failures.is_empty();
    symptoms.extend(failures.into_iter().map(|(_, failure)| failure));
    emitted
}
