//! Lowering from the checker's recorded bodies to MLIR text. It fails closed: a construct it has
//! no lowering for is an error, never a fallback.
//!
//! One Gin module lowers to one MLIR module. A call into another Gin module becomes a
//! `func.call` to a module-qualified symbol plus a private declaration, and the modules are joined
//! at link time. Only the functions something calls are lowered.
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
use std::collections::{BTreeMap, BTreeSet};
use typecheck::{
    AggregateKind, CheckedArithmetic, CheckedSourceBody, CheckedSourceBodyKind,
    CheckedSourceCallee, CheckedSourceFile, CheckedSourceFunction, CheckedSourceInstanceHead,
    CheckedSourceModule, FOLD_DEPTH, FOLD_FUEL, SourceType,
    run::{Interpreter, Limits, Modules},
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

/// One module as MLIR.
pub struct Lowered {
    pub text: String,
    /// The link names of the functions and code outside `text` that it calls.
    pub calls: BTreeSet<String>,
}

/// The name `function` of `module` is linked by.
pub fn link_name(module: &str, function: &CheckedSourceFunction) -> String {
    qualified(module, &function.name)
}

/// Whether `function` is lowered under its own name: code is defined by the object file it worked
/// out, which the linker is given, and a template is lowered once per instance.
pub fn is_lowered(function: &CheckedSourceFunction) -> bool {
    !function.is_code_source() && function.code.is_none() && function.type_parameters.is_empty()
}

/// Every function of a file of its own. It has no module name, so its symbols stay bare.
pub fn lower_file(file: &CheckedSourceFile) -> Result<String, LowerError> {
    let starts = (0..file.functions.len()).filter(|index| is_lowered(&file.functions[*index]));
    let starts = starts.collect();
    let externals = BTreeSet::new();
    let lowered = lower_checked(&Program::new([]), "", file, &[], &externals, None, starts)?;
    Ok(lowered.text)
}

/// The functions of `module` whose link names are in `called`, and those of the module they call
/// in turn. Every module of the build is in view, so that what this one instantiates from the
/// generic functions of any of them can be found.
pub fn lower_module(
    program: &Program<'_>,
    module: &CheckedSourceModule,
    called: &BTreeSet<String>,
) -> Result<Lowered, LowerError> {
    let functions = module.checked().functions.iter().enumerate();
    let starts: BTreeSet<usize> = functions
        .filter(|(_, function)| {
            is_lowered(function) && called.contains(&link_name(module.name(), function))
        })
        .map(|(index, _)| index)
        .collect();
    let world = match !starts.is_empty() && mono::needs_world(module) {
        true => {
            let limits = MonoLimits::default();
            Some(mono::World::build(
                program,
                module,
                limits,
                starts.iter().copied(),
            )?)
        }
        false => None,
    };
    let none = BTreeSet::new();
    let (file, externals) = match &world {
        Some(world) => (&world.file, &world.external),
        None => (module.checked(), &none),
    };
    let dependencies = program.dependencies(module);
    lower_checked(
        program,
        module.name(),
        file,
        &dependencies,
        externals,
        world.as_ref(),
        starts,
    )
}

struct Context<'a> {
    module: &'a str,
    /// What is known of the file; its methods answer for this context too.
    facts: Facts<'a>,
    /// Functions of `file` that another module defines and this one only calls.
    externals: &'a BTreeSet<usize>,
    /// The functions of `file` something calls, taken out as each is lowered.
    called: std::cell::RefCell<BTreeSet<usize>>,
    /// Text literals used at run time, by content: one read-only global each, per module.
    statics: std::cell::RefCell<Vec<Vec<u8>>>,
    /// The nodes of the function being lowered that only say what an array in read-only memory
    /// holds.
    kept: std::cell::RefCell<BTreeSet<usize>>,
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

/// Why function `index` of `module` cannot be compiled, when the program is why: it takes nothing
/// and its run stops, or it makes a call whose arguments are all known and whose run stops.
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
    let run = || Interpreter::over(source(), limits);
    let reason = if function.parameters.is_empty() {
        run()
            .invoke((at, index), Vec::new(), Vec::new())
            .err()?
            .reason()
    } else {
        let body = file.bodies.get(index)?.as_ref()?;
        let nodes = body.expressions.iter().enumerate();
        nodes
            .filter(|(_, node)| matches!(node.kind, CheckedSourceBodyKind::Call { .. }))
            .find_map(|(id, _)| run().node((at, index), id as u32).err()?.reason())
    }?;
    Some(LowerError::Generic(format!(
        "`{}` cannot be compiled: {reason}",
        function.name
    )))
}

/// The functions of `file` at `starts`, and every one those call.
fn lower_checked(
    program: &Program<'_>,
    module: &str,
    file: &CheckedSourceFile,
    dependencies: &[&CheckedSourceModule],
    externals: &BTreeSet<usize>,
    world: Option<&mono::World<'_>>,
    starts: BTreeSet<usize>,
) -> Result<Lowered, LowerError> {
    assert_eq!(file.functions.len(), file.bodies.len());
    let context = Context {
        module,
        facts: Facts {
            file,
            dependencies,
            world: world.is_some(),
        },
        externals,
        called: std::cell::RefCell::new(starts),
        statics: std::cell::RefCell::new(Vec::new()),
        slots: std::cell::RefCell::new(Vec::new()),
        kept: std::cell::RefCell::new(BTreeSet::new()),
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
    // Why the function at `index` does not fit the registers, when it is an instance.
    let fits = |index: usize| match world {
        Some(world) if world.is_instance(index) => context.check_instance_fits(world, index),
        _ => Ok(()),
    };
    let mut declarations = Vec::new();
    let mut pieces: BTreeMap<usize, String> = BTreeMap::new();
    loop {
        let Some(index) = context.called.borrow_mut().pop_first() else {
            break;
        };
        if pieces.contains_key(&index) {
            continue;
        }
        fits(index)?;
        let function = &file.functions[index];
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
                    LowerError::Unsupported { .. } => local_calls(body)
                        .find_map(|called| fits(called).err())
                        .or_else(|| without_value(program, module, index))
                        .unwrap_or(error),
                    _ => error,
                }),
        }?;
        pieces.insert(index, lowered);
    }
    let text: String = pieces.into_values().collect();
    let mut output = String::from("module {\n");
    for (index, bytes) in context.statics.borrow().iter().enumerate() {
        let written: String = bytes.iter().map(|byte| format!("\\{byte:02X}")).collect();
        output.push_str(&format!(
            "  llvm.mlir.global private constant @gin.static.{index}(\"{written}\") {{addr_space = 0 : i32, alignment = 8 : i64}} : !llvm.array<{} x i8>\n",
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
    Ok(Lowered {
        text: output,
        calls: declarations.into_iter().map(|known| known.symbol).collect(),
    })
}

/// The functions of its own file `body` names in a call.
fn local_calls(body: &CheckedSourceBody) -> impl Iterator<Item = usize> {
    body.expressions.iter().filter_map(|node| match node.kind {
        CheckedSourceBodyKind::Call {
            callee: CheckedSourceCallee::Local { function },
            ..
        } => Some(function as usize),
        _ => None,
    })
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
