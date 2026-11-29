//! The register layouts of [`crate::registers`], described for tools that show a program
//! (`ginterpreter`): views of the same functions the backend uses, not a second derivation.

use crate::Facts;
use crate::mono::{self, MonoLimits};
use crate::registers::{REGISTER_LIMIT, SumForm};
use typecheck::{CheckedSourceFile, CheckedSourceInstanceHead, CheckedSourceModule, SourceType};

/// How many numbers a value travels as, and why not when it does not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegisterLayout {
    /// The most numbers a value may travel as.
    pub limit: usize,
    /// How many numbers a value of this type travels as (`None`: it has no register form).
    pub width: Option<usize>,
    /// The `#register` names of a record's fields in order, when every field names one.
    pub registers: Option<Vec<String>>,
    /// For a sum: the tag or niche, the payloads and the padding.
    pub sum: Option<SumLayout>,
    /// Why there is no `width`.
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SumLayout {
    /// The numbers every member travels as: the tag then the widest payload, or the registers
    /// of the member that carries a niche.
    pub total: Option<usize>,
    /// 1 for a tag, 0 when a niche tells the members apart.
    pub tag_registers: usize,
    /// The register whose value tells the members apart, when it is a niche.
    pub niche_register: Option<usize>,
    pub widest_payload: Option<usize>,
    pub members: Vec<MemberLayout>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberLayout {
    pub name: String,
    /// The tag that is this member in the union's tag register.
    pub tag: i64,
    /// The numbers its fields take; shorter members are padded to the widest.
    pub payload_width: Option<usize>,
    /// The value of the niche register that is this member, for a member beside a niche.
    pub niche_value: Option<i64>,
    /// The zeros that fill the registers it does not use.
    pub padding: Option<usize>,
}

/// The register layout of parameter `index` of the function `function` of `module`, as the
/// lowering sees it: through monomorphization, so a generic type applied to arguments has the
/// concrete layout it would be emitted with. `None` when there is no such parameter.
pub fn parameter_layout(
    module: &CheckedSourceModule,
    function: &str,
    index: usize,
) -> Option<RegisterLayout> {
    let program = mono::Program::new([module]);
    let world = mono::World::build(&program, module, MonoLimits::default()).ok()?;
    let at = world
        .file
        .functions
        .iter()
        .position(|f| f.name == function)?;
    let ty = *world.file.functions[at].parameters.get(index)?;
    let context = Facts {
        file: &world.file,
        dependencies: &[],
        world: true,
    };
    let width = context.register_width(&ty);
    let registers = context
        .record_registers(&ty)
        .map(|names| names.into_iter().map(str::to_owned).collect());
    let sum = match ty {
        SourceType::Sum { .. } => context.schema_of(&ty).and_then(|_| {
            let form = context.sum_form(&ty);
            let (tag_registers, niche_register) = match &form {
                SumForm::Tagged => (1, None),
                SumForm::Niche { register, .. } => (0, Some(*register)),
            };
            let members: Vec<MemberLayout> = context
                .sum_cases(&ty)?
                .iter()
                .filter_map(|variant| {
                    let member = context.schema_of(variant)?;
                    let payload_width = context
                        .member_arguments(&ty, member)
                        .and_then(|arguments| context.payload_width_of(member, &arguments));
                    let niche_value = match &form {
                        SumForm::Niche { others, .. } => others
                            .iter()
                            .find(|(other, _)| other == variant)
                            .map(|(_, value)| *value),
                        SumForm::Tagged => None,
                    };
                    let used = tag_registers + usize::from(niche_value.is_some());
                    Some(MemberLayout {
                        name: context.file.aggregates[member as usize].name.clone(),
                        tag: context.tag_in(&ty, variant)?,
                        payload_width,
                        niche_value,
                        padding: width
                            .zip(payload_width)
                            .and_then(|(total, payload)| total.checked_sub(used + payload)),
                    })
                })
                .collect();
            let widest = members
                .iter()
                .map(|m| m.payload_width)
                .collect::<Option<Vec<_>>>()
                .and_then(|w| w.into_iter().max());
            Some(SumLayout {
                total: width,
                tag_registers,
                niche_register,
                widest_payload: widest,
                members,
            })
        }),
        _ => None,
    };
    let reason = width.is_none().then(|| match world.flat_width(ty) {
        Some(need) if need > REGISTER_LIMIT => {
            format!("it needs {need} registers and only {REGISTER_LIMIT} are passed")
        }
        _ => "it has no register form".to_owned(),
    });
    Some(RegisterLayout {
        limit: REGISTER_LIMIT,
        width,
        registers,
        sum,
        reason,
    })
}

/// One instance of a generic function that the module's code requests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstanceLayout {
    pub name: String,
    pub requested_by: String,
    pub parameters: Vec<(String, Option<usize>)>,
    pub result: (String, Option<usize>),
}

pub fn spell(file: &CheckedSourceFile, ty: SourceType) -> String {
    match ty {
        SourceType::Unit => "()".to_owned(),
        SourceType::Text => "text".to_owned(),
        SourceType::Integer { lower, upper } => format!("{lower} to {upper}"),
        SourceType::Generic { index } => format!("type parameter {index}"),
        SourceType::Aggregate { id }
        | SourceType::Sum { id }
        | SourceType::Array { id }
        | SourceType::Sequence { id }
        | SourceType::Pointer { id } => {
            let Some(instance) = file.instances.get(id as usize) else {
                return "?".to_owned();
            };
            let args: Vec<String> = instance.arguments.iter().map(|t| spell(file, *t)).collect();
            match instance.head {
                CheckedSourceInstanceHead::Nominal { schema } => {
                    let name = file
                        .aggregates
                        .get(schema as usize)
                        .map_or("?", |a| a.name.as_str());
                    if args.is_empty() {
                        name.to_owned()
                    } else {
                        format!("{name}({})", args.join(", "))
                    }
                }
                CheckedSourceInstanceHead::Array { extent } => {
                    format!("[{}; {extent}]", args.join(", "))
                }
                CheckedSourceInstanceHead::Sequence => format!("seq({})", args.join(", ")),
                CheckedSourceInstanceHead::Pointer => format!("ptr({})", args.join(", ")),
                _ => "array".to_owned(),
            }
        }
    }
}

/// The instances of generic functions that `modules` (the root last) request, with the register
/// width of each parameter and result, as monomorphization (`mono.rs`) decides them.
pub fn instance_layouts(modules: &[&CheckedSourceModule]) -> Result<Vec<InstanceLayout>, String> {
    let Some(root) = modules.last().copied() else {
        return Ok(Vec::new());
    };
    if !mono::needs_world(root) {
        return Ok(Vec::new());
    }
    let program = mono::Program::new(modules.iter().copied());
    let world =
        mono::World::build(&program, root, MonoLimits::default()).map_err(|e| e.to_string())?;
    let context = Facts {
        file: &world.file,
        dependencies: &[],
        world: true,
    };
    Ok((0..world.file.functions.len())
        .filter(|index| world.is_instance(*index))
        .map(|index| {
            let function = world.function(index);
            let part = |ty: SourceType| (spell(&world.file, ty), context.register_width(&ty));
            InstanceLayout {
                name: function.name.trim_start_matches(mono::ABSOLUTE).to_owned(),
                requested_by: world.chain(index),
                parameters: function.parameters.iter().map(|t| part(*t)).collect(),
                result: part(function.result),
            }
        })
        .collect())
}
