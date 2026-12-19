//! Lowering from the checker's recorded bodies to MLIR text. It fails closed: a construct it has
//! no lowering for is an error, never a fallback.
//!
//! One Gin module lowers to one MLIR module. A call into another Gin module becomes a
//! `func.call` to a module-qualified symbol plus a private declaration, so modules lower
//! independently and are joined at link time.
//!
//! A named domain holds exactly one integer, so a domain value lowers to that integer:
//! building one and reading its integer are both the identity, and only reducing into a
//! wrapping domain emits arithmetic. Machine code is a function whose body is its bytes, called
//! like any other: the compiler knows no instruction or register.

mod arithmetic;
mod calls;
mod function;
mod loops;
mod memory;
mod nodes;
mod scopes;
mod unions;
mod wide;

use arithmetic::*;
use function::*;
use memory::*;
use nodes::*;
use scopes::Scopes;
use wide::*;

use analysis::Facts;
use analysis::branches::{branch_arms, holding_probability};
use analysis::mono::{self, MonoLimits, Program};
use analysis::purity::Purity;
use analysis::registers::{
    Held, REGISTER_LIMIT, SumForm, WHOLE, fits_i64, fits_register, fits_u64, fits_wide, is_wide,
};
use num_traits::ToPrimitive;
use std::collections::BTreeSet;
use typecheck::{
    AggregateKind, CheckedArithmetic, CheckedSourceBody, CheckedSourceBodyKind,
    CheckedSourceCallee, CheckedSourceFile, CheckedSourceFunction, CheckedSourceInstanceHead,
    CheckedSourceModule, FOLD_DEPTH, FOLD_FUEL, SourceType,
    run::{Interpreter, Limits, Modules, Source, Value},
};

#[derive(Debug, thiserror::Error)]
pub enum LowerError {
    #[error("no executable body was recorded for {0}")]
    MissingBody(String),
    #[error("lowering `{function}` hit an unsupported construct")]
    Unsupported { function: String },
    #[error("emitted MLIR failed to verify: {0}")]
    InvalidMlir(String),
    #[error("{0}")]
    Instantiation(#[from] mono::MonoError),
    #[error("{0}")]
    Generic(String),
}

/// A single file has no module name, so its symbols stay bare.
pub fn lower_file(file: &CheckedSourceFile) -> Result<String, LowerError> {
    lower_checked(&Program::new([]), "", file, &[], &BTreeSet::new(), None)
}

/// As `lower_program`, for a library module of an executable: a function that cannot be
/// lowered is left out and listed, to fail the build only if the program calls it.
pub fn lower_library(
    program: &Program<'_>,
    module: &CheckedSourceModule,
    skipped: &mut Vec<Skipped>,
) -> Result<String, LowerError> {
    let dependencies = program.dependencies(module);
    if !mono::needs_world(module) {
        return lower_checked_tolerating(
            program,
            module.name(),
            module.checked(),
            &dependencies,
            &BTreeSet::new(),
            None,
            Some(skipped),
        );
    }
    let world = mono::World::build(program, module, MonoLimits::default())?;
    lower_checked_tolerating(
        program,
        module.name(),
        &world.file,
        &dependencies,
        &world.external,
        Some(&world),
        Some(skipped),
    )
}

/// Lower `module` with every module of the build in view, so that what it instantiates from
/// the generic functions of any of them can be found.
pub fn lower_program(
    program: &Program<'_>,
    module: &CheckedSourceModule,
) -> Result<String, LowerError> {
    let dependencies = program.dependencies(module);
    if !mono::needs_world(module) {
        return lower_checked(
            program,
            module.name(),
            module.checked(),
            &dependencies,
            &BTreeSet::new(),
            None,
        );
    }
    let world = mono::World::build(program, module, MonoLimits::default())?;
    lower_checked(
        program,
        module.name(),
        &world.file,
        &dependencies,
        &world.external,
        Some(&world),
    )
}

struct Context<'a> {
    module: &'a str,
    /// What is known of the file; its methods answer for this context too.
    facts: Facts<'a>,
    /// Functions of `file` that another module defines and this one only calls.
    externals: &'a BTreeSet<usize>,
    /// Text literals used at run time, by content: one read-only global each, per module.
    texts: std::cell::RefCell<Vec<Vec<u8>>>,
    /// Stack slots of the function being lowered: `llvm.alloca`s that go in its entry block.
    slots: std::cell::RefCell<Vec<String>>,
    /// The alias scopes of the function being lowered: what LLVM is told about its arrays.
    scopes: std::cell::RefCell<Scopes>,
    /// How each register of each parameter of the function being lowered is passed, as
    /// [`Facts::passed_registers`] says.
    passed: std::cell::RefCell<Vec<Vec<Option<Held>>>>,
}

