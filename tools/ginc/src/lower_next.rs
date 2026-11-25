//! Temporary fail-closed lowering from the new checker's checked bodies to MLIR
//! text. This is a narrow replacement-path slice, not a general backend, and it
//! must not call the legacy parser, checker, or typed-AST lowering.
//!
//! One Gin module lowers to one MLIR module. A call into another Gin module becomes a
//! `func.call` to a module-qualified symbol plus a private declaration, so modules lower
//! independently and are joined at link time.
//!
//! Integer storage is mapped to `i64` as a placeholder until target-width
//! selection reaches this path; the domain bounds are already checked upstream.
//!
//! A named domain holds exactly one integer, so a domain value lowers to that integer:
//! building one and reading its integer are both the identity, and only reducing into a
//! wrapping domain emits arithmetic. Records with several fields have no lowering yet,
//! except at a `#instruction` boundary, where a record of `#register` fields is the
//! register list of one `llvm.inline_asm`. The compiler knows no register, ABI or
//! instruction here: every name comes from Gin, and LLVM refuses an unknown register
//! because each one is a constraint on an operand. There is never a clobber list, whose
//! unknown names LLVM ignores silently; what an instruction destroys is an output.

use analysis::Facts;
use analysis::branches::{branch_arms, holding_probability};
use analysis::mono::{self, MonoLimits, Program};
use analysis::purity::Purity;
use analysis::registers::{
    REGISTER_LIMIT, SumForm, fits_i64, fits_register, fits_u64, fits_wide, integer_type, is_wide,
};
use num_traits::ToPrimitive;
use std::collections::BTreeSet;
use typecheck::{
    AggregateKind, CheckedArithmetic, CheckedSourceBody, CheckedSourceBodyKind,
    CheckedSourceCallee, CheckedSourceFile, CheckedSourceFunction, CheckedSourceInstanceHead,
    CheckedSourceModule, SourceType,
};

