//! Types with no parameter left: what the evaluator runs on and monomorphisation instantiates.

use crate::{CheckedSourceFile, CheckedSourceInstanceHead, CheckedSourceModule, SourceType};

/// A type with no parameter left, spelled by where its pieces were declared so that every
/// module names it alike.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum ConcreteType {
    Unit,
    Integer(SourceType),
    Nominal {
        home: String,
        name: String,
        args: Vec<ConcreteType>,
    },
    Array {
        extent: u32,
        element: Box<ConcreteType>,
    },
    /// `[element; len]` whose length is a sibling field: the address of the first element.
    Slice(Box<ConcreteType>),
    Sequence(Vec<ConcreteType>),
    /// What each parameter is, then the result.
    Function(Vec<ConcreteType>),
}

impl ConcreteType {
    /// Each of `types` [`Self::qualified`], comma separated.
    pub fn qualified_list(types: &[ConcreteType]) -> String {
        types
            .iter()
            .map(ConcreteType::qualified)
            .collect::<Vec<_>>()
            .join(",")
    }

    /// Spelled by name alone, the same in every module: `Maybe(Point)`. A run-time tag is a hash
    /// of this.
    pub fn spell(&self) -> String {
        let list = |types: &[ConcreteType]| {
            types
                .iter()
                .map(ConcreteType::spell)
                .collect::<Vec<_>>()
                .join(", ")
        };
        match self {
            Self::Unit => "()".to_owned(),
            Self::Integer(SourceType::Integer { lower, upper }) => format!("{lower} to {upper}"),
            Self::Integer(other) => format!("{other:?}"),
            Self::Nominal { name, args, .. } if args.is_empty() => name.clone(),
            Self::Nominal { name, args, .. } => format!("{name}({})", list(args)),
            Self::Array { extent, element } => format!("[{}; {extent}]", element.spell()),
            Self::Slice(element) => format!("[{}]", element.spell()),
            Self::Sequence(elements) => format!("({})", list(elements)),
            Self::Function(parts) => format!("fn({})", list(parts)),
        }
    }

    pub fn depth(&self) -> u32 {
        1 + match self {
            Self::Nominal { args, .. } => args.iter().map(Self::depth).max().unwrap_or(0),
            Self::Sequence(elements) | Self::Function(elements) => {
                elements.iter().map(Self::depth).max().unwrap_or(0)
            }
            Self::Array { element, .. } | Self::Slice(element) => element.depth(),
            Self::Unit | Self::Integer(_) => 0,
        }
    }

    pub fn nodes(&self) -> u32 {
        1 + match self {
            Self::Nominal { args, .. } => args.iter().map(Self::nodes).sum(),
            Self::Sequence(elements) | Self::Function(elements) => {
                elements.iter().map(Self::nodes).sum()
            }
            Self::Array { element, .. } | Self::Slice(element) => element.nodes(),
            Self::Unit | Self::Integer(_) => 0,
        }
    }

    /// Spelled with each declared type's home, as instance names and messages about them do.
    pub fn qualified(&self) -> String {
        match self {
            Self::Unit => "()".to_owned(),
            Self::Integer(SourceType::Integer { lower, upper }) => format!("i<{lower}..{upper}>"),
            Self::Integer(_) => "i<?>".to_owned(),
            Self::Nominal { home, name, args } if args.is_empty() => format!("{home}.{name}"),
            Self::Nominal { home, name, args } => {
                format!("{home}.{name}<{}>", Self::qualified_list(args))
            }
            Self::Array { extent, element } => format!("[{extent}]{}", element.qualified()),
            Self::Slice(element) => format!("[..]{}", element.qualified()),
            Self::Sequence(elements) => format!("seq({})", Self::qualified_list(elements)),
            Self::Function(parts) => format!("fn({})", Self::qualified_list(parts)),
        }
    }