impl<'a> std::ops::Deref for Context<'a> {
    type Target = Facts<'a>;

    fn deref(&self) -> &Facts<'a> {
        &self.facts
    }
}

/// A function this module calls but does not define.
struct Declaration {
    symbol: String,
    /// The attributes of its definition, which another module declares it with too.
    attributes: String,
    /// How each register it takes is passed, as [`Facts::passed_registers`] says.
    parameters: Vec<Option<Held>>,
    /// How each register it gives back is passed.
    results: Vec<Option<Held>>,
}

fn lower_checked(
    program: &Program<'_>,
    module: &str,
    file: &CheckedSourceFile,
    dependencies: &[&CheckedSourceModule],
    externals: &BTreeSet<usize>,
    world: Option<&mono::World<'_>>,
) -> Result<String, LowerError> {
    lower_checked_tolerating(program, module, file, dependencies, externals, world, None)
}

/// A function that could not be lowered, by symbol, and why. A library module of an executable
/// may hold functions the program never calls; they are left out, and the build fails only if
/// some module calls one.
pub struct Skipped {
    pub symbol: String,
    pub error: String,
}

/// Why function `index` of `module` cannot be compiled, when the program is why: it takes nothing
/// and its run stops, or it makes a call whose arguments are all known and whose run stops. Such
/// a value is worked out from text, which has no machine form to fall back on.
fn without_value(program: &Program<'_>, module: &str, index: usize) -> Option<LowerError> {
    let modules = program.modules();
    let at = modules.iter().position(|known| known.name() == module)?;
    let file = modules[at].checked();
    let function = file.functions.get(index)?;
    if !function.type_parameters.is_empty() {
        return None;
    }
    let source = || Modules::new(modules.iter().copied());
    let limits = Limits {
        fuel: FOLD_FUEL,
        calls: FOLD_DEPTH + 1,
    };
    let stops = |callee, arguments| {
        Interpreter::over(source(), limits)
            .invoke(callee, Vec::new(), arguments)
            .err()?
            .reason()
    };
    let reason = if function.parameters.is_empty() {
        stops((at, index), Vec::new())
    } else {
        let body = file.bodies.get(index)?.as_ref()?;
        body.expressions.iter().find_map(|node| {
            let CheckedSourceBodyKind::Call {
                callee,
                arguments,
                type_arguments,
            } = &node.kind
            else {
                return None;
            };
            if !type_arguments.is_empty() {
                return None;
            }
            let known = arguments
                .iter()
                .map(
                    |argument| match &body.expressions.get(*argument as usize)?.kind {
                        CheckedSourceBodyKind::Integer(value) => Some(Value::Integer(*value)),
                        CheckedSourceBodyKind::Text(text) => Some(Value::Text(text.clone())),
                        _ => None,
                    },
                )
                .collect::<Option<Vec<_>>>()?;
            let callee = source().resolve((at, index), *callee)?;
            stops(callee, known)
        })
    }?;
    Some(LowerError::Generic(format!(
        "`{}` cannot be compiled: {reason}",
        function.name
    )))
}