#[derive(Debug, thiserror::Error)]
pub enum LowerNextError {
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

/// The LLVM attributes of a function of `purity`. No Gin function unwinds.
fn function_attributes(purity: Purity) -> String {
    let mut attributes = vec!["\"nounwind\""];
    if purity.memory_free {
        attributes.push("[\"memory\", \"0\"]");
        if purity.returns {
            attributes.push("\"willreturn\"");
        }
    }
    format!("llvm.passthrough = [{}]", attributes.join(", "))
}

/// `values` as runs of consecutive values, `(first, count)`, lowest first.
fn value_runs(values: impl Iterator<Item = i64>) -> Vec<(i64, i64)> {
    let mut sorted: Vec<i64> = values.collect();
    sorted.sort_unstable();
    sorted.dedup();
    let mut runs: Vec<(i64, i64)> = Vec::new();
    for value in sorted {
        match runs.last_mut() {
            Some((first, count)) if first.checked_add(*count) == Some(value) => *count += 1,
            _ => runs.push((value, 1)),
        }
    }
    runs
}

/// A single file has no module name, so its symbols stay bare.
pub fn lower_file(file: &CheckedSourceFile) -> Result<String, LowerNextError> {
    lower_checked("", file, &[], &BTreeSet::new(), None)
}

/// As `lower_program`, for a library module of an executable: a function that cannot be
/// lowered is left out and listed, to fail the build only if the program calls it.
pub fn lower_library(
    program: &Program<'_>,
    module: &CheckedSourceModule,
    skipped: &mut Vec<Skipped>,
) -> Result<String, LowerNextError> {
    let dependencies = program.dependencies(module);
    if !mono::needs_world(module) {
        return lower_checked_tolerating(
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
) -> Result<String, LowerNextError> {
    let dependencies = program.dependencies(module);
    if !mono::needs_world(module) {
        return lower_checked(
            module.name(),
            module.checked(),
            &dependencies,
            &BTreeSet::new(),
            None,
        );
    }
    let world = mono::World::build(program, module, MonoLimits::default())?;
    lower_checked(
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
    parameters: usize,
    /// How many numbers it gives back.
    results: usize,
    /// A link symbol named at a `#instruction` call: it has no signature, only an address.
    external: bool,
}

fn lower_checked(
    module: &str,
    file: &CheckedSourceFile,
    dependencies: &[&CheckedSourceModule],
    externals: &BTreeSet<usize>,
    world: Option<&mono::World<'_>>,
) -> Result<String, LowerNextError> {
    lower_checked_tolerating(module, file, dependencies, externals, world, None)
}

/// A function that could not be lowered, by symbol, and why. A library module of an executable
/// may hold functions the program never calls; they are left out, and the build fails only if
/// some module calls one.
pub struct Skipped {
    pub symbol: String,
    pub error: String,
}

fn lower_checked_tolerating(
    module: &str,
    file: &CheckedSourceFile,
    dependencies: &[&CheckedSourceModule],
    externals: &BTreeSet<usize>,
    world: Option<&mono::World<'_>>,
    mut skipped: Option<&mut Vec<Skipped>>,
) -> Result<String, LowerNextError> {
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
    };
    if let Some(entry) = file.entry
        && file
            .functions
            .get(entry as usize)
            .is_some_and(|f| !f.type_parameters.is_empty())
    {
        return Err(LowerNextError::Generic(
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
        // An instruction is applied where it is called; there is nothing to define. A
        // function of text is only ever run by the compiler, so it has no machine form. A
        // template is lowered once per instance, and a stub is defined by its own module.
        if function.instruction.is_some()
            || compile_time_only(file, function)
            || !function.type_parameters.is_empty()
            || externals.contains(&index)
        {
            continue;
        }

        let lowered = match file.bodies[index].as_ref() {
            None => Err(LowerNextError::MissingBody(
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
            Some(body) => context.lower_function(function, body, &mut declarations),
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
    if let Some(entry) = file.entry {
        output.push_str(&context.entry_shim(entry)?);
    }
    output.push_str("}\n");
    verify_mlir(&output)?;
    Ok(output)
}

/// The written form of one `#instruction` call. `id` names its SSA values.
struct Instruction<'a> {
    id: usize,
    text: &'a str,
    /// The compile-time text given for each `$name` of `text`, as (name, symbol).
    symbols: &'a [(String, String)],
}

impl Context<'_> {
    /// The low 128 bits of node `node`, read by the wrap `reader`: a value already made, or an
    /// addition, subtraction, multiplication, bit operation or left shift of such, made here.
    fn modular(
        &self,
        body: &CheckedSourceBody,
        node: u32,
        reader: usize,
        values: &[Option<String>],
        ops: &mut Vec<String>,
    ) -> Option<String> {
        let expr = body.expressions.get(node as usize)?;
        if let Some(value) = values.get(node as usize)?.as_ref() {
            if self.wide_number(&expr.ty) {
                return Some(value.clone());
            }
            if !fits_register(&expr.ty) {
                return None;
            }
            let name = format!("%mw{node}_{reader}");
            let extend = if fits_i64(&expr.ty) {
                "arith.extsi"
            } else {
                "arith.extui"
            };
            ops.push(format!("    {name} = {extend} {value} : i64 to i128"));
            return Some(name);
        }
        let CheckedSourceBodyKind::Binary {
            operator,
            left,
            right,
        } = expr.kind
        else {
            return None;
        };
        let operation = modular_operation(operator)?;
        if operator == CheckedArithmetic::ShiftLeft
            && !shift_below(&body.expressions[right as usize].ty, 128)?
        {
            return None;
        }
        let left = self.modular(body, left, reader, values, ops)?;
        let right = self.modular(body, right, reader, values, ops)?;
        let name = format!("%m{node}_{reader}");
        ops.push(format!("    {name} = {operation} {left}, {right} : i128"));
        Some(name)
    }

    /// Whether `ty`, a parameter type of `callee` written in its own module, is a 128-bit number.
    fn wide_parameter(&self, callee: CheckedSourceCallee, ty: &SourceType) -> bool {
        match callee {
            CheckedSourceCallee::Dependency { dependency, .. } if self.module_world_differs() => {
                self.dependency(dependency)
                    .is_some_and(|there| there.wide_number(ty))
            }
            _ => self.wide_number(ty),
        }
    }

    /// `value`, a `ty`, as an `i128`: a 128-bit number already is one, and a number in a
    /// register, or a domain over one, is extended by its sign.
    /// The extension, when one is made, is named `%aw{name}`.
    fn as_wide(&self, value: &str, ty: &SourceType, name: &str, ops: &mut Vec<String>) -> String {
        if self.wide_number(ty) {
            return value.to_owned();
        }
        let number = self
            .domain_of(ty)
            .and_then(|schema| self.file.aggregates.get(schema)?.fields.first())
            .map_or(*ty, |field| field.ty);
        let name = format!("%aw{name}");
        let extend = if fits_i64(&number) {
            "arith.extsi"
        } else {
            "arith.extui"
        };
        ops.push(format!("    {name} = {extend} {value} : i64 to i128"));
        name
    }

    fn lower_function(
        &self,
        function: &CheckedSourceFunction,
        body: &CheckedSourceBody,
        declarations: &mut Vec<Declaration>,
    ) -> Result<String, LowerNextError> {
        let unsupported = || LowerNextError::Unsupported {
            function: function.name.clone(),
        };
        if body
            .expressions
            .iter()
            .any(|expr| matches!(expr.kind, CheckedSourceBodyKind::Hole))
        {
            return Err(LowerNextError::Generic(format!(
                "`{}` contains a `#todo` hole; a program with a hole can be run by the interpreter but not compiled",
                function.name
            )));
        }
        // A value too wide for the registers is named as such, not as an unsupported construct.
        for ty in function
            .parameters
            .iter()
            .chain(std::iter::once(&function.result))
        {
            if self.register_width(ty).is_none()
                && let Some(need) = self.flat_width(ty, 0)
                && need > REGISTER_LIMIT
            {
                return Err(LowerNextError::Generic(format!(
                    "`{}` passes a value of {need} registers and only {REGISTER_LIMIT} are passed (a record over the limit needs the by-address class, which is not built)",
                    function.name
                )));
            }
        }
        let mut parameters = Vec::new();
        for (index, ty) in function.parameters.iter().enumerate() {
            match self.passing_width(ty).ok_or_else(unsupported)? {
                1 => parameters.push(format!("%arg{index}: i64")),
                width => parameters.extend((0..width).map(|k| format!("%arg{index}_{k}: i64"))),
            }
        }
        // An owned array in the result is given back in a slot of the caller's, whose address
        // comes after the parameters: the function's own slot ends with it.
        let result_slots = self.array_slots(&function.result).ok_or_else(unsupported)?;
        for k in 0..result_slots.len() {
            parameters.push(format!("%sret{k}: i64"));
        }
        self.slots.borrow_mut().clear();
        // What a function gives back: its result, then the value each `mut` parameter holds
        // when it returns. Which class a value passes in is decided here, by its type alone,
        // so a caller and a callee always agree: numbers go by register.
        let mut results: Vec<&str> = Vec::new();
        results.extend(std::iter::repeat_n(
            "i64",
            self.passing_width(&function.result)
                .ok_or_else(unsupported)?,
        ));
        for &index in &function.mutated {
            let ty = function
                .parameters
                .get(index as usize)
                .ok_or_else(unsupported)?;
            results.extend(std::iter::repeat_n(
                "i64",
                self.register_width(ty).ok_or_else(unsupported)?,
            ));
        }
        let result = match results.len() {
            0 => String::new(),
            1 => format!(" -> {}", results[0]),
            _ => format!(" -> ({})", results.join(", ")),
        };
        let returned = returned_value(body).ok_or_else(unsupported)?;
        let mut ops = Vec::new();
        let values = self
            .lower_nodes(body, &mut ops, declarations)
            .ok_or_else(unsupported)?;
        let mut returning = Vec::new();
        if function.result != SourceType::Unit {
            let value = values[returned as usize].clone().ok_or_else(unsupported)?;
            let given = &body.expressions[returned as usize].ty;
            let value = if self.wide_number(&function.result) {
                let value = self.as_wide(&value, given, "r", &mut ops);
                split_wide(&value, body.expressions.len(), &mut ops)
            } else {
                self.coerce(
                    &value,
                    given,
                    &function.result,
                    body.expressions.len(),
                    &mut ops,
                )
                .ok_or_else(unsupported)?
            };
            returning.push(value);
        }
        for output in &body.outputs {
            returning.push(values[*output as usize].clone().ok_or_else(unsupported)?);
        }
        // A record is several registers: flatten them into the list.
        let returning: Vec<String> = returning
            .iter()
            .flat_map(|value| value.split(", ").map(str::to_owned))
            .collect();
        if returning.len() != results.len() {
            return Err(unsupported());
        }
        let mut returning = returning;
        for (k, (register, bytes)) in result_slots.iter().enumerate() {
            let source = returning.get(*register).cloned().ok_or_else(unsupported)?;
            copy_bytes(
                &format!("r{k}"),
                &source,
                &format!("%sret{k}"),
                *bytes,
                &mut ops,
            );
            returning[*register] = format!("%sret{k}");
        }
        // A `mut` parameter hands back the array it was given, written in place: an array put in
        // its place by the body is copied into the given one (its own slot ends here).
        let mut position = self
            .passing_width(&function.result)
            .ok_or_else(unsupported)?;
        for &index in &function.mutated {
            let ty = function
                .parameters
                .get(index as usize)
                .ok_or_else(unsupported)?;
            let width = self.register_width(ty).ok_or_else(unsupported)?;
            for (k, (register, bytes)) in self
                .array_slots(ty)
                .ok_or_else(unsupported)?
                .iter()
                .enumerate()
            {
                let given = if width == 1 {
                    format!("%arg{index}")
                } else {
                    format!("%arg{index}_{register}")
                };
                let now = returning
                    .get(position + register)
                    .cloned()
                    .ok_or_else(unsupported)?;
                if now != given {
                    copy_bytes(&format!("m{index}_{k}"), &now, &given, *bytes, &mut ops);
                    returning[position + register] = given;
                }
            }
            position += width;
        }
        if returning.is_empty() {
            ops.push("    return".to_string());
        } else {
            ops.push(format!(
                "    return {} : {}",
                returning.join(", "),
                results.join(", ")
            ));
        }
        // An instance is emitted by every module that needs it, under one symbol.
        let linkage = match function.name.starts_with(mono::ABSOLUTE) {
            true => "llvm.linkage = #llvm.linkage<linkonce_odr>, ",
            false => "",
        };
        let purity = self
            .file
            .functions
            .iter()
            .position(|other| std::ptr::eq(other, function))
            .map_or(Purity::NONE, |index| {
                self.purity(CheckedSourceCallee::Local {
                    function: index as u32,
                })
            });
        let linkage = format!(" attributes {{{linkage}{}}}", function_attributes(purity));
        let mut slots = self.slots.borrow_mut();
        slots.extend(ops);
        let ops = std::mem::take(&mut *slots);
        Ok(format!(
            "  func.func {}({}){}{linkage} {{\n{}\n  }}\n",
            self.symbol(&function.name),
            parameters.join(", "),
            result,
            ops.join("\n")
        ))
    }

    /// The arena is postorder, so one forward pass sees every operand before its user.
    /// Entry `i` of the result names the SSA value of node `i`, or `None` for unit.
    fn lower_nodes(
        &self,
        body: &CheckedSourceBody,
        ops: &mut Vec<String>,
        declarations: &mut Vec<Declaration>,
    ) -> Option<Vec<Option<String>>> {
        // Loop bodies, and the arms of a choice, are regions of their own: one definition, shared
        // with the evaluator. Every arm that is its own run of nodes is a branch.
        let nesting = typecheck::regions::nesting_by(body, &|id| branch_arms(body, id));
        let mut values = vec![None; body.expressions.len()];
        let all = 0..body.expressions.len();
        self.lower_range(body, all, 0, &nesting, &mut values, ops, declarations)?;
        Some(values)
    }

    /// The nodes of `range` that are `level` loop bodies deep. A loop lowers the nodes of its
    /// own body, one level deeper, inside its region.
    #[allow(clippy::too_many_arguments)] // the lowering walk threads its state explicitly
    fn lower_range(
        &self,
        body: &CheckedSourceBody,
        range: std::ops::Range<usize>,
        level: u32,
        nesting: &[u32],
        values: &mut Vec<Option<String>>,
        ops: &mut Vec<String>,
        declarations: &mut Vec<Declaration>,
    ) -> Option<()> {
        for id in range {
            if nesting[id] != level {
                continue;
            }
            let expr = &body.expressions[id];
            let value = match &expr.kind {
                CheckedSourceBodyKind::Parameter { index } if self.wide_number(&expr.ty) => {
                    let parts = [format!("%arg{index}_0"), format!("%arg{index}_1")];
                    Some(join_wide(&parts, id, ops))
                }
                CheckedSourceBodyKind::Parameter { index } => {
                    match self.register_width(&expr.ty)? {
                        0 => None,
                        1 => Some(format!("%arg{index}")),
                        width => Some(
                            (0..width)
                                .map(|k| format!("%arg{index}_{k}"))
                                .collect::<Vec<_>>()
                                .join(", "),
                        ),
                    }
                }
                CheckedSourceBodyKind::Load { pointer, index } => {
                    let (bits, signed) = self.memory_element(&expr.ty)?;
                    let address = self.memory_address(
                        id,
                        values.get(*pointer as usize)?.as_ref()?,
                        values.get(*index as usize)?.as_ref()?,
                        bits,
                        ops,
                    );
                    let name = format!("%load{id}");
                    if bits == 64 {
                        ops.push(format!(
                            "    {name} = llvm.load {address} : !llvm.ptr -> i64"
                        ));
                    } else {
                        ops.push(format!(
                            "    %raw{id} = llvm.load {address} : !llvm.ptr -> i{bits}"
                        ));
                        let extend = if signed { "arith.extsi" } else { "arith.extui" };
                        ops.push(format!("    {name} = {extend} %raw{id} : i{bits} to i64"));
                    }
                    Some(name)
                }
                CheckedSourceBodyKind::Store {
                    pointer,
                    index,
                    value,
                } => {
                    let element = &body.expressions[*value as usize].ty;
                    let (bits, _) = self.memory_element(element)?;
                    let address = self.memory_address(
                        id,
                        values.get(*pointer as usize)?.as_ref()?,
                        values.get(*index as usize)?.as_ref()?,
                        bits,
                        ops,
                    );
                    let stored = values.get(*value as usize)?.as_ref()?.clone();
                    if bits == 64 {
                        ops.push(format!(
                            "    llvm.store {stored}, {address} : i64, !llvm.ptr"
                        ));
                    } else {
                        ops.push(format!(
                            "    %narrow{id} = arith.trunci {stored} : i64 to i{bits}"
                        ));
                        ops.push(format!(
                            "    llvm.store %narrow{id}, {address} : i{bits}, !llvm.ptr"
                        ));
                    }
                    None
                }
                // Held in 128 bits: the constant's bit pattern, read as a signed `i128`.
                CheckedSourceBodyKind::Integer(value) if is_wide(&expr.ty) => {
                    let bits = value
                        .to_i128()
                        .or_else(|| value.to_u128().map(|u| u as i128))?;
                    let name = format!("%const{}", ops.len());
                    ops.push(format!("    {name} = arith.constant {bits} : i128"));
                    Some(name)
                }
                CheckedSourceBodyKind::Integer(value) => {
                    let bits = register_bits(value.to_i128()?)?;
                    let name = format!("%const{}", ops.len());
                    ops.push(format!("    {name} = arith.constant {bits} : i64"));
                    Some(name)
                }
                CheckedSourceBodyKind::Binary {
                    operator,
                    left,
                    right,
                } => {
                    // The checked domains prove the exact result fits, so the machine
                    // operation needs no overflow check; it must still fit the i64 placeholder.
                    let operands = [*left, *right].map(|id| &body.expressions[id as usize].ty);
                    // An arithmetic result can be wider than a register (including i64::MIN / -1):
                    // work in 128 bits, exactly, and let the checked range test narrow it.
                    // Non-negative numbers whose result still fits an unsigned register: the
                    // unsigned machine operation on the same bits is exact (`previous + current`
                    // of two numbers below 2^63 is below 2^64; `a / b` of two `U64`s).
                    if operands.iter().all(|ty| fits_u64(ty))
                        && fits_u64(&expr.ty)
                        && !(operands.iter().all(|ty| fits_i64(ty)) && fits_i64(&expr.ty))
                    {
                        let operation = match operator {
                            CheckedArithmetic::Add => "arith.addi",
                            CheckedArithmetic::Subtract => "arith.subi",
                            CheckedArithmetic::Multiply => "arith.muli",
                            CheckedArithmetic::Divide => "arith.divui",
                            CheckedArithmetic::Remainder => "arith.remui",
                            CheckedArithmetic::BitAnd => "arith.andi",
                            CheckedArithmetic::BitOr => "arith.ori",
                            CheckedArithmetic::BitXor => "arith.xori",
                            CheckedArithmetic::ShiftLeft => "arith.shli",
                            CheckedArithmetic::ShiftRight => "arith.shrui",
                        };
                        if matches!(
                            operator,
                            CheckedArithmetic::ShiftLeft | CheckedArithmetic::ShiftRight
                        ) && !shift_below(operands[1], 64)?
                        {
                            return None;
                        }
                        let left = values.get(*left as usize)?.clone()?;
                        let right = values.get(*right as usize)?.clone()?;
                        let name = format!("%t{id}");
                        ops.push(format!("    {name} = {operation} {left}, {right} : i64"));
                        values[id] = Some(name);
                        continue;
                    }
                    if operands.iter().all(|ty| fits_wide(ty))
                        && fits_wide(&expr.ty)
                        && (is_wide(&expr.ty) || operands.iter().any(|ty| is_wide(ty)))
                    {
                        let operation = match operator {
                            CheckedArithmetic::Add => "arith.addi",
                            CheckedArithmetic::Subtract => "arith.subi",
                            CheckedArithmetic::Multiply => "arith.muli",
                            CheckedArithmetic::Divide => "arith.divsi",
                            CheckedArithmetic::BitAnd => "arith.andi",
                            CheckedArithmetic::BitOr => "arith.ori",
                            CheckedArithmetic::BitXor => "arith.xori",
                            CheckedArithmetic::ShiftLeft if shift_below(operands[1], 128)? => {
                                "arith.shli"
                            }
                            CheckedArithmetic::ShiftRight if shift_below(operands[1], 128)? => {
                                match (fits_i128(operands[0]), non_negative(operands[0])) {
                                    (true, _) => "arith.shrsi",
                                    (false, true) => "arith.shrui",
                                    (false, false) => return None,
                                }
                            }
                            _ => return None,
                        };
                        let left = widened(
                            values.get(*left as usize)?.as_ref()?,
                            operands[0],
                            id * 2,
                            ops,
                        );
                        let right = widened(
                            values.get(*right as usize)?.as_ref()?,
                            operands[1],
                            id * 2 + 1,
                            ops,
                        );
                        let name = format!("%t{id}");
                        ops.push(format!("    {name} = {operation} {left}, {right} : i128"));
                        // A result that fits a register is held in one.
                        if !is_wide(&expr.ty) {
                            let narrow = format!("%tn{id}");
                            ops.push(format!("    {narrow} = arith.trunci {name} : i128 to i64"));
                            values[id] = Some(narrow);
                        } else {
                            values[id] = Some(name);
                        }
                        continue;
                    }
                    // Exact, it needs more than 128 bits: only its low 128 bits can be made, so it
                    // is made where a wrap that keeps no more than those reads it (`modular`).
                    if !fits_wide(&expr.ty) && modular_operation(*operator).is_some() {
                        values[id] = None;
                        continue;
                    }
                    if !operands.iter().all(|ty| fits_i64(ty)) || !fits_i64(&expr.ty) {
                        return None;
                    }
                    let left = values.get(*left as usize)?.clone()?;
                    let right = values.get(*right as usize)?.clone()?;
                    let right = if matches!(operator, CheckedArithmetic::Remainder)
                        && integer_contains(operands[0], i64::MIN)
                        && integer_contains(operands[1], -1)
                    {
                        remainder_divisor(&right, id, ops)
                    } else {
                        right
                    };
                    let name = format!("%t{id}");
                    let operation = match operator {
                        CheckedArithmetic::Add => "arith.addi",
                        CheckedArithmetic::Subtract => "arith.subi",
                        CheckedArithmetic::Multiply => "arith.muli",
                        // Signed division truncates toward zero and a remainder follows its
                        // dividend, as in the checker; `>>` keeps the sign.
                        CheckedArithmetic::Divide => "arith.divsi",
                        CheckedArithmetic::Remainder => "arith.remsi",
                        CheckedArithmetic::BitAnd => "arith.andi",
                        CheckedArithmetic::BitOr => "arith.ori",
                        CheckedArithmetic::BitXor => "arith.xori",
                        CheckedArithmetic::ShiftLeft => "arith.shli",
                        CheckedArithmetic::ShiftRight => "arith.shrsi",
                    };
                    // A shift by 64 or more bits is undefined in the machine: the amount must be
                    // provably below the register width, not only below what the checker allows.
                    if matches!(
                        operator,
                        CheckedArithmetic::ShiftLeft | CheckedArithmetic::ShiftRight
                    ) && !shift_below(operands[1], 64)?
                    {
                        return None;
                    }
                    ops.push(format!("    {name} = {operation} {left}, {right} : i64"));
                    Some(name)
                }
                CheckedSourceBodyKind::Call {
                    callee, arguments, ..
                } => {
                    let target = self.callee(*callee)?.1;
                    let mut operands = Vec::new();
                    for (position, argument) in arguments.iter().enumerate() {
                        let value = values.get(*argument as usize)?.as_ref()?;
                        let expected = target.parameters.get(position)?;
                        let given = &body.expressions[*argument as usize].ty;
                        if self.wide_number(given) || self.wide_parameter(*callee, expected) {
                            let value =
                                self.as_wide(value, given, &format!("a{id}_{position}"), ops);
                            operands.push(split_wide(&value, format!("{id}_{position}"), ops));
                            continue;
                        }
                        operands.push(self.coerce_argument(
                            *callee,
                            value,
                            given,
                            expected,
                            id * 64 + position,
                            ops,
                        )?);
                    }
                    // A result given back in a slot of this function's is not made in a loop: each
                    // pass would write over the slot an earlier pass's value is still in.
                    if inside_loop(body, id)
                        && self
                            .array_slots(&expr.ty)
                            .is_none_or(|slots| !slots.is_empty())
                    {
                        return None;
                    }
                    // A result is in the callee module's form of its sum: refused if this one differs.
                    if !self.same_form_there(*callee, &expr.ty, &target.result)? {
                        return None;
                    }
                    let returned = self.passing_width(&expr.ty)?;
                    let count = returned + self.mutated_width(*callee)?;
                    let name = (count > 0).then(|| format!("%call{id}"));
                    self.lower_call(
                        *callee,
                        &operands,
                        name.as_deref().map(|name| (name, count)),
                        ops,
                        declarations,
                    )?;
                    // The result is the first registers when the call gives back several.
                    // A call that gives back nothing (a unit call made for its effect) has no value.
                    let Some(name) = name else {
                        values[id] = None;
                        continue;
                    };
                    match (returned, count) {
                        (0, _) => None,
                        _ if self.wide_number(&expr.ty) => {
                            let parts = [format!("{name}#0"), format!("{name}#1")];
                            Some(join_wide(&parts, id, ops))
                        }
                        (_, 1) => Some(name),
                        (width, _) => Some(
                            (0..width)
                                .map(|k| format!("{name}#{k}"))
                                .collect::<Vec<_>>()
                                .join(", "),
                        ),
                    }
                }
                CheckedSourceBodyKind::CallOut { call, index } => {
                    let CheckedSourceBodyKind::Call { callee, .. } =
                        &body.expressions[*call as usize].kind
                    else {
                        return None;
                    };
                    let returned = self.register_width(&body.expressions[*call as usize].ty)?;
                    let target = self.callee(*callee)?.1;
                    // The callee's parameter types are in its own module's arena.
                    let width_of = |parameter: u32| {
                        self.callee_parameter_width(
                            *callee,
                            std::iter::once(*target.parameters.get(parameter as usize)?),
                        )
                    };
                    let mut position = returned;
                    for &parameter in target.mutated.iter().take(*index as usize) {
                        position += width_of(parameter)?;
                    }
                    let parameter = *target.mutated.get(*index as usize)?;
                    let width = width_of(parameter)?;
                    let count = returned + self.mutated_width(*callee)?;
                    Some(if count == 1 {
                        format!("%call{call}")
                    } else {
                        (position..position + width)
                            .map(|k| format!("%call{call}#{k}"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                }
                // A domain is its integer: building one and reading it are the identity.
                CheckedSourceBodyKind::Construct { fields, .. } if self.wide_number(&expr.ty) => {
                    let [field] = fields[..] else {
                        return None;
                    };
                    let value = values.get(field as usize)?.as_ref()?;
                    let given = &body.expressions[field as usize].ty;
                    Some(self.as_wide(value, given, &format!("k{id}"), ops))
                }
                CheckedSourceBodyKind::Construct { schema, fields } => {
                    // Registers going into an instruction are read from this node there.
                    if !fields.is_empty() && self.registers(*schema).is_some() {
                        None
                    } else if fields.is_empty() && self.nullary(*schema) {
                        // A record with nothing in it is only which one it is: its tag.
                        let name = format!("%tag{id}");
                        let tag = self.case_identity(&expr.ty)?;
                        ops.push(format!("    {name} = arith.constant {tag} : i64"));
                        Some(name)
                    } else if !self.is_domain(*schema) && self.slotted_record(&expr.ty).is_some() {
                        // A record wider than the registers: its registers go in a slot, one after
                        // another, and the record is the slot's address (made once: not in a loop).
                        if inside_loop(body, id) {
                            return None;
                        }
                        let width = self.slotted_record(&expr.ty)?;
                        let declared = &self.file.aggregates.get(*schema as usize)?.fields;
                        let mut names = Vec::new();
                        for (position, field) in fields.iter().enumerate() {
                            let value = values.get(*field as usize)?.clone()?;
                            let given = &body.expressions[*field as usize].ty;
                            let expected = &declared.get(position)?.ty;
                            let value = self.field_registers(
                                &value,
                                given,
                                expected,
                                id * 64 + position,
                                ops,
                            )?;
                            names.extend(value.split(", ").map(str::to_owned));
                        }
                        if names.len() != width {
                            return None;
                        }
                        let mut slots = self.slots.borrow_mut();
                        slots.push(format!(
                            "    %recn{id} = llvm.mlir.constant({} : i64) : i64",
                            8 * width
                        ));
                        slots.push(format!(
                            "    %rec{id} = llvm.alloca %recn{id} x i8 : (i64) -> !llvm.ptr"
                        ));
                        drop(slots);
                        for (k, name) in names.iter().enumerate() {
                            ops.push(format!("    %recp{id}_{k} = llvm.getelementptr %rec{id}[{k}] : (!llvm.ptr) -> !llvm.ptr, i64"));
                            ops.push(format!(
                                "    llvm.store {name}, %recp{id}_{k} : i64, !llvm.ptr"
                            ));
                        }
                        ops.push(format!(
                            "    %reca{id} = llvm.ptrtoint %rec{id} : !llvm.ptr to i64"
                        ));
                        Some(format!("%reca{id}"))
                    } else if !self.is_domain(*schema) {
                        // A record of numbers travels as its fields' registers, in order.
                        self.register_width(&expr.ty)?;
                        let declared = &self.file.aggregates.get(*schema as usize)?.fields;
                        let mut names = Vec::new();
                        for (position, field) in fields.iter().enumerate() {
                            let value = values.get(*field as usize)?.clone()?;
                            let given = &body.expressions[*field as usize].ty;
                            let expected = &declared.get(position)?.ty;
                            names.push(self.field_registers(
                                &value,
                                given,
                                expected,
                                id * 64 + position,
                                ops,
                            )?);
                        }
                        Some(names.join(", "))
                    } else if fields.len() != 1 {
                        return None;
                    } else {
                        values.get(fields[0] as usize)?.clone()
                    }
                }
                CheckedSourceBodyKind::Instruction {
                    text,
                    symbols,
                    input,
                } => {
                    let call = Instruction { id, text, symbols };
                    self.lower_instruction(
                        call,
                        (&body.expressions[*input as usize], &expr.ty),
                        values,
                        ops,
                        declarations,
                    )?
                }
                // Never read: any registers of the right count.
                CheckedSourceBodyKind::Undefined => match self.register_width(&expr.ty)? {
                    0 => None,
                    width => {
                        ops.push(format!("    %undef{id} = arith.constant 0 : i64"));
                        Some(vec![format!("%undef{id}"); width].join(", "))
                    }
                },
                CheckedSourceBodyKind::Bundle { parts } => {
                    // A part may be a member where the bundle holds the sum (an exit returning
                    // one variant): it takes the sum's shape, as a branch of a choice does.
                    let declared = match &expr.ty {
                        SourceType::Sequence { id } => self
                            .file
                            .instances
                            .get(*id as usize)
                            .map(|instance| instance.arguments.clone()),
                        _ => None,
                    };
                    let mut registers = Vec::new();
                    for (index, part) in parts.iter().enumerate() {
                        if let Some(value) = values.get(*part as usize)?.clone() {
                            let given = &body.expressions[*part as usize].ty;
                            let value = match declared.as_ref().and_then(|types| types.get(index)) {
                                Some(want) if want != given => {
                                    self.coerce(&value, given, want, id * 64 + index, ops)?
                                }
                                _ => value,
                            };
                            registers.push(value);
                        }
                    }
                    (!registers.is_empty()).then(|| registers.join(", "))
                }
                CheckedSourceBodyKind::Part { bundle, index } => {
                    let offsets = self.bundle_offsets(&body.expressions[*bundle as usize].ty)?;
                    let (start, end) = (
                        *offsets.get(*index as usize)?,
                        *offsets.get(*index as usize + 1)?,
                    );
                    if start == end {
                        None
                    } else {
                        let source = values.get(*bundle as usize)?.clone()?;
                        let registers: Vec<&str> = source.split(", ").collect();
                        if registers.len() != *offsets.last()? {
                            return None;
                        }
                        Some(registers[start..end].join(", "))
                    }
                }
                CheckedSourceBodyKind::Field { record, index: 0 }
                    if self.wide_number(&body.expressions[*record as usize].ty) =>
                {
                    values.get(*record as usize)?.clone()
                }
                CheckedSourceBodyKind::Field { record, index } => {
                    let record_ty = &body.expressions[*record as usize].ty;
                    if let CheckedSourceBodyKind::Instruction { .. } =
                        body.expressions[*record as usize].kind
                    {
                        let registers = self.record_registers(record_ty)?.len();
                        let source = values.get(*record as usize)?.clone()?;
                        if registers == 1 {
                            values[id] = Some(source);
                        } else {
                            let name = format!("%f{id}");
                            let ty = register_struct(registers);
                            ops.push(format!(
                                "    {name} = llvm.extractvalue {source}[{index}] : {ty}"
                            ));
                            values[id] = Some(name);
                        }
                        continue;
                    }
                    if self.slotted_record(record_ty).is_some() {
                        // A field of a record in a slot is read from it.
                        let (offset, width) = self.field_slot(record_ty, *index as usize)?;
                        let source = values.get(*record as usize)?.clone()?;
                        ops.push(format!(
                            "    %fb{id} = llvm.inttoptr {source} : i64 to !llvm.ptr"
                        ));
                        let mut parts = Vec::new();
                        for k in 0..width {
                            let at = offset + k;
                            ops.push(format!("    %fp{id}_{k} = llvm.getelementptr %fb{id}[{at}] : (!llvm.ptr) -> !llvm.ptr, i64"));
                            ops.push(format!(
                                "    %fv{id}_{k} = llvm.load %fp{id}_{k} : !llvm.ptr -> i64"
                            ));
                            parts.push(format!("%fv{id}_{k}"));
                        }
                        self.field_value(&expr.ty, parts, id, ops)
                    } else if self.domain_of(record_ty).is_none() {
                        // A field of a record of numbers is its slice of the registers.
                        let (offset, width) = self.field_slot(record_ty, *index as usize)?;
                        let source = values.get(*record as usize)?.clone()?;
                        let parts: Vec<String> = source.split(", ").map(str::to_owned).collect();
                        self.field_value(
                            &expr.ty,
                            parts.get(offset..offset + width)?.to_vec(),
                            id,
                            ops,
                        )
                    } else if *index != 0 {
                        return None;
                    } else {
                        values.get(*record as usize)?.clone()
                    }
                }
                // A payload field of a sum: its slice of the member's payload registers.
                CheckedSourceBodyKind::VariantField {
                    subject,
                    schema,
                    index,
                } => {
                    let fields = &self.file.aggregates.get(*schema as usize)?.fields;
                    let subject_ty = &body.expressions[*subject as usize].ty;
                    let arguments = self
                        .member_arguments(subject_ty, *schema)
                        .unwrap_or_default();
                    let mut offset = 0;
                    for field in fields.get(..*index as usize)? {
                        offset += self.member_field_width(field, &arguments)?;
                    }
                    let width =
                        self.member_field_width(fields.get(*index as usize)?, &arguments)?;
                    let registers = self.payload_registers(subject_ty, *schema)?;
                    let source = values.get(*subject as usize)?.clone()?;
                    let parts: Vec<&str> = source.split(", ").collect();
                    let mut field = Vec::with_capacity(width);
                    for k in registers.get(offset..offset + width)? {
                        field.push((*parts.get(*k)?).to_owned());
                    }
                    self.field_value(&expr.ty, field, id, ops)
                }
                CheckedSourceBodyKind::Wrap { operand } => {
                    let SourceType::Integer { lower, upper } = expr.ty else {
                        return None;
                    };
                    let operand_ty = &body.expressions[*operand as usize].ty;
                    // A range of 2^128 numbers keeps exactly the low 128 bits.
                    if upper.checked_sub(lower).and_then(|span| span.to_u128()) == Some(u128::MAX) {
                        values[id] = Some(self.modular(body, *operand, id, values, ops)?);
                        continue;
                    }
                    if values.get(*operand as usize)?.is_none() {
                        let narrow = (i128::from(i64::MIN), i128::from(i64::MAX));
                        let bounds = (lower.to_i128()?, upper.to_i128()?);
                        if bounds != narrow && bounds != (0, i128::from(u64::MAX)) {
                            return None;
                        }
                        let x = self.modular(body, *operand, id, values, ops)?;
                        let name = format!("%cut{id}");
                        ops.push(format!("    {name} = arith.trunci {x} : i128 to i64"));
                        values[id] = Some(name);
                        continue;
                    }
                    let x = values.get(*operand as usize)?.clone()?;
                    let bounds = (lower.to_i128()?, upper.to_i128()?);
                    // Reducing into the signed or unsigned 64-bit range keeps the low 64 bits,
                    // which a register already holds either way.
                    let signed = (i128::from(i64::MIN), i128::from(i64::MAX));
                    let unsigned = (0, i128::from(u64::MAX));
                    let register = bounds == signed || bounds == unsigned;
                    if register && fits_register(operand_ty) {
                        values[id] = Some(x);
                        continue;
                    }
                    if is_wide(operand_ty) {
                        if !register {
                            return None;
                        }
                        let name = format!("%cut{id}");
                        ops.push(format!("    {name} = arith.trunci {x} : i128 to i64"));
                        values[id] = Some(name);
                        continue;
                    }
                    lower_wrap(id, bounds, operand_ty, &x, ops)?
                }
                // Each arm that is its own run of nodes is a branch, as Rust's `if` is: only the
                // arm taken runs, and LLVM turns cheap branches into a select itself. Arms a chain
                // of `and`/`or` shares are computed together and selected from, so an arm that
                // would run an instruction there cannot be lowered: it would run when not taken.
                CheckedSourceBodyKind::Select {
                    comparison,
                    left,
                    right,
                    then_branch,
                    else_branch,
                    region,
                } => {
                    let arms = branch_arms(body, id);
                    if let Some(region) = region
                        && (arms.is_some()
                            || self.range_effectful(body, region.then_start as usize..id))
                    {
                        let (taken, other) = arms?;
                        let width = if is_wide(&expr.ty) {
                            1
                        } else {
                            self.register_width(&expr.ty)?
                        };
                        compare_nodes(*comparison, (*left, *right), body, values, id, ops)?;
                        self.lower_branches(
                            body,
                            id,
                            (taken, *then_branch),
                            (other, *else_branch),
                            (width, &expr.ty),
                            nesting,
                            values,
                            ops,
                            declarations,
                        )?
                    } else {
                        // With no region the arms are values only, and a value that reaches an
                        // instruction cannot be selected from: both would run.
                        if region.is_none()
                            && self.reaches_effect(
                                body,
                                [*then_branch, *else_branch],
                                (*left).max(*right),
                            )
                        {
                            return None;
                        }
                        if self.register_width(&expr.ty) == Some(0) {
                            // A unit choice run for nothing it computes has no value to select.
                            None
                        } else {
                            let then_value = values.get(*then_branch as usize)?.clone()?;
                            let else_value = values.get(*else_branch as usize)?.clone()?;
                            let then_value = self.coerce(
                                &then_value,
                                &body.expressions[*then_branch as usize].ty,
                                &expr.ty,
                                id * 64,
                                ops,
                            )?;
                            let else_value = self.coerce(
                                &else_value,
                                &body.expressions[*else_branch as usize].ty,
                                &expr.ty,
                                id * 64 + 1,
                                ops,
                            )?;
                            compare_nodes(*comparison, (*left, *right), body, values, id, ops)?;
                            if is_wide(&expr.ty) {
                                // A choice of numbers one of which needs 128 bits: all are held in 128.
                                let then_value = widened(
                                    &then_value,
                                    &body.expressions[*then_branch as usize].ty,
                                    id * 4,
                                    ops,
                                );
                                let else_value = widened(
                                    &else_value,
                                    &body.expressions[*else_branch as usize].ty,
                                    id * 4 + 1,
                                    ops,
                                );
                                let name = format!("%s{id}");
                                ops.push(format!(
                                "    {name} = arith.select %c{id}, {then_value}, {else_value} : i128"
                            ));
                                Some(name)
                            } else {
                                self.select_registers(
                                    &format!("s{id}"),
                                    &format!("%c{id}"),
                                    &then_value,
                                    &else_value,
                                    ops,
                                )
                            }
                        }
                    }
                }
                // A `when` the checker split into tests of one member (two arms, or arms that
                // call): a branch for each, so only the arm taken runs. Otherwise one compare
                // and select per arm but the last, which every other member falls to: the arms
                // are computed together, so an arm that would run an instruction cannot be.
                CheckedSourceBodyKind::Match {
                    subject,
                    arms,
                    region,
                } => {
                    let arms_branch = branch_arms(body, id);
                    if let Some(region) = region
                        && (arms_branch.is_some()
                            || self.range_effectful(body, region.member_start as usize..id))
                    {
                        let (member_range, others_range) = arms_branch?;
                        let width = self.register_width(&expr.ty)?;
                        let member = arms.iter().find(|arm| arm.body == region.member_body)?;
                        let others: Vec<u32> = arms
                            .iter()
                            .filter(|arm| arm.body != region.member_body)
                            .map(|arm| arm.body)
                            .collect();
                        let other = *others.first()?;
                        if others.iter().any(|body| *body != other) {
                            return None;
                        }
                        let subject_ty = &body.expressions[*subject as usize].ty;
                        if !matches!(subject_ty, SourceType::Sum { .. }) {
                            return None;
                        }
                        let subject = values.get(*subject as usize)?.clone()?;
                        self.member_test(
                            subject_ty,
                            &subject,
                            &member.case,
                            &format!("c{id}"),
                            ops,
                        )?;
                        self.lower_branches(
                            body,
                            id,
                            (member_range, region.member_body),
                            (others_range, other),
                            (width, &expr.ty),
                            nesting,
                            values,
                            ops,
                            declarations,
                        )?
                    } else {
                        if region.is_none()
                            && self.reaches_effect(body, arms.iter().map(|arm| arm.body), *subject)
                        {
                            return None;
                        }
                        if self.register_width(&expr.ty)? == 0 {
                            // A unit `when` whose arms run nothing has no value to choose.
                            None
                        } else {
                            let subject_ty = &body.expressions[*subject as usize].ty;
                            if !matches!(subject_ty, SourceType::Sum { .. }) {
                                return None;
                            }
                            let subject = values.get(*subject as usize)?.clone()?;
                            let (last, rest) = arms.split_last()?;
                            let arm_value = |arm: &typecheck::CheckedSourceMatchArm,
                                             ops: &mut Vec<String>,
                                             k: usize| {
                                let value = values.get(arm.body as usize)?.clone()?;
                                let ty = &body.expressions[arm.body as usize].ty;
                                self.coerce(&value, ty, &expr.ty, id * 64 + k, ops)
                            };
                            let mut chosen = arm_value(last, ops, rest.len())?;
                            for (index, arm) in rest.iter().enumerate().rev() {
                                let body_value = arm_value(arm, ops, index)?;
                                let test = self.member_test(
                                    subject_ty,
                                    &subject,
                                    &arm.case,
                                    &format!("m{id}_{index}c"),
                                    ops,
                                )?;
                                chosen = self.select_registers(
                                    &format!("m{id}_{index}s"),
                                    &test,
                                    &body_value,
                                    &chosen,
                                    ops,
                                )?;
                            }
                            Some(chosen)
                        }
                    }
                }
                // Text has no machine form and so no value: whatever would need one is left
                // unlowered, but a text nothing reads costs nothing.
                CheckedSourceBodyKind::Text(_) => None,
                // The value is unchanged; only its declared range differs.
                CheckedSourceBodyKind::Widen { operand } => {
                    let from = &body.expressions[*operand as usize].ty;
                    let value = values.get(*operand as usize)?.clone();
                    // A number held in 128 bits that is now known to fit a register is cut back.
                    if let Some(value) = &value
                        && is_wide(from)
                        && !is_wide(&expr.ty)
                    {
                        let name = format!("%narrow{id}");
                        ops.push(format!("    {name} = arith.trunci {value} : i128 to i64"));
                        values[id] = Some(name);
                        continue;
                    }
                    // A union widened to one holding all its cases: padded to the wider shape.
                    if let Some(value) = &value
                        && matches!(
                            (from, &expr.ty),
                            (SourceType::Sum { .. }, SourceType::Sum { .. })
                        )
                    {
                        values[id] = Some(self.coerce(value, from, &expr.ty, id, ops)?);
                        continue;
                    }
                    value
                }
                // Set by the loop that lowers the pass.
                CheckedSourceBodyKind::LoopCounter | CheckedSourceBodyKind::LoopCarried => {
                    values[id].clone()
                }
                CheckedSourceBodyKind::Loop {
                    start,
                    end,
                    counter,
                    body_start,
                    carried,
                } => {
                    self.lower_loop(
                        body,
                        id,
                        (*start, *end, *counter, *body_start),
                        carried,
                        nesting,
                        values,
                        ops,
                        declarations,
                    )?;
                    None
                }
                CheckedSourceBodyKind::While {
                    comparison,
                    negated,
                    left,
                    right,
                    body_start,
                    split,
                    carried,
                    exit,
                } => {
                    self.lower_while(
                        body,
                        id,
                        (*comparison, *negated, *left, *right, *body_start, *split),
                        *exit,
                        carried,
                        nesting,
                        values,
                        ops,
                        declarations,
                    )?;
                    None
                }
                CheckedSourceBodyKind::LoopResult { looped, index } => {
                    let (CheckedSourceBodyKind::Loop { carried, .. }
                    | CheckedSourceBodyKind::While { carried, .. }) =
                        &body.expressions[*looped as usize].kind
                    else {
                        return None;
                    };
                    // A carried record is several registers: this one starts after the earlier ones.
                    let widths = self.carry_widths(body, carried)?;
                    let total: usize = widths.iter().sum();
                    let offset: usize = widths[..*index as usize].iter().sum();
                    let width = widths[*index as usize];
                    let part = |k: usize| format!("%loop{looped}#{k}");
                    Some(if self.wide_number(&expr.ty) {
                        join_wide(&[part(offset), part(offset + 1)], format!("wr{id}"), ops)
                    } else if total == 1 {
                        format!("%loop{looped}")
                    } else {
                        (offset..offset + width)
                            .map(|k| format!("%loop{looped}#{k}"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                }
                // A block is its result: the effects before it are nodes of their own, which
                // were lowered in order.
                CheckedSourceBodyKind::Block { result, .. } => {
                    values.get(*result as usize)?.clone()
                }
                CheckedSourceBodyKind::Unit | CheckedSourceBodyKind::Return { .. } => None,
                // Replaced by a number when the instance was made; one left here has no type.
                CheckedSourceBodyKind::Layout { .. } => return None,
                // The array moved on by `start` elements: its address plus `start` times the size of
                // one element, scaled as a load of that element would be.
                // A slot in the entry block, filled with the element: one per array made, so it is
                // not made inside a loop (a later pass would write over an earlier pass's array).
                CheckedSourceBodyKind::RepeatArray { element, count } => {
                    if inside_loop(body, id) {
                        return None;
                    }
                    let (bits, _) = self.owned_array(&expr.ty)?;
                    let bytes = u64::from(bits / 8) * u64::from(*count);
                    let mut slots = self.slots.borrow_mut();
                    slots.push(format!(
                        "    %slotn{id} = llvm.mlir.constant({bytes} : i64) : i64"
                    ));
                    slots.push(format!(
                        "    %slot{id} = llvm.alloca %slotn{id} x i8 : (i64) -> !llvm.ptr"
                    ));
                    drop(slots);
                    let value = values.get(*element as usize)?.clone()?;
                    let stored = if bits == 64 {
                        value
                    } else {
                        ops.push(format!(
                            "    %fill{id} = arith.trunci {value} : i64 to i{bits}"
                        ));
                        format!("%fill{id}")
                    };
                    ops.push(format!("    %flb{id} = arith.constant 0 : index"));
                    ops.push(format!("    %fub{id} = arith.constant {count} : index"));
                    ops.push(format!("    %fst{id} = arith.constant 1 : index"));
                    ops.push(format!(
                        "    scf.for %fi{id} = %flb{id} to %fub{id} step %fst{id} {{"
                    ));
                    ops.push(format!(
                        "      %fix{id} = arith.index_cast %fi{id} : index to i64"
                    ));
                    ops.push(format!("      %fat{id} = llvm.getelementptr %slot{id}[%fix{id}] : (!llvm.ptr, i64) -> !llvm.ptr, i{bits}"));
                    ops.push(format!(
                        "      llvm.store {stored}, %fat{id} : i{bits}, !llvm.ptr"
                    ));
                    ops.push("    }".to_owned());
                    ops.push(format!(
                        "    %arr{id} = llvm.ptrtoint %slot{id} : !llvm.ptr to i64"
                    ));
                    Some(format!("%arr{id}"))
                }
                CheckedSourceBodyKind::SubArray { base, start } => {
                    let SourceType::Array { id: array } = expr.ty else {
                        return None;
                    };
                    let element = *self.file.instances.get(array as usize)?.arguments.first()?;
                    let (bits, _) = self.memory_element(&element)?;
                    let address = values.get(*base as usize)?.clone()?;
                    let start = values.get(*start as usize)?.clone()?;
                    ops.push(format!(
                        "    %sbase{id} = llvm.inttoptr {address} : i64 to !llvm.ptr"
                    ));
                    ops.push(format!(
                        "    %smoved{id} = llvm.getelementptr %sbase{id}[{start}] : (!llvm.ptr, i64) -> !llvm.ptr, i{bits}"
                    ));
                    ops.push(format!(
                        "    %sint{id} = llvm.ptrtoint %smoved{id} : !llvm.ptr to i64"
                    ));
                    Some(format!("%sint{id}"))
                }
                // The literal's length, and the address of its bytes in a read-only global.
                CheckedSourceBodyKind::TextBytes { text } => {
                    let index = {
                        let mut texts = self.texts.borrow_mut();
                        match texts
                            .iter()
                            .position(|known| known.as_slice() == text.as_bytes())
                        {
                            Some(index) => index,
                            None => {
                                texts.push(text.as_bytes().to_vec());
                                texts.len() - 1
                            }
                        }
                    };
                    ops.push(format!(
                        "    %tlen{id} = arith.constant {} : i64",
                        text.len()
                    ));
                    ops.push(format!(
                        "    %tptr{id} = llvm.mlir.addressof @gin.text.{index} : !llvm.ptr"
                    ));
                    ops.push(format!(
                        "    %taddr{id} = llvm.ptrtoint %tptr{id} : !llvm.ptr to i64"
                    ));
                    Some(format!("%tlen{id}, %taddr{id}"))
                }
                // Refused up front in `lower_function`; never lowered to anything.
                CheckedSourceBodyKind::Hole => return None,
                // Resolved to a call of the concrete provider before lowering; none remains here.
                CheckedSourceBodyKind::BoundCall { .. } => return None,
            };
            values[id] = value;
        }
        Some(())
    }

    /// `for counter in start to end`, inclusive, as an `scf.for` that yields what it carries.
    #[allow(clippy::too_many_arguments)] // the lowering walk threads its state explicitly
    fn lower_loop(
        &self,
        body: &CheckedSourceBody,
        id: usize,
        (start, end, counter, body_start): (u32, u32, u32, u32),
        carried: &[typecheck::CheckedSourceLoopCarry],
        nesting: &[u32],
        values: &mut Vec<Option<String>>,
        ops: &mut Vec<String>,
        declarations: &mut Vec<Declaration>,
    ) -> Option<()> {
        if ![start, end, counter]
            .into_iter()
            .all(|node| fits_i64(&body.expressions[node as usize].ty))
        {
            return None;
        }
        // The upper bound of `scf.for` is exclusive, so the loop is run to `end + 1`; that
        // would wrap if the domain of `end` reaches the largest 64-bit number.
        let SourceType::Integer { upper, .. } = body.expressions[end as usize].ty else {
            return None;
        };
        if upper.to_i128()? >= i128::from(i64::MAX) {
            return None;
        }
        // Each carried value is one register or, for a record, several.
        let widths = self.carry_widths(body, carried)?;
        for (carry, width) in carried.iter().zip(&widths) {
            if *width == 1
                && matches!(
                    body.expressions[carry.placeholder as usize].ty,
                    SourceType::Integer { .. }
                )
                && !fits_i64(&body.expressions[carry.placeholder as usize].ty)
            {
                return None;
            }
        }
        let total: usize = widths.iter().sum();
        let named = |prefix: &str, index: usize| -> Vec<String> {
            if widths[index] == 1 {
                vec![format!("%{prefix}{id}_{index}")]
            } else {
                (0..widths[index])
                    .map(|r| format!("%{prefix}{id}_{index}_{r}"))
                    .collect()
            }
        };
        let low = values.get(start as usize)?.clone()?;
        let high = values.get(end as usize)?.clone()?;
        ops.push(format!("    %one{id} = arith.constant 1 : i64"));
        ops.push(format!("    %last{id} = arith.addi {high}, %one{id} : i64"));
        ops.push(format!(
            "    %lb{id} = arith.index_cast {low} : i64 to index"
        ));
        ops.push(format!(
            "    %ub{id} = arith.index_cast %last{id} : i64 to index"
        ));
        ops.push(format!("    %step{id} = arith.constant 1 : index"));
        // A loop that carries nothing has no results to name.
        let mut header = if total > 0 {
            format!("    %loop{id}")
        } else {
            "    ".to_owned()
        };
        if total > 1 {
            header.push_str(&format!(":{total}"));
        }
        if total > 0 {
            header.push_str(" = ");
        }
        header.push_str(&format!(
            "scf.for %iv{id} = %lb{id} to %ub{id} step %step{id}"
        ));
        if total > 0 {
            let mut accumulators = Vec::new();
            for (index, carry) in carried.iter().enumerate() {
                let initial = values.get(carry.initial as usize)?.clone()?;
                let initial =
                    self.carried_registers(body, carry, initial, format!("fi{id}_{index}"), ops);
                let parts: Vec<&str> = initial.split(", ").collect();
                if parts.len() != widths[index] {
                    return None;
                }
                for (name, part) in named("acc", index).into_iter().zip(parts) {
                    accumulators.push(format!("{name} = {part}"));
                }
            }
            header.push_str(&format!(
                " iter_args({}) -> ({})",
                accumulators.join(", "),
                vec!["i64"; total].join(", ")
            ));
        }
        header.push_str(" {");
        ops.push(header);
        ops.push(format!(
            "      %cnt{id} = arith.index_cast %iv{id} : index to i64"
        ));
        values[counter as usize] = Some(format!("%cnt{id}"));
        for (index, carry) in carried.iter().enumerate() {
            values[carry.placeholder as usize] = self.carried_value(
                body,
                carry,
                named("acc", index),
                format!("fa{id}_{index}"),
                ops,
            );
        }
        self.lower_range(
            body,
            body_start as usize..id,
            nesting[id] + 1,
            nesting,
            values,
            ops,
            declarations,
        )?;
        if total > 0 {
            let mut nexts = Vec::new();
            for (index, carry) in carried.iter().enumerate() {
                let next = values.get(carry.next as usize)?.clone()?;
                let next =
                    self.carried_registers(body, carry, next, format!("fn{id}_{index}"), ops);
                let parts: Vec<String> = next.split(", ").map(str::to_owned).collect();
                if parts.len() != widths[index] {
                    return None;
                }
                nexts.extend(parts);
            }
            ops.push(format!(
                "      scf.yield {} : {}",
                nexts.join(", "),
                vec!["i64"; total].join(", ")
            ));
        }
        ops.push("    }".to_string());
        Some(())
    }

    /// A record field's registers from the value given for it: a 128-bit number is split into
    /// its low and high bits, anything else is coerced to the declared type.
    fn field_registers(
        &self,
        value: &str,
        given: &SourceType,
        expected: &SourceType,
        position: usize,
        ops: &mut Vec<String>,
    ) -> Option<String> {
        if !self.wide_number(expected) {
            return self.coerce(value, given, expected, position, ops);
        }
        let wide = self.as_wide(value, given, &format!("f{position}"), ops);
        Some(split_wide(&wide, format!("f{position}"), ops))
    }

    /// The value a field's `registers` hold, the reverse of `field_registers`.
    fn field_value(
        &self,
        ty: &SourceType,
        registers: Vec<String>,
        id: usize,
        ops: &mut Vec<String>,
    ) -> Option<String> {
        if !self.wide_number(ty) {
            return Some(registers.join(", "));
        }
        let [low, high] = <[String; 2]>::try_from(registers).ok()?;
        Some(join_wide(&[low, high], format!("f{id}"), ops))
    }

    /// A value a loop carries, as the registers it is carried in: a 128-bit number is split
    /// into its low and high bits; any other value is its registers already.
    fn carried_registers(
        &self,
        body: &CheckedSourceBody,
        carry: &typecheck::CheckedSourceLoopCarry,
        value: String,
        name: String,
        ops: &mut Vec<String>,
    ) -> String {
        if self.wide_number(&body.expressions[carry.placeholder as usize].ty) {
            split_wide(&value, name, ops)
        } else {
            value
        }
    }

    /// The value a loop's carried `registers` hold, the reverse of `carried_registers`.
    fn carried_value(
        &self,
        body: &CheckedSourceBody,
        carry: &typecheck::CheckedSourceLoopCarry,
        registers: Vec<String>,
        name: String,
        ops: &mut Vec<String>,
    ) -> Option<String> {
        if !self.wide_number(&body.expressions[carry.placeholder as usize].ty) {
            return Some(registers.join(", "));
        }
        let [low, high] = <[String; 2]>::try_from(registers).ok()?;
        Some(join_wide(&[low, high], name, ops))
    }

    /// `while left <comparison> right do body` as an `scf.while` that carries what the body
    /// assigns. The condition is computed from the carried values in the `before` region and
    /// forwarded with `scf.condition`; the body runs in the `do` region on what it was given.
    /// A region cannot see the other's values, so each names the carried values for itself.
    #[allow(clippy::too_many_arguments)] // the lowering walk threads its state explicitly
    fn lower_while(
        &self,
        body: &CheckedSourceBody,
        id: usize,
        (comparison, negated, left, right, body_start, split): (
            typecheck::InfixOperator,
            bool,
            u32,
            u32,
            u32,
            u32,
        ),
        exit: Option<u32>,
        carried: &[typecheck::CheckedSourceLoopCarry],
        nesting: &[u32],
        values: &mut Vec<Option<String>>,
        ops: &mut Vec<String>,
        declarations: &mut Vec<Declaration>,
    ) -> Option<()> {
        let count = carried.len();
        let operands = [left, right].map(|node| &body.expressions[node as usize].ty);
        let predicate = match (comparison, negated) {
            (typecheck::InfixOperator::Equal, true) => {
                comparison_predicate(comparison, operands).map(|_| "ne")
            }
            _ => comparison_predicate(comparison, operands),
        }?;
        // Each carried value is one register or, for a record, several.
        let widths = self.carry_widths(body, carried)?;
        for (carry, width) in carried.iter().zip(&widths) {
            if *width == 1 && !fits_register(&body.expressions[carry.placeholder as usize].ty) {
                // A domain or pointer is one register; a plain number must fit one.
                if matches!(
                    body.expressions[carry.placeholder as usize].ty,
                    SourceType::Integer { .. }
                ) {
                    return None;
                }
            }
        }
        let total: usize = widths.iter().sum();
        let types = vec!["i64"; total].join(", ");
        // The registers of carry `index`, named `prefix{id}_{index}` (`_{r}` when several).
        let named = |prefix: &str, index: usize| -> Vec<String> {
            if widths[index] == 1 {
                vec![format!("%{prefix}{id}_{index}")]
            } else {
                (0..widths[index])
                    .map(|r| format!("%{prefix}{id}_{index}_{r}"))
                    .collect()
            }
        };
        let mut initials = Vec::new();
        for (index, carry) in carried.iter().enumerate() {
            let initial = values.get(carry.initial as usize)?.clone()?;
            let initial =
                self.carried_registers(body, carry, initial, format!("wi{id}_{index}"), ops);
            let parts: Vec<&str> = initial.split(", ").collect();
            if parts.len() != widths[index] {
                return None;
            }
            for (name, part) in named("acc", index).into_iter().zip(parts) {
                initials.push(format!("{name} = {part}"));
            }
        }
        // A loop that carries nothing has no results to name and no types to forward.
        let mut header = if total > 0 {
            format!("    %loop{id}")
        } else {
            "   ".to_owned()
        };
        if total > 1 {
            header.push_str(&format!(":{total}"));
        }
        if total > 0 {
            header.push_str(&format!(
                " = scf.while ({}) : ({types}) -> ({types}) {{",
                initials.join(", ")
            ));
        } else {
            header.push_str(" scf.while : () -> () {");
        }
        ops.push(header);
        // The condition, from the values carried into the pass.
        for (index, carry) in carried.iter().enumerate() {
            values[carry.placeholder as usize] = self.carried_value(
                body,
                carry,
                named("acc", index),
                format!("wa{id}_{index}"),
                ops,
            );
        }
        self.lower_range(
            body,
            body_start as usize..split as usize,
            nesting[id] + 1,
            nesting,
            values,
            ops,
            declarations,
        )?;
        let left = values.get(left as usize)?.clone()?;
        let right = values.get(right as usize)?.clone()?;
        ops.push(format!(
            "      %wc{id} = arith.cmpi {predicate}, {left}, {right} : i64"
        ));
        // A `return` in the body sets the flag; the loop goes on only while it is still zero.
        let mut condition = format!("%wc{id}");
        if let Some(flag) = exit {
            ops.push(format!("      %wz{id} = arith.constant 0 : i64"));
            ops.push(format!(
                "      %wn{id} = arith.cmpi eq, {}, %wz{id} : i64",
                named("acc", flag as usize).join(", ")
            ));
            ops.push(format!("      %wa{id} = arith.andi %wc{id}, %wn{id} : i1"));
            condition = format!("%wa{id}");
        }
        let forwarded = (0..count)
            .flat_map(|index| named("acc", index))
            .collect::<Vec<_>>()
            .join(", ");
        if total > 0 {
            ops.push(format!(
                "      scf.condition({condition}) {forwarded} : {types}"
            ));
        } else {
            ops.push(format!("      scf.condition({condition})"));
        }
        // The body, on the values the condition let through.
        let arguments = (0..count)
            .flat_map(|index| named("arg", index))
            .map(|name| format!("{name}: i64"))
            .collect::<Vec<_>>()
            .join(", ");
        ops.push("    } do {".to_string());
        if total > 0 {
            ops.push(format!("    ^bb0({arguments}):"));
        }
        for (index, carry) in carried.iter().enumerate() {
            values[carry.placeholder as usize] = self.carried_value(
                body,
                carry,
                named("arg", index),
                format!("wb{id}_{index}"),
                ops,
            );
        }
        self.lower_range(
            body,
            split as usize..id,
            nesting[id] + 1,
            nesting,
            values,
            ops,
            declarations,
        )?;
        let mut nexts = Vec::new();
        for (index, carry) in carried.iter().enumerate() {
            let next = values.get(carry.next as usize)?.clone()?;
            let next = self.carried_registers(body, carry, next, format!("wn{id}_{index}"), ops);
            let parts: Vec<String> = next.split(", ").map(str::to_owned).collect();
            if parts.len() != widths[index] {
                return None;
            }
            nexts.extend(parts);
        }
        if total > 0 {
            ops.push(format!("      scf.yield {} : {types}", nexts.join(", ")));
        } else {
            ops.push("      scf.yield".to_string());
        }
        ops.push("    }".to_string());
        Some(())
    }

    /// The address of element `index` of `pointer`, an `i64` register holding an address.
    fn memory_address(
        &self,
        id: usize,
        pointer: &str,
        index: &str,
        bits: u32,
        ops: &mut Vec<String>,
    ) -> String {
        ops.push(format!(
            "    %base{id} = llvm.inttoptr {pointer} : i64 to !llvm.ptr"
        ));
        ops.push(format!(
            "    %addr{id} = llvm.getelementptr %base{id}[{index}] : (!llvm.ptr, i64) -> !llvm.ptr, i{bits}"
        ));
        format!("%addr{id}")
    }

    /// One `llvm.inline_asm`. Outputs number first, then the symbols in the order the
    /// function names them, then the registers going in; `$name` in the text becomes the
    /// number of that name's operand.
    fn lower_instruction(
        &self,
        call: Instruction<'_>,
        (input, output): (&typecheck::CheckedSourceBodyExpr, &SourceType),
        values: &[Option<String>],
        ops: &mut Vec<String>,
        declarations: &mut Vec<Declaration>,
    ) -> Option<Option<String>> {
        let CheckedSourceBodyKind::Construct { schema, fields } = &input.kind else {
            return None;
        };
        let inputs = self.registers(*schema)?;
        let outputs = self.record_registers(output)?;
        if inputs.len() != fields.len() {
            return None;
        }
        let mut constraints: Vec<String> =
            outputs.iter().map(|name| format!("={{{name}}}")).collect();
        let mut operands = Vec::new();
        let mut types = Vec::new();
        for (index, (_, symbol)) in call.symbols.iter().enumerate() {
            let address = format!("%symbol{}_{index}", call.id);
            self.symbol_address(symbol, &address, ops, declarations)?;
            constraints.push("s".to_owned());
            operands.push(address);
            types.push("!llvm.ptr".to_owned());
        }
        for (register, field) in inputs.iter().zip(fields) {
            constraints.push(format!("{{{register}}}"));
            operands.push(values.get(*field as usize)?.clone()?);
            types.push("i64".to_owned());
        }
        constraints.extend(["~{memory}".to_owned(), "~{cc}".to_owned()]);
        // `;` separates instructions in the text, and each goes on its own line: a newline is
        // what every assembler accepts, and some (Apple's) read `;` as a comment. The text
        // sits in an MLIR string, where a quote and a newline are written as their codes.
        let template = place_symbols(call.text, outputs.len(), call.symbols)?
            .split(';')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(|part| part.replace('"', "\\22"))
            .collect::<Vec<_>>()
            .join("\\0A");
        let (name, result) = match outputs.len() {
            0 => (String::new(), "()".to_owned()),
            1 => (format!("%asm{} = ", call.id), "i64".to_owned()),
            count => (format!("%asm{} = ", call.id), register_struct(count)),
        };
        ops.push(format!(
            "    {name}llvm.inline_asm has_side_effects \"{template}\", \"{}\" {} : ({}) -> {result}",
            constraints.join(","),
            operands.join(", "),
            types.join(", "),
        ));
        Some((!outputs.is_empty()).then(|| format!("%asm{}", call.id)))
    }

    /// The address of the symbol named `symbol` as the pointer `address`. A function this
    /// module defines is taken through a constant of its own type, which the lowering to
    /// LLVM reconciles into its address; any other name is an external symbol, declared
    /// with no signature because only its address is wanted.
    fn symbol_address(
        &self,
        symbol: &str,
        address: &str,
        ops: &mut Vec<String>,
        declarations: &mut Vec<Declaration>,
    ) -> Option<()> {
        // A function of this module, or of a module it imports: the address of one that the
        // module also calls must come from the one declaration the call uses.
        let local = self.file.functions.iter().find(|function| {
            function.instruction.is_none()
                && !compile_time_only(self.file, function)
                && self.defined_name(&function.name) == symbol
        });
        let imported = self.dependencies.iter().find_map(|module| {
            let function = module.checked().functions.iter().find(|function| {
                function.instruction.is_none()
                    && !compile_time_only(module.checked(), function)
                    && format!("{}.{}", module.name(), function.name) == symbol
            })?;
            Some((qualified(module.name(), &function.name), function))
        });
        let found = local
            .map(|function| (self.symbol(&function.name), function, false))
            .or_else(|| imported.map(|(target, function)| (target, function, true)));
        if let Some((target, function, declare)) = found {
            let parameters = vec!["i64"; function.parameters.len()].join(", ");
            let result = match &function.result {
                SourceType::Unit => "()".to_owned(),
                ty => self.machine_type(ty)?.to_owned(),
            };
            if declare && !declarations.iter().any(|known| known.symbol == target) {
                declarations.push(Declaration {
                    symbol: target.clone(),
                    attributes: self.imported_attributes(&target),
                    parameters: function.parameters.len(),
                    results: self.register_width(&function.result)?,
                    external: false,
                });
            }
            ops.push(format!(
                "    {address}_f = func.constant {target} : ({parameters}) -> {result}"
            ));
            ops.push(format!(
                "    {address} = builtin.unrealized_conversion_cast {address}_f : ({parameters}) -> {result} to !llvm.ptr"
            ));
            return Some(());
        }
        let target = mlir_symbol(symbol);
        if !declarations.iter().any(|known| known.symbol == target) {
            declarations.push(Declaration {
                symbol: target.clone(),
                attributes: String::new(),
                parameters: 0,
                results: 0,
                external: true,
            });
        }
        ops.push(format!(
            "    {address} = llvm.mlir.addressof {target} : !llvm.ptr"
        ));
        Some(())
    }

    /// The name a function of this module has at link level, without `@`.
    fn defined_name(&self, name: &str) -> String {
        match self.module.is_empty() {
            true => name.to_owned(),
            false => format!("{}.{name}", self.module),
        }
    }

    fn lower_call(
        &self,
        callee: CheckedSourceCallee,
        operands: &[String],
        results: Option<(&str, usize)>,
        ops: &mut Vec<String>,
        declarations: &mut Vec<Declaration>,
    ) -> Option<()> {
        let (symbol, target) = self.callee(callee)?;
        // A record is several registers, written joined: pass each on its own.
        let operands: Vec<String> = operands
            .iter()
            .flat_map(|operand| operand.split(", ").map(str::to_owned))
            .collect();
        let mut operands = operands;
        let expected = self.callee_parameter_width(callee, target.parameters.iter().copied())?;
        if expected != operands.len() {
            return None;
        }
        // A result holding owned arrays is given back in slots of this function's.
        let slots_wanted = match callee {
            CheckedSourceCallee::Dependency { dependency, .. } if self.module_world_differs() => {
                self.dependency(dependency)?.array_slots(&target.result)?
            }
            _ => self.array_slots(&target.result)?,
        };
        for (_, bytes) in &slots_wanted {
            let mut slots = self.slots.borrow_mut();
            let n = slots.len();
            slots.push(format!(
                "    %rsn{n} = llvm.mlir.constant({bytes} : i64) : i64"
            ));
            slots.push(format!(
                "    %rsp{n} = llvm.alloca %rsn{n} x i8 : (i64) -> !llvm.ptr"
            ));
            drop(slots);
            ops.push(format!(
                "    %rsa{n} = llvm.ptrtoint %rsp{n} : !llvm.ptr to i64"
            ));
            operands.push(format!("%rsa{n}"));
        }
        let operands = &operands[..];
        let foreign = match callee {
            CheckedSourceCallee::Dependency { .. } => true,
            CheckedSourceCallee::Local { function } => {
                self.externals.contains(&(function as usize))
            }
        };
        if foreign && !declarations.iter().any(|known| known.symbol == symbol) {
            declarations.push(Declaration {
                symbol: symbol.clone(),
                attributes: function_attributes(self.purity(callee)),
                parameters: operands.len(),
                results: results.map_or(0, |(_, count)| count),
                external: false,
            });
        }
        let types = vec!["i64"; operands.len()].join(", ");
        let (prefix, result) = match results {
            Some((name, 1)) => (format!("{name} = "), " -> i64".to_string()),
            Some((name, count)) => (
                format!("{name}:{count} = "),
                format!(" -> ({})", vec!["i64"; count].join(", ")),
            ),
            None => (String::new(), " -> ()".to_string()),
        };
        ops.push(format!(
            "    {prefix}func.call {symbol}({}) : ({types}){result}",
            operands.join(", ")
        ));
        Some(())
    }

    fn callee(&self, callee: CheckedSourceCallee) -> Option<(String, &CheckedSourceFunction)> {
        match callee {
            CheckedSourceCallee::Local { function } => {
                let target = self.file.functions.get(function as usize)?;
                Some((self.symbol(&target.name), target))
            }
            CheckedSourceCallee::Dependency {
                dependency,
                function,
            } => {
                let module = self.dependencies.get(dependency as usize)?;
                let target = module.checked().functions.get(function as usize)?;
                Some((qualified(module.name(), &target.name), target))
            }
        }
    }

    /// An `i1` that holds when `value`, a `ty`, is its member `case`.
    fn member_test(
        &self,
        ty: &SourceType,
        value: &str,
        case: &SourceType,
        name: &str,
        ops: &mut Vec<String>,
    ) -> Option<String> {
        let parts: Vec<&str> = value.split(", ").collect();
        match self.sum_form(ty) {
            SumForm::Tagged => {
                let tag = self.tag_in(ty, case)?;
                ops.push(format!("    %{name}t = arith.constant {tag} : i64"));
                ops.push(format!(
                    "    %{name} = arith.cmpi eq, {}, %{name}t : i64",
                    parts.first()?
                ));
            }
            SumForm::Niche {
                carrier,
                register,
                others,
                ..
            } => {
                let held = parts.get(register)?;
                if let Some((_, value)) = others.iter().find(|(other, _)| other == case) {
                    ops.push(format!("    %{name}v = arith.constant {value} : i64"));
                    ops.push(format!(
                        "    %{name} = arith.cmpi eq, {held}, %{name}v : i64"
                    ));
                } else if *case == carrier {
                    // The carrier is every value no other member is: outside each run of their
                    // values, one unsigned compare a run (`held - first >= count`).
                    let mut held_by_carrier = format!("%{name}y");
                    ops.push(format!("    {held_by_carrier} = arith.constant true"));
                    for (k, (first, count)) in value_runs(others.iter().map(|(_, v)| *v))
                        .into_iter()
                        .enumerate()
                    {
                        ops.push(format!("    %{name}f{k} = arith.constant {first} : i64"));
                        ops.push(format!("    %{name}c{k} = arith.constant {count} : i64"));
                        ops.push(format!(
                            "    %{name}o{k} = arith.subi {held}, %{name}f{k} : i64"
                        ));
                        ops.push(format!(
                            "    %{name}n{k} = arith.cmpi uge, %{name}o{k}, %{name}c{k} : i64"
                        ));
                        ops.push(format!(
                            "    %{name}a{k} = arith.andi {held_by_carrier}, %{name}n{k} : i1"
                        ));
                        held_by_carrier = format!("%{name}a{k}");
                    }
                    ops.push(format!(
                        "    %{name} = arith.andi {held_by_carrier}, {held_by_carrier} : i1"
                    ));
                } else {
                    return None;
                }
            }
        }
        Some(format!("%{name}"))
    }

    /// The payload registers of member `case` in `value`, a `ty` known to be that member.
    fn payload_of(&self, ty: &SourceType, value: &str, case: &SourceType) -> Option<String> {
        let parts: Vec<&str> = value.split(", ").filter(|part| !part.is_empty()).collect();
        let mut payload = Vec::new();
        for k in self.payload_registers(ty, self.schema_of(case)?)? {
            payload.push(*parts.get(k)?);
        }
        Some(payload.join(", "))
    }

    /// Member `case`, whose payload registers are `payload`, as a value of the sum `to`. A number
    /// case becomes `to`'s number case.
    fn encode_member(
        &self,
        payload: &str,
        case: &SourceType,
        to: &SourceType,
        id: usize,
        ops: &mut Vec<String>,
    ) -> Option<String> {
        let case = &self.counterpart(case, to)?;
        let width = self.sum_width(to)?;
        let payload: Vec<String> = payload
            .split(", ")
            .filter(|part| !part.is_empty())
            .map(str::to_owned)
            .collect();
        let mut parts = Vec::with_capacity(width);
        let zero = |parts: &mut Vec<String>, ops: &mut Vec<String>| {
            let name = format!("%pad{id}_{}", parts.len());
            ops.push(format!("    {name} = arith.constant 0 : i64"));
            parts.push(name);
        };
        match self.sum_form(to) {
            SumForm::Tagged => {
                let name = format!("%tag{id}");
                ops.push(format!(
                    "    {name} = arith.constant {} : i64",
                    self.tag_in(to, case)?
                ));
                parts.push(name);
                parts.extend(payload);
            }
            SumForm::Niche {
                carrier,
                register,
                others,
                ..
            } => {
                if *case == carrier {
                    parts.extend(payload);
                } else {
                    let (_, value) = others.iter().find(|(other, _)| other == case)?;
                    let name = format!("%niche{id}");
                    ops.push(format!("    {name} = arith.constant {value} : i64"));
                    let mut payload = payload.into_iter();
                    for k in 0..width {
                        if k == register {
                            parts.push(name.clone());
                        } else if let Some(part) = payload.next() {
                            parts.push(part);
                        } else {
                            zero(&mut parts, ops);
                        }
                    }
                    if payload.next().is_some() {
                        return None;
                    }
                }
            }
        }
        while parts.len() < width {
            zero(&mut parts, ops);
        }
        (parts.len() == width).then(|| parts.join(", "))
    }

    /// `value`, a `from`, as a `to`, member by member: which member it is, then that member
    /// built in `to`'s form. A member `to` does not hold cannot be there.
    fn reencode(
        &self,
        value: &str,
        from: &SourceType,
        to: &SourceType,
        id: usize,
        ops: &mut Vec<String>,
    ) -> Option<String> {
        self.reencode_into(
            value,
            from,
            self,
            to,
            |case| self.counterpart(case, to),
            id,
            ops,
        )
    }

    /// [`Self::reencode`] into a `to` of `there`, another module's view: `target` is the member of
    /// `to` that a member of `from` is, if `to` holds it.
    #[allow(clippy::too_many_arguments)]
    fn reencode_into(
        &self,
        value: &str,
        from: &SourceType,
        there: &Context<'_>,
        to: &SourceType,
        target: impl Fn(&SourceType) -> Option<SourceType>,
        id: usize,
        ops: &mut Vec<String>,
    ) -> Option<String> {
        let cases = self.sum_cases(from)?;
        let mut chosen: Option<String> = None;
        for (k, case) in cases.iter().enumerate().rev() {
            let Some(member) = target(case) else {
                continue;
            };
            let payload = self.payload_of(from, value, case)?;
            let encoded = there.encode_member(&payload, &member, to, id * 64 + k, ops)?;
            chosen = Some(match chosen {
                None => encoded,
                Some(rest) => {
                    let test = self.member_test(from, value, case, &format!("re{id}_{k}"), ops)?;
                    self.select_registers(&format!("re{id}_{k}s"), &test, &encoded, &rest, ops)?
                }
            });
        }
        chosen
    }

    /// [`Self::coerce`] for an argument of `callee`. A parameter of another module's function is
    /// typed in that module's instance table, not this file's: a member going where an imported
    /// sum is expected is placed by that module's view of the sum, found through the member's name.
    fn coerce_argument(
        &self,
        callee: CheckedSourceCallee,
        value: &str,
        given: &SourceType,
        expected: &SourceType,
        id: usize,
        ops: &mut Vec<String>,
    ) -> Option<String> {
        let CheckedSourceCallee::Dependency { dependency, .. } = callee else {
            return self.coerce(value, given, expected, id, ops);
        };
        if self.schema_of(expected).is_some() || !matches!(expected, SourceType::Sum { .. }) {
            return self.coerce(value, given, expected, id, ops);
        }
        let there = self.dependency_context(dependency)?;
        if matches!(given, SourceType::Sum { .. }) {
            if self.same_form_there(callee, given, expected)? {
                return Some(value.to_owned());
            }
            let targets = there.sum_cases(expected)?;
            let target = |case: &SourceType| {
                let tag = self.case_identity(case)?;
                targets
                    .iter()
                    .find(|member| there.case_identity(member) == Some(tag))
                    .copied()
            };
            return self.reencode_into(value, given, &there, expected, target, id, ops);
        }
        let local = self.schema_of(given)?;
        let member_name = &self.file.aggregates.get(local as usize)?.name;
        let foreign = there.file;
        let member = foreign
            .aggregates
            .iter()
            .position(|aggregate| &aggregate.name == member_name)? as u32;
        let from = foreign.instances.iter().position(|instance| {
            matches!(instance.head, CheckedSourceInstanceHead::Nominal { schema } if schema == member)
                && instance.arguments.is_empty()
        })?;
        there.coerce(
            value,
            &SourceType::Aggregate { id: from as u32 },
            expected,
            id,
            ops,
        )
    }

    /// `value`, held as a `from`, in the shape a `to` is passed in. A member going where its
    /// sum is expected becomes tag, payload and zero padding; anything else must already be so.
    fn coerce(
        &self,
        value: &str,
        from: &SourceType,
        to: &SourceType,
        id: usize,
        ops: &mut Vec<String>,
    ) -> Option<String> {
        if from == to {
            return Some(value.to_owned());
        }
        if let (SourceType::Sum { .. }, SourceType::Sum { .. }) = (from, to) {
            return self.widen_sum(value, from, to, id, ops);
        }
        if let Some(placed) = self.into_number_case(value, from, to, id, ops) {
            return Some(placed);
        }
        if !matches!(to, SourceType::Sum { .. }) || !matches!(from, SourceType::Aggregate { .. }) {
            return Some(value.to_owned());
        }
        let member = self.schema_of(from)?;
        let holds = self
            .sum_cases(to)?
            .iter()
            .any(|variant| self.schema_of(variant) == Some(member));
        if !holds {
            return None;
        }
        // A member with nothing in it is held as its tag alone, which `to` may not use.
        let payload = if self.nullary(member) { "" } else { value };
        self.encode_member(payload, from, to, id, ops)
    }

    /// `value`, a `from` union, as a `to` union holding all its cases. When every member has
    /// the same tag in both and payloads start after the tag in both, the registers are kept and
    /// zeros pad them to the wider union's width.
    fn widen_sum(
        &self,
        value: &str,
        from: &SourceType,
        to: &SourceType,
        id: usize,
        ops: &mut Vec<String>,
    ) -> Option<String> {
        // A tag is a member's place in its own union, and a niche is the union's own: unless
        // both are tagged alike, the value is rebuilt member by member.
        if self.sum_form(from) != SumForm::Tagged
            || self.sum_form(to) != SumForm::Tagged
            || !self.same_tags(from, to)?
        {
            return self.reencode(value, from, to, id, ops);
        }
        let narrow = &self.sum_cases(from)?;
        let wide = &self.sum_cases(to)?;
        let number = |schema: Option<u32>| {
            schema
                .and_then(|schema| self.file.aggregates.get(schema as usize))
                .is_some_and(|aggregate| aggregate.name.ends_with(".#number"))
        };
        let holds = narrow.iter().all(|case| {
            let case = self.schema_of(case);
            case.is_some()
                && wide.iter().any(|other| {
                    self.schema_of(other) == case || (number(case) && number(self.schema_of(other)))
                })
        });
        if !holds {
            // A union narrowed to a smaller one holding the case it is known to be (the arm of a
            // `when` that names that union): the payload past the smaller one's width is dropped.
            let fits = wide.iter().all(|case| {
                let case = self.schema_of(case);
                narrow.iter().any(|other| self.schema_of(other) == case)
            });
            if !fits {
                return None;
            }
            let width = self.sum_width(to)?;
            let parts: Vec<&str> = value.split(", ").filter(|part| !part.is_empty()).collect();
            return (parts.len() >= width).then(|| parts[..width].join(", "));
        }
        let width = self.sum_width(to)?;
        let mut parts: Vec<String> = value
            .split(", ")
            .filter(|part| !part.is_empty())
            .map(str::to_owned)
            .collect();
        if parts.len() != self.sum_width(from)? || parts.len() > width {
            return None;
        }
        while parts.len() < width {
            let name = format!("%widen{id}_{}", parts.len());
            ops.push(format!("    {name} = arith.constant 0 : i64"));
            parts.push(name);
        }
        Some(parts.join(", "))
    }

    /// `value`, a number (an integer or a domain's), as the number case of the sum `to`: the
    /// case's tag, the number, and zero padding. `None` when `to` holds no numbers.
    fn into_number_case(
        &self,
        value: &str,
        from: &SourceType,
        to: &SourceType,
        id: usize,
        ops: &mut Vec<String>,
    ) -> Option<String> {
        if !matches!(to, SourceType::Sum { .. }) {
            return None;
        }
        let number = matches!(from, SourceType::Integer { .. })
            || self.schema_of(from).is_some_and(|schema| {
                self.file
                    .aggregates
                    .get(schema as usize)
                    .is_some_and(|aggregate| aggregate.kind == AggregateKind::Domain)
            });
        if !number || self.register_width(from)? != 1 || is_wide(from) {
            return None;
        }
        let variants = &self.sum_cases(to)?;
        let (member, number_case) = variants.iter().find_map(|variant| {
            let schema = self.schema_of(variant)?;
            self.file
                .aggregates
                .get(schema as usize)?
                .name
                .ends_with(".#number")
                .then_some((schema, *variant))
        })?;
        let field = self.file.aggregates.get(member as usize)?.fields.first()?;
        // A parameter number case holds what its instance was made with.
        let arguments = self.member_arguments(to, member)?;
        let held = match field.ty {
            SourceType::Generic { index } => *arguments.get(index as usize)?,
            other => other,
        };
        if self.member_field_width(field, &arguments)? != 1 || is_wide(&held) {
            return None;
        }
        self.encode_member(value, &number_case, to, id, ops)
    }

    /// `then_value` or `else_value` by `condition`, register by register.
    fn select_registers(
        &self,
        id: &str,
        condition: &str,
        then_value: &str,
        else_value: &str,
        ops: &mut Vec<String>,
    ) -> Option<String> {
        let then_parts: Vec<&str> = then_value.split(", ").collect();
        let else_parts: Vec<&str> = else_value.split(", ").collect();
        if then_parts.len() != else_parts.len() {
            return None;
        }
        if then_parts.len() == 1 {
            let name = format!("%{id}");
            ops.push(format!(
                "    {name} = arith.select {condition}, {then_value}, {else_value} : i64"
            ));
            return Some(name);
        }
        let mut names = Vec::new();
        for (k, (then_part, else_part)) in then_parts.iter().zip(&else_parts).enumerate() {
            let name = format!("%{id}_{k}");
            ops.push(format!(
                "    {name} = arith.select {condition}, {then_part}, {else_part} : i64"
            ));
            names.push(name);
        }
        Some(names.join(", "))
    }

    /// The registers a call gives back for the places it was lent `mut`.
    fn mutated_width(&self, callee: CheckedSourceCallee) -> Option<usize> {
        let target = self.callee(callee)?.1;
        let mut chosen = Vec::new();
        for &parameter in &target.mutated {
            chosen.push(*target.parameters.get(parameter as usize)?);
        }
        self.callee_parameter_width(callee, chosen.into_iter())
    }

    /// A copy of the definition of `declaration`, a function of another module, for LLVM to
    /// inline, when [`Facts::copyable`], and the functions of that module the copy calls, which
    /// are copyable too. Its linkage is `available_externally`, so the copy is never emitted
    /// itself, and a call LLVM keeps still goes to the module that defines it.
    fn inline_copy(&self, declaration: &Declaration) -> Option<(String, Vec<Declaration>)> {
        if declaration.external {
            return None;
        }
        let (dependency, function) =
            self.dependencies
                .iter()
                .enumerate()
                .find_map(|(dependency, module)| {
                    let function = module.checked().functions.iter().position(|function| {
                        qualified(module.name(), &function.name) == declaration.symbol
                    })?;
                    Some((dependency as u32, function))
                })?;
        if !self.copyable(dependency, function) {
            return None;
        }
        let module = self.dependencies.get(dependency as usize)?;
        // Every function the copy calls is defined in its module, not in this one.
        let defined_there: BTreeSet<usize> = (0..module.checked().functions.len()).collect();
        let there = Context {
            module: module.name(),
            facts: self.dependency(dependency)?,
            externals: &defined_there,
            texts: std::cell::RefCell::new(Vec::new()),
            slots: std::cell::RefCell::new(Vec::new()),
        };
        let signature = there.file.functions.get(function)?;
        let body = there.file.bodies.get(function)?.as_ref()?;
        let mut needed = Vec::new();
        let text = there.lower_function(signature, body, &mut needed).ok()?;
        if !there.texts.borrow().is_empty() {
            return None;
        }
        let (header, rest) = text.split_once(" attributes {")?;
        Some((
            format!(
                "{header} attributes {{llvm.linkage = #llvm.linkage<available_externally>, {rest}"
            ),
            needed,
        ))
    }

    /// The module `dependency` of this one, lowered as its own file.
    fn dependency_context(&self, dependency: u32) -> Option<Context<'_>> {
        let module = self.dependencies.get(dependency as usize)?;
        Some(Context {
            module: module.name(),
            facts: self.dependency(dependency)?,
            externals: self.externals,
            texts: std::cell::RefCell::new(Vec::new()),
            slots: std::cell::RefCell::new(Vec::new()),
        })
    }

    /// The attributes a function of another module named `@"module.name"` is declared with.
    fn imported_attributes(&self, target: &str) -> String {
        let found =
            self.dependencies
                .iter()
                .enumerate()
                .find_map(|(dependency, module)| {
                    let function =
                        module.checked().functions.iter().position(|function| {
                            qualified(module.name(), &function.name) == target
                        })?;
                    Some(CheckedSourceCallee::Dependency {
                        dependency: dependency as u32,
                        function: function as u32,
                    })
                });
        function_attributes(found.map_or(Purity::NONE, |callee| self.purity(callee)))
    }

    /// `%c{id}` chooses between two arms, each lowered inside its own branch of an `scf.if`
    /// that yields the arm's value: an arm that runs an instruction runs it only when taken.
    #[allow(clippy::too_many_arguments)] // the lowering walk threads its state explicitly
    fn lower_branches(
        &self,
        body: &CheckedSourceBody,
        id: usize,
        (then_range, then_value): (std::ops::Range<usize>, u32),
        (else_range, else_value): (std::ops::Range<usize>, u32),
        (width, result_ty): (usize, &SourceType),
        nesting: &[u32],
        values: &mut Vec<Option<String>>,
        ops: &mut Vec<String>,
        declarations: &mut Vec<Declaration>,
    ) -> Option<Option<String>> {
        let level = nesting[id] + 1;
        if width == 0 {
            // Nothing to yield: the branches run for their effects.
            ops.push(format!("    scf.if %c{id} {{"));
            self.lower_range(body, then_range, level, nesting, values, ops, declarations)?;
            ops.push("    } else {".to_string());
            self.lower_range(body, else_range, level, nesting, values, ops, declarations)?;
            ops.push("    }".to_string());
            return Some(None);
        }
        // Each branch yields the registers of the result: an arm of another member is padded to
        // the result's shape inside its own branch. A number one of whose arms needs 128 bits is
        // held in 128 in both.
        let wide = is_wide(result_ty);
        let width = if wide { 1 } else { width };
        let types = if wide {
            "i128".to_owned()
        } else {
            vec!["i64"; width].join(", ")
        };
        let results = if width > 1 {
            format!("%s{id}:{width}")
        } else {
            format!("%s{id}")
        };
        ops.push(format!("    {results} = scf.if %c{id} -> ({types}) {{"));
        for (branch, range, value, last) in [
            (0, then_range, then_value, false),
            (1, else_range, else_value, true),
        ] {
            self.lower_range(body, range, level, nesting, values, ops, declarations)?;
            let given = values.get(value as usize)?.clone()?;
            let given_ty = &body.expressions[value as usize].ty;
            let given = if wide {
                widened(&given, given_ty, id * 4 + 2 + branch, ops)
            } else {
                self.coerce(&given, given_ty, result_ty, id * 64 + 2 + branch, ops)?
            };
            ops.push(format!("      scf.yield {given} : {types}"));
            if !last {
                ops.push("    } else {".to_string());
            }
        }
        ops.push("    }".to_string());
        Some(Some(if width > 1 {
            (0..width)
                .map(|k| format!("%s{id}#{k}"))
                .collect::<Vec<_>>()
                .join(", ")
        } else {
            format!("%s{id}")
        }))
    }

    /// The C `main` the linker needs: call the entry and return its exit status.
    fn entry_shim(&self, entry: u32) -> Result<String, LowerNextError> {
        let function = self
            .file
            .functions
            .get(entry as usize)
            .ok_or_else(|| LowerNextError::MissingBody("`#entry`".to_owned()))?;
        let symbol = self.symbol(&function.name);
        let unsupported = || LowerNextError::Unsupported {
            function: function.name.clone(),
        };
        let body = match &function.result {
            SourceType::Unit => format!(
                "    func.call {symbol}() : () -> ()\n    %status = arith.constant 0 : i32\n"
            ),
            ty => {
                integer_type(ty).ok_or_else(unsupported)?;
                format!(
                    "    %value = func.call {symbol}() : () -> i64\n\
                     \x20   %status = arith.trunci %value : i64 to i32\n"
                )
            }
        };
        assert!(function.parameters.is_empty());
        Ok(format!(
            "  func.func @main() -> i32 {{\n{body}    return %status : i32\n  }}\n"
        ))
    }

    fn symbol(&self, name: &str) -> String {
        match name.strip_prefix(mono::ABSOLUTE) {
            Some(absolute) => format!("@\"{absolute}\""),
            None => qualified(self.module, name),
        }
    }

    /// An instance whose signature does not travel in registers cannot be lowered: say which
    /// instance and who asked for it, not only that a construct is unsupported.
    fn check_instance_fits(
        &self,
        world: &mono::World<'_>,
        index: usize,
    ) -> Result<(), LowerNextError> {
        let function = world.function(index);
        let mut types: Vec<(&str, SourceType)> = vec![("result", function.result)];
        types.extend(function.parameters.iter().map(|ty| ("a parameter", *ty)));
        for (what, ty) in types {
            if self.register_width(&ty).is_some() {
                continue;
            }
            let need = world.flat_width(ty);
            let detail = match need {
                Some(need) if need > REGISTER_LIMIT => {
                    format!("{what} needs {need} registers and only {REGISTER_LIMIT} are passed")
                }
                _ => format!("{what} has no register form"),
            };
            return Err(LowerNextError::Generic(format!(
                "the instance `{}` cannot be lowered: {detail} (requested by {})",
                function.name.trim_start_matches(mono::ABSOLUTE),
                world.chain(index)
            )));
        }
        Ok(())
    }
}

/// `@name` for a bare single-file symbol, `@"module.name"` otherwise.
fn qualified(module: &str, name: &str) -> String {
    match module.is_empty() {
        true => format!("@{name}"),
        false => format!("@\"{module}.{name}\""),
    }
}

fn declare(declaration: &Declaration) -> String {
    if declaration.external {
        return format!("  llvm.func {}()\n", declaration.symbol);
    }
    let types = vec!["i64"; declaration.parameters].join(", ");
    let result = match declaration.results {
        0 => String::new(),
        1 => " -> i64".to_owned(),
        count => format!(" -> ({})", vec!["i64"; count].join(", ")),
    };
    format!(
        "  func.func private {}({types}){result} attributes {{{}}}\n",
        declaration.symbol, declaration.attributes
    )
}

/// The node the single `return` statement yields, when the body is that one shape.
fn returned_value(body: &CheckedSourceBody) -> Option<u32> {
    let root = body.expressions.get(body.root as usize)?;
    let CheckedSourceBodyKind::Block { statements, result } = &root.kind else {
        // A body written as one expression returns that expression.
        return Some(body.root);
    };
    if statements.len() != 1 || *result != statements[0] {
        return None;
    }
    let last = statements[0];
    match body.expressions.get(last as usize)?.kind {
        CheckedSourceBodyKind::Return { value } => Some(value),
        _ => None,
    }
}

/// Reduce `x` into `lower..=upper` modulo the range width: the congruent value inside it.
/// `operand` is the interval `x` was proved to lie in; every intermediate must fit `i64`.
fn lower_wrap(
    id: usize,
    (low, high): (i128, i128),
    operand: &SourceType,
    x: &str,
    ops: &mut Vec<String>,
) -> Option<Option<String>> {
    let width = high.checked_sub(low)?.checked_add(1)?;
    let SourceType::Integer {
        lower: from,
        upper: to,
    } = operand
    else {
        return None;
    };
    let (from, to) = (from.to_i128()?, to.to_i128()?);
    // x - low, then the remainder plus one width, must stay inside i64.
    let reach = [from.checked_sub(low)?, to.checked_sub(low)?]
        .into_iter()
        .chain([width.checked_mul(2)?])
        .map(i128::unsigned_abs);
    if width > i128::from(i64::MAX) / 2 || reach.into_iter().any(|r| r > i64::MAX as u128 / 2) {
        return None;
    }
    let (low, width) = (i64::try_from(low).ok()?, i64::try_from(width).ok()?);
    ops.push(format!("    %w{id}_lo = arith.constant {low} : i64"));
    ops.push(format!("    %w{id}_wd = arith.constant {width} : i64"));
    ops.push(format!("    %w{id}_d = arith.subi {x}, %w{id}_lo : i64"));
    ops.push(format!(
        "    %w{id}_r = arith.remsi %w{id}_d, %w{id}_wd : i64"
    ));
    ops.push(format!(
        "    %w{id}_p = arith.addi %w{id}_r, %w{id}_wd : i64"
    ));
    ops.push(format!(
        "    %w{id}_m = arith.remsi %w{id}_p, %w{id}_wd : i64"
    ));
    ops.push(format!(
        "    %w{id}_out = arith.addi %w{id}_m, %w{id}_lo : i64"
    ));
    Some(Some(format!("%w{id}_out")))
}

/// `text` with each `$name` replaced by the number of that name's operand, which follow the
/// `outputs` results. A name that is not given a symbol makes it `None`.
fn place_symbols(text: &str, outputs: usize, symbols: &[(String, String)]) -> Option<String> {
    let mut placed = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('$') {
        placed.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        let end = rest
            .bytes()
            .position(|byte| !(byte.is_ascii_alphanumeric() || byte == b'_'))
            .unwrap_or(rest.len());
        let index = symbols.iter().position(|(name, _)| name == &rest[..end])?;
        placed.push_str(&format!("${{{}}}", outputs + index));
        rest = &rest[end..];
    }
    placed.push_str(rest);
    Some(placed)
}

/// `@name`, quoted when it holds more than letters, digits and `_`.
fn mlir_symbol(name: &str) -> String {
    let plain = !name.starts_with(|first: char| first.is_ascii_digit())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
    match plain {
        true => format!("@{name}"),
        false => format!("@\"{name}\""),
    }
}

/// Whether `function` takes or returns text, or a record that holds text, which exists only
/// while compiling.
fn compile_time_only(
    file: &typecheck::CheckedSourceFile,
    function: &CheckedSourceFunction,
) -> bool {
    let holds_text = |ty: &SourceType| match ty {
        SourceType::Text => true,
        SourceType::Aggregate { id } => file
            .instances
            .get(*id as usize)
            .and_then(|instance| match instance.head {
                typecheck::CheckedSourceInstanceHead::Nominal { schema } => {
                    file.aggregates.get(schema as usize)
                }
                _ => None,
            })
            .is_some_and(|aggregate| {
                aggregate
                    .fields
                    .iter()
                    .any(|field| field.ty == SourceType::Text)
            }),
        _ => false,
    };
    holds_text(&function.result) || function.parameters.iter().any(holds_text)
}

/// The comparison for operands of these types: signed when both fit `i64`, unsigned when both
/// are within `0..=u64::MAX` (an address-sized number), otherwise none.
fn comparison_predicate(
    comparison: typecheck::InfixOperator,
    operands: [&SourceType; 2],
) -> Option<&'static str> {
    use typecheck::InfixOperator as Op;
    let (signed, unsigned) = if operands.iter().all(|ty| fits_i64(ty)) {
        (true, false)
    } else {
        (false, operands.iter().all(|ty| fits_u64(ty)))
    };
    match (comparison, signed, unsigned) {
        (Op::Equal, true, _) | (Op::Equal, _, true) => Some("eq"),
        (Op::Less, true, _) => Some("slt"),
        (Op::LessOrEqual, true, _) => Some("sle"),
        (Op::Greater, true, _) => Some("sgt"),
        (Op::GreaterOrEqual, true, _) => Some("sge"),
        (Op::Less, _, true) => Some("ult"),
        (Op::LessOrEqual, _, true) => Some("ule"),
        (Op::Greater, _, true) => Some("ugt"),
        (Op::GreaterOrEqual, _, true) => Some("uge"),
        _ => None,
    }
}

/// `%c{id}`: the comparison of two nodes, in 128 bits when either is wider than a register.
fn compare_nodes(
    comparison: typecheck::InfixOperator,
    (left, right): (u32, u32),
    body: &CheckedSourceBody,
    values: &[Option<String>],
    id: usize,
    ops: &mut Vec<String>,
) -> Option<()> {
    use typecheck::InfixOperator as Op;
    let types = [left, right].map(|node| &body.expressions[node as usize].ty);
    let (left_value, right_value) = (
        values.get(left as usize)?.clone()?,
        values.get(right as usize)?.clone()?,
    );
    let predicate = comparison_predicate(comparison, types);
    if types.iter().all(|ty| fits_wide(ty))
        && (types.iter().any(|ty| is_wide(ty)) || predicate.is_none())
    {
        // Bits above 2^127 read as negative when signed: a number past `i128::MAX` is compared
        // unsigned, which needs every operand non-negative.
        let signed = types.iter().all(|ty| fits_i128(ty));
        if !signed && !types.iter().all(|ty| non_negative(ty)) {
            return None;
        }
        let predicate = match (comparison, signed) {
            (Op::Equal, _) => "eq",
            (Op::Less, true) => "slt",
            (Op::LessOrEqual, true) => "sle",
            (Op::Greater, true) => "sgt",
            (Op::GreaterOrEqual, true) => "sge",
            (Op::Less, false) => "ult",
            (Op::LessOrEqual, false) => "ule",
            (Op::Greater, false) => "ugt",
            (Op::GreaterOrEqual, false) => "uge",
            _ => return None,
        };
        let left_value = widened(&left_value, types[0], id * 2 + 100_000, ops);
        let right_value = widened(&right_value, types[1], id * 2 + 100_001, ops);
        ops.push(format!(
            "    %c{id} = arith.cmpi {predicate}, {left_value}, {right_value} : i128"
        ));
        return Some(());
    }
    let predicate = predicate?;
    let probability = holding_probability(body, comparison, (left, right));
    let name = match probability {
        Some(_) => format!("%c{id}r"),
        None => format!("%c{id}"),
    };
    ops.push(format!(
        "    {name} = arith.cmpi {predicate}, {left_value}, {right_value} : i64"
    ));
    if let Some(probability) = probability {
        ops.push(format!("    %c{id}t = arith.constant true"));
        ops.push(format!(
            "    %c{id} = \"llvm.intr.expect.with.probability\"({name}, %c{id}t) <{{prob = {probability:.6} : f64}}> : (i1, i1) -> i1"
        ));
    }
    Some(())
}

/// The operation of `operator` when its low 128 bits depend only on its operands' low 128 bits.
fn modular_operation(operator: CheckedArithmetic) -> Option<&'static str> {
    match operator {
        CheckedArithmetic::Add => Some("arith.addi"),
        CheckedArithmetic::Subtract => Some("arith.subi"),
        CheckedArithmetic::Multiply => Some("arith.muli"),
        CheckedArithmetic::BitAnd => Some("arith.andi"),
        CheckedArithmetic::BitOr => Some("arith.ori"),
        CheckedArithmetic::BitXor => Some("arith.xori"),
        CheckedArithmetic::ShiftLeft => Some("arith.shli"),
        _ => None,
    }
}

/// One `i128` from its two registers, low bits first.
fn join_wide(parts: &[String; 2], id: impl std::fmt::Display, ops: &mut Vec<String>) -> String {
    let name = format!("%jw{id}");
    ops.push(format!(
        "    {name}_l = arith.extui {} : i64 to i128",
        parts[0]
    ));
    ops.push(format!(
        "    {name}_h = arith.extui {} : i64 to i128",
        parts[1]
    ));
    ops.push(format!("    {name}_k = arith.constant 64 : i128"));
    ops.push(format!(
        "    {name}_s = arith.shli {name}_h, {name}_k : i128"
    ));
    ops.push(format!("    {name} = arith.ori {name}_l, {name}_s : i128"));
    name
}

/// The two registers of an `i128`, low bits first, joined as a record's are.
fn split_wide(value: &str, id: impl std::fmt::Display, ops: &mut Vec<String>) -> String {
    let name = format!("%sw{id}");
    ops.push(format!("    {name}_l = arith.trunci {value} : i128 to i64"));
    ops.push(format!("    {name}_k = arith.constant 64 : i128"));
    ops.push(format!(
        "    {name}_s = arith.shrui {value}, {name}_k : i128"
    ));
    ops.push(format!(
        "    {name}_h = arith.trunci {name}_s : i128 to i64"
    ));
    format!("{name}_l, {name}_h")
}

/// Whether node `id` is inside the body of a loop of `body`.
fn inside_loop(body: &CheckedSourceBody, id: usize) -> bool {
    body.expressions
        .iter()
        .enumerate()
        .any(|(at, expr)| match &expr.kind {
            CheckedSourceBodyKind::Loop { body_start, .. }
            | CheckedSourceBodyKind::While { body_start, .. } => {
                (*body_start as usize..at).contains(&id)
            }
            _ => false,
        })
}

/// Copy `bytes` bytes from the address in `source` to the address in `target` (both `i64`).
fn copy_bytes(name: &str, source: &str, target: &str, bytes: u64, ops: &mut Vec<String>) {
    ops.push(format!(
        "    %cps{name} = llvm.inttoptr {source} : i64 to !llvm.ptr"
    ));
    ops.push(format!(
        "    %cpt{name} = llvm.inttoptr {target} : i64 to !llvm.ptr"
    ));
    ops.push(format!(
        "    %cpn{name} = llvm.mlir.constant({bytes} : i64) : i64"
    ));
    ops.push(format!("    \"llvm.intr.memcpy\"(%cpt{name}, %cps{name}, %cpn{name}) <{{isVolatile = false}}> : (!llvm.ptr, !llvm.ptr, i64) -> ()"));
}

/// A shift by the register's width or more is undefined in the machine: the amount must be
/// provably below `bits`, not only below what the checker allows.
fn shift_below(amount: &SourceType, bits: i128) -> Option<bool> {
    let SourceType::Integer { lower, upper } = *amount else {
        return None;
    };
    let (lower, upper) = (lower.to_i128()?, upper.to_i128()?);
    Some(lower >= 0 && upper < bits)
}

fn integer_contains(ty: &SourceType, value: i64) -> bool {
    matches!(ty, SourceType::Integer { lower, upper }
        if lower.to_i64().is_some_and(|lower| lower <= value)
            && upper.to_i64().is_some_and(|upper| value <= upper))
}

// LLVM's signed remainder is undefined for MIN % -1, but n % 1 gives the same zero result.
fn remainder_divisor(value: &str, id: usize, ops: &mut Vec<String>) -> String {
    let divisor = format!("%rem_divisor{id}");
    ops.push(format!(
        "    %rem_negative_one{id} = arith.constant -1 : i64"
    ));
    ops.push(format!("    %rem_one{id} = arith.constant 1 : i64"));
    ops.push(format!(
        "    %rem_negative{id} = arith.cmpi eq, {value}, %rem_negative_one{id} : i64"
    ));
    ops.push(format!(
        "    {divisor} = arith.select %rem_negative{id}, %rem_one{id}, {value} : i64"
    ));
    divisor
}

fn non_negative(ty: &SourceType) -> bool {
    matches!(ty, SourceType::Integer { lower, .. } if lower.to_i128().is_some_and(|lower| lower >= 0))
}

fn fits_i128(ty: &SourceType) -> bool {
    matches!(ty, SourceType::Integer { lower, upper } if lower.to_i128().is_some() && upper.to_i128().is_some())
}

/// `value` as a 128-bit number: itself when its type is wider than a register, else extended
/// (sign for a signed register, zero for an unsigned one).
fn widened(value: &str, ty: &SourceType, id: usize, ops: &mut Vec<String>) -> String {
    if is_wide(ty) {
        return value.to_owned();
    }
    let name = format!("%wide{id}");
    let extend = if fits_i64(ty) {
        "arith.extsi"
    } else {
        "arith.extui"
    };
    ops.push(format!("    {name} = {extend} {value} : i64 to i128"));
    name
}

/// The register holding `value`: unsigned values above `i64::MAX` keep their bit pattern.
fn register_bits(value: i128) -> Option<i64> {
    i64::try_from(value)
        .ok()
        .or_else(|| u64::try_from(value).ok().map(|bits| bits as i64))
}

fn register_struct(count: usize) -> String {
    format!("!llvm.struct<({})>", vec!["i64"; count].join(", "))
}

fn verify_mlir(text: &str) -> Result<(), LowerNextError> {
    // A developer aid: the text that failed to parse or verify, to read the line a message names.
    let dump = std::env::var_os("GIN_DUMP_MLIR");
    let context = backend::NativeCompiler::create_context();
    let module = melior::ir::Module::parse(&context, text).ok_or_else(|| {
        if let Some(path) = &dump {
            let _ = std::fs::write(path, text);
        }
        LowerNextError::InvalidMlir("parse failed".to_string())
    })?;
    use melior::ir::operation::OperationLike;
    if !module.as_operation().verify() {
        if let Some(path) = &dump {
            let _ = std::fs::write(path, text);
        }
        return Err(LowerNextError::InvalidMlir(
            "module verification failed".to_string(),
        ));
    }
    Ok(())
}