    /// `ty` of a checked module, its type parameters standing for `arguments`.
    pub fn of(
        module: &CheckedSourceModule,
        ty: SourceType,
        arguments: &[ConcreteType],
        depth_max: u32,
    ) -> Result<Self, &'static str> {
        let id = match ty {
            SourceType::Unit => return Ok(Self::Unit),
            SourceType::Integer { .. } => return Ok(Self::Integer(ty)),
            SourceType::Generic { index } => {
                return arguments
                    .get(index as usize)
                    .cloned()
                    .ok_or("a type parameter with no argument");
            }
            SourceType::Aggregate { id }
            | SourceType::Sum { id }
            | SourceType::Array { id }
            | SourceType::Sequence { id }
            | SourceType::Function { id } => id,
        };
        let depth_max = depth_max.checked_sub(1).ok_or("a type nested too deeply")?;
        let file = module.checked();
        let instance = file.instances.get(id as usize).ok_or("an unknown type")?;
        let mut args = Vec::with_capacity(instance.arguments.len());
        for argument in &instance.arguments {
            args.push(Self::of(module, *argument, arguments, depth_max)?);
        }
        headed(instance.head, args, |schema| {
            Some((
                module.layout_home(schema as usize)?.to_owned(),
                file.aggregates[schema as usize].name.clone(),
            ))
        })
    }

    /// `ty` of an instantiated file, which names no homes: enough to [`Self::spell`] it.
    pub fn unhomed(file: &CheckedSourceFile, ty: SourceType) -> Option<Self> {
        let id = match ty {
            SourceType::Unit => return Some(Self::Unit),
            SourceType::Integer { .. } => return Some(Self::Integer(ty)),
            SourceType::Generic { .. } => return None,
            SourceType::Aggregate { id }
            | SourceType::Sum { id }
            | SourceType::Array { id }
            | SourceType::Sequence { id }
            | SourceType::Function { id } => id,
        };
        let instance = file.instances.get(id as usize)?;
        let args = instance.arguments.iter().map(|ty| Self::unhomed(file, *ty));
        let nominal = |schema: u32| {
            let name = file.aggregates.get(schema as usize)?.name.clone();
            Some((String::new(), name))
        };
        headed(instance.head, args.collect::<Option<_>>()?, nominal).ok()
    }
}

/// The type an instance of `head` given `args` is; `nominal` gives a declared type's home and
/// name.
fn headed(
    head: CheckedSourceInstanceHead,
    mut args: Vec<ConcreteType>,
    nominal: impl FnOnce(u32) -> Option<(String, String)>,
) -> Result<ConcreteType, &'static str> {
    Ok(match head {
        CheckedSourceInstanceHead::Nominal { schema } => {
            let (home, name) = nominal(schema).ok_or("a type with no home")?;
            ConcreteType::Nominal { home, name, args }
        }
        CheckedSourceInstanceHead::Array { extent } if args.len() == 1 => ConcreteType::Array {
            extent,
            element: Box::new(args.remove(0)),
        },
        CheckedSourceInstanceHead::Slice if args.len() == 1 => {
            ConcreteType::Slice(Box::new(args.remove(0)))
        }
        // `[element; capacity]` once the instance gives `capacity` its number.
        CheckedSourceInstanceHead::Sized => match args.as_slice() {
            [
                _,
                ConcreteType::Integer(SourceType::Integer { lower, upper }),
            ] if lower == upper => {
                let extent = u32::try_from(lower.as_i128())
                    .map_err(|_| "an array longer than a type can say")?;
                ConcreteType::Array {
                    extent,
                    element: Box::new(args.remove(0)),
                }
            }
            _ => return Err("an array whose length is not a number"),
        },
        CheckedSourceInstanceHead::Sequence => ConcreteType::Sequence(args),
        CheckedSourceInstanceHead::Function => ConcreteType::Function(args),
        _ => return Err("a type with no machine form"),
    })
}