fn lower_checked_tolerating(
    program: &Program<'_>,
    module: &str,
    file: &CheckedSourceFile,
    dependencies: &[&CheckedSourceModule],
    externals: &BTreeSet<usize>,
    world: Option<&mono::World<'_>>,
    mut skipped: Option<&mut Vec<Skipped>>,
) -> Result<String, LowerError> {
    assert_eq!(file.functions.len(), file.bodies.len());
    let context = Context {
        module,
        facts: Facts {
            file,
            dependencies,
            world: world.is_some(),
        },
        externals,
        texts: std::cell::RefCell::new(Vec::new()),
        slots: std::cell::RefCell::new(Vec::new()),
        scopes: std::cell::RefCell::new(Scopes::default()),
        passed: std::cell::RefCell::new(Vec::new()),
    };
    if let Some(entry) = file.entry
        && file
            .functions
            .get(entry as usize)
            .is_some_and(|f| !f.type_parameters.is_empty())
    {
        return Err(LowerError::Generic(
            "a generic function cannot be the `#entry`: it has no type arguments to be given"
                .to_owned(),
        ));
    }
    // Say which instance does not fit before any function that merely calls it fails.
    if let Some(world) = world {
        for index in (0..file.functions.len()).filter(|index| world.is_instance(*index)) {
            context.check_instance_fits(world, index)?;
        }
    }
    let mut declarations = Vec::new();
    let mut pieces: Vec<(String, String)> = Vec::new();
    for (index, function) in file.functions.iter().enumerate() {
        // Code is defined by the object file it worked out, which the linker is given. A
        // function of text is only ever run by the compiler, so it has no machine form. A
        // template is lowered once per instance, and a stub is defined by its own module.
        if compile_time_only(file, function)
            || !function.type_parameters.is_empty()
            || externals.contains(&index)
        {
            continue;
        }

        let lowered = match file.bodies[index].as_ref() {
            None => Err(LowerError::MissingBody(
                match file.declines.iter().find(|(at, _)| *at as usize == index) {
                    Some((_, decline)) => format!(
                        "`{}` (the recorder declined {}{})",
                        function.name,
                        decline.construct,
                        decline
                            .span
                            .map(|span| format!(" at bytes {}..{}", span.start(), span.end()))
                            .unwrap_or_default()
                    ),
                    None => format!("`{}`", function.name),
                },
            )),
            Some(body) => context
                .lower_function(function, body, &mut declarations)
                .map_err(|error| match error {
                    LowerError::Unsupported { .. } => {
                        without_value(program, module, index).unwrap_or(error)
                    }
                    _ => error,
                }),
        };
        match (lowered, skipped.as_deref_mut()) {
            (Ok(lowered), _) => pieces.push((context.symbol(&function.name), lowered)),
            (Err(error), None) => return Err(error),
            (Err(error), Some(skipped)) => skipped.push(Skipped {
                symbol: context.symbol(&function.name),
                error: error.to_string(),
            }),
        }
    }
    // A function that calls a left-out one is left out too, to a fixed point: only what the
    // program calls must lower, and a caller that is itself never called is not one of those.
    if let Some(skipped) = skipped {
        loop {
            let position = pieces.iter().position(|(_, lowered)| {
                skipped
                    .iter()
                    .any(|left_out| lowered.contains(&format!("{}(", left_out.symbol)))
            });
            let Some(position) = position else { break };
            let (symbol, lowered) = pieces.remove(position);
            let cause = skipped
                .iter()
                .find(|left_out| lowered.contains(&format!("{}(", left_out.symbol)))
                .map(|left_out| left_out.error.clone())
                .unwrap_or_default();
            skipped.push(Skipped {
                symbol,
                error: cause,
            });
        }
    }
    let text: String = pieces.iter().map(|(_, lowered)| lowered.as_str()).collect();
    let mut output = String::from("module {\n");
    for (index, bytes) in context.texts.borrow().iter().enumerate() {
        let written: String = bytes.iter().map(|byte| format!("\\{byte:02X}")).collect();
        output.push_str(&format!(
            "  llvm.mlir.global private constant @gin.text.{index}(\"{written}\") {{addr_space = 0 : i32}} : !llvm.array<{} x i8>\n",
            bytes.len()
        ));
    }
    // A copy may call functions of its module this one does not: each is copied or declared too.
    let mut next = 0;
    while let Some(declaration) = declarations.get(next) {
        match context.inline_copy(declaration) {
            Some((copy, needed)) => {
                output.push_str(&copy);
                for called in needed {
                    if !declarations
                        .iter()
                        .any(|known| known.symbol == called.symbol)
                    {
                        declarations.push(called);
                    }
                }
            }
            None => output.push_str(&declare(declaration)),
        }
        next += 1;
    }
    output.push_str(&text);
    output.push_str("}\n");
    verify_mlir(&output)?;
    Ok(output)
}

/// `value` held in `bits` bits, read as signed: an unsigned value past the signed range keeps
/// its bit pattern.
fn register_bits(value: i128, bits: u32) -> Option<i64> {
    let half = 1i128 << (bits - 1);
    if (-half..half).contains(&value) {
        return i64::try_from(value).ok();
    }
    (0..2 * half)
        .contains(&value)
        .then(|| i64::try_from(value - 2 * half).ok())
        .flatten()
}

fn verify_mlir(text: &str) -> Result<(), LowerError> {
    // A developer aid: the text that failed to parse or verify, to read the line a message names.
    let dump = std::env::var_os("GIN_DUMP_MLIR");
    let context = backend::NativeCompiler::create_context();
    let module = melior::ir::Module::parse(&context, text).ok_or_else(|| {
        if let Some(path) = &dump {
            let _ = std::fs::write(path, text);
        }
        LowerError::InvalidMlir("parse failed".to_string())
    })?;
    use melior::ir::operation::OperationLike;
    if !module.as_operation().verify() {
        if let Some(path) = &dump {
            let _ = std::fs::write(path, text);
        }
        return Err(LowerError::InvalidMlir(
            "module verification failed".to_string(),
        ));
    }
    Ok(())
}
