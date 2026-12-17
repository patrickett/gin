//! Where the evaluator finds functions: checked modules (a whole program), or bodies a resolver
//! hands out while a module is still being checked (the checker's fold).

use std::cell::RefCell;
use std::collections::HashMap;

use i256::I256;

use super::{Error, RtType, Tag, Value};
use crate::source_check::{
    BodyResolver, CheckedSourceBody, CheckedSourceCallee, CheckedSourceInstanceHead,
    CheckedSourceModule, SourceType,
};

/// A function as the evaluator needs it.
pub struct Info<'p> {
    pub name: &'p str,
    /// The function is machine code, which only the machine runs.
    pub code: bool,
    pub body: Option<&'p CheckedSourceBody>,
}

/// The functions and types a run reads.
pub trait Source<'p> {
    /// What tells records apart: one per case of a sum, per concrete arguments.
    type Tag: Clone + PartialEq + std::fmt::Debug;
    /// A function.
    type At: Copy;

    fn info(&self, at: Self::At) -> Option<Info<'p>>;
    /// The function a body of `from` calls.
    fn resolve(&self, from: Self::At, callee: CheckedSourceCallee) -> Option<Self::At>;
    /// Why `callee`, which a body of `from` calls, has no body to run, when the program is why.
    fn unrecorded(&self, _from: Self::At, _callee: CheckedSourceCallee) -> Option<Error> {
        None
    }
    /// The tag of a record of `layout` typed `ty` in a body of `from`.
    fn case_tag(
        &self,
        from: Self::At,
        layout: u32,
        ty: SourceType,
        env: &[RtType],
    ) -> Result<Self::Tag, Error>;
    /// Whether `tag` is a record of `layout`, whatever its arguments.
    fn of_layout(&self, from: Self::At, layout: u32, tag: &Self::Tag) -> Result<bool, Error>;
    fn bundle_tag(&self) -> Self::Tag;
    /// `byte` of a text a body of `from` reads as the array `array`: an element of that array.
    fn byte(&self, from: Self::At, array: SourceType, byte: u8) -> Result<Value<Self::Tag>, Error>;
    /// `ty`, written in `from` with its type parameters standing for `env`, as a concrete type.
    fn canonical(&self, from: Self::At, ty: SourceType, env: &[RtType]) -> Result<RtType, Error>;
    /// The method `method` of the type `given`, and the type arguments it runs with.
    fn bound_method(&self, given: &RtType, method: &str) -> Option<(Self::At, Vec<RtType>)>;
}

/// Checked modules, dependencies first and the root last.
pub struct Modules<'p> {
    modules: Vec<&'p CheckedSourceModule>,
    tags: RefCell<HashMap<(usize, u32), Tag>>,
}

impl<'p> Modules<'p> {
    pub fn new(modules: impl IntoIterator<Item = &'p CheckedSourceModule>) -> Self {
        Self {
            modules: modules.into_iter().collect(),
            tags: RefCell::new(HashMap::new()),
        }
    }

    /// The root module, and where it is.
    pub fn root(&self) -> (usize, &'p CheckedSourceModule) {
        let last = self.modules.len() - 1;
        (last, self.modules[last])
    }

    fn tag_of(&self, module: usize, layout: u32) -> Result<Tag, Error> {
        if let Some(tag) = self.tags.borrow().get(&(module, layout)) {
            return Ok(tag.clone());
        }
        let frame = &self.modules[module];
        let (Some(home), Some(aggregate)) = (
            frame.layout_home(layout as usize),
            frame.checked().aggregates.get(layout as usize),
        ) else {
            return Err(Error::Inconsistent {
                function: frame.name().to_owned(),
                node: layout,
                what: "a layout the module does not have".to_owned(),
            });
        };
        // A number case is one shape in every union, so it is one tag in every union.
        let tag = if aggregate.name.ends_with(".#number") {
            Tag {
                home: "".into(),
                name: "#number".into(),
                instance: "".into(),
            }
        } else {
            Tag {
                home: home.into(),
                name: aggregate.name.as_str().into(),
                instance: "".into(),
            }
        };
        self.tags.borrow_mut().insert((module, layout), tag.clone());
        Ok(tag)
    }

    fn canonical_in(
        &self,
        module: usize,
        ty: SourceType,
        env: &[RtType],
        depth: u32,
    ) -> Result<RtType, Error> {
        let unsupported = |what: &str| Error::Inconsistent {
            function: self.modules[module].name().to_owned(),
            node: 0,
            what: what.to_owned(),
        };
        if depth > 64 {
            return Err(unsupported("a type nested too deeply"));
        }
        let id = match ty {
            SourceType::Unit => return Ok(RtType::Unit),
            SourceType::Text => return Err(unsupported("text as a type argument")),
            SourceType::Integer { .. } => return Ok(RtType::Integer(ty)),
            SourceType::Generic { index } => {
                return env
                    .get(index as usize)
                    .cloned()
                    .ok_or_else(|| unsupported("a type parameter with no argument"));
            }
            SourceType::Aggregate { id }
            | SourceType::Sum { id }
            | SourceType::Array { id }
            | SourceType::Sequence { id } => id,
        };
        let frame = &self.modules[module];
        let file = frame.checked();
        let instance = file
            .instances
            .get(id as usize)
            .ok_or_else(|| unsupported("an unknown type"))?;
        let mut args = Vec::with_capacity(instance.arguments.len());
        for argument in &instance.arguments {
            args.push(self.canonical_in(module, *argument, env, depth + 1)?);
        }
        Ok(match instance.head {
            CheckedSourceInstanceHead::Nominal { schema } => RtType::Nominal {
                home: frame
                    .layout_home(schema as usize)
                    .ok_or_else(|| unsupported("a type with no home"))?
                    .to_owned(),
                name: file.aggregates[schema as usize].name.clone(),
                args,
            },
            CheckedSourceInstanceHead::Array { extent } if args.len() == 1 => RtType::Array {
                extent,
                element: Box::new(args.remove(0)),
            },
            CheckedSourceInstanceHead::Sequence => RtType::Sequence(args),
            _ => return Err(unsupported("a type with no run-time form")),
        })
    }
}

impl<'p> Source<'p> for Modules<'p> {
    type Tag = Tag;
    /// A module, and an index into its function table.
    type At = (usize, usize);

    fn info(&self, (module, index): (usize, usize)) -> Option<Info<'p>> {
        let checked = self.modules.get(module)?.checked();
        let function = checked.functions.get(index)?;
        Some(Info {
            name: &function.name,
            code: function.code.is_some(),
            body: checked.bodies.get(index)?.as_ref(),
        })
    }

    fn resolve(
        &self,
        (module, _): (usize, usize),
        callee: CheckedSourceCallee,
    ) -> Option<(usize, usize)> {
        let frame = &self.modules[module];
        let (home, index) = match callee {
            CheckedSourceCallee::Local { function } => frame.function_home(function as usize)?,
            CheckedSourceCallee::Dependency {
                dependency,
                function,
            } => {
                let name = frame.dependency_name(dependency as usize)?;
                let dependency = self.modules.iter().find(|m| m.name() == name)?;
                dependency.function_home(function as usize)?
            }
        };
        let home = self.modules.iter().position(|m| m.name() == home)?;
        Some((home, index as usize))
    }

    /// A case of a generic union carries its concrete arguments. A number case is one in every
    /// union.
    fn case_tag(
        &self,
        (module, _): (usize, usize),
        layout: u32,
        ty: SourceType,
        env: &[RtType],
    ) -> Result<Tag, Error> {
        let mut tag = self.tag_of(module, layout)?;
        if tag.home.is_empty() {
            return Ok(tag);
        }
        let SourceType::Aggregate { id } = ty else {
            return Ok(tag);
        };
        let file = self.modules[module].checked();
        let Some(instance) = file.instances.get(id as usize) else {
            return Ok(tag);
        };
        if instance.head != (CheckedSourceInstanceHead::Nominal { schema: layout })
            || instance.arguments.is_empty()
        {
            return Ok(tag);
        }
        let mut concrete = Vec::with_capacity(instance.arguments.len());
        for argument in &instance.arguments {
            concrete.push(self.canonical_in(module, *argument, env, 0)?);
        }
        tag.instance = format!("{concrete:?}").into();
        Ok(tag)
    }

    fn of_layout(
        &self,
        (module, _): (usize, usize),
        layout: u32,
        tag: &Tag,
    ) -> Result<bool, Error> {
        let expected = self.tag_of(module, layout)?;
        Ok(tag.home == expected.home && tag.name == expected.name)
    }

    fn bundle_tag(&self) -> Tag {
        Tag {
            home: "".into(),
            name: "(bundle)".into(),
            instance: "".into(),
        }
    }

    /// A number, or a value of the domain the array's elements are.
    fn byte(
        &self,
        (module, _): (usize, usize),
        array: SourceType,
        byte: u8,
    ) -> Result<Value, Error> {
        let number = Value::Integer(I256::from(byte));
        let file = self.modules[module].checked();
        let element = match array {
            SourceType::Array { id } => file
                .instances
                .get(id as usize)
                .and_then(|instance| instance.arguments.first().copied()),
            _ => None,
        };
        let schema = match element {
            Some(SourceType::Integer { .. }) => return Ok(number),
            Some(SourceType::Aggregate { id }) => match file.instances.get(id as usize) {
                Some(instance) => match instance.head {
                    CheckedSourceInstanceHead::Nominal { schema } => Some(schema),
                    _ => None,
                },
                None => None,
            },
            _ => None,
        };
        let Some(schema) = schema else {
            return Err(Error::Inconsistent {
                function: self.modules[module].name().to_owned(),
                node: 0,
                what: "text read as an array of something other than bytes".to_owned(),
            });
        };
        Ok(Value::Record {
            tag: self.tag_of(module, schema)?,
            fields: vec![number],
        })
    }

    fn canonical(
        &self,
        (module, _): (usize, usize),
        ty: SourceType,
        env: &[RtType],
    ) -> Result<RtType, Error> {
        self.canonical_in(module, ty, env, 0)
    }

    fn bound_method(&self, given: &RtType, method: &str) -> Option<((usize, usize), Vec<RtType>)> {
        let RtType::Nominal { home, name, args } = given else {
            return None;
        };
        let wanted = format!("{name}.{method}");
        let module = self
            .modules
            .iter()
            .position(|module| module.name() == home)?;
        let table = &self.modules[module].checked().functions;
        let index = table.iter().position(|function| function.name == wanted)?;
        let implicit = if table[index].type_parameters.is_empty() {
            Vec::new()
        } else {
            args.clone()
        };
        Some(((module, index), implicit))
    }
}

/// Bodies a [`BodyResolver`] hands out while a module is being checked: its own, and those of
/// the modules it imports when the resolver reaches them. A record is told apart by its layout
/// alone, and type arguments are not known.
pub struct Resolved<'p> {
    resolver: &'p dyn BodyResolver,
}

impl<'p> Resolved<'p> {
    pub fn new(resolver: &'p dyn BodyResolver) -> Self {
        Self { resolver }
    }
}

/// A body a run enters, whose numbering its calls use (see [`BodyResolver::locate`]), and the
/// name of its function.
#[derive(Clone, Copy)]
pub struct ResolvedAt<'p> {
    pub body: &'p CheckedSourceBody,
    pub within: u32,
    pub name: &'p str,
}

impl<'p> Source<'p> for Resolved<'p> {
    type Tag = u32;
    type At = ResolvedAt<'p>;

    fn info(&self, at: ResolvedAt<'p>) -> Option<Info<'p>> {
        Some(Info {
            name: at.name,
            code: false,
            body: Some(at.body),
        })
    }

    fn resolve(&self, from: ResolvedAt<'p>, callee: CheckedSourceCallee) -> Option<ResolvedAt<'p>> {
        let (body, within) = self.resolver.locate(from.within, callee)?;
        let name = self.resolver.name(from.within, callee);
        Some(ResolvedAt { body, within, name })
    }

    fn unrecorded(&self, from: ResolvedAt<'p>, callee: CheckedSourceCallee) -> Option<Error> {
        let construct = self.resolver.declined(from.within, callee)?;
        Some(Error::Declined {
            function: self.resolver.name(from.within, callee).to_owned(),
            construct: construct.to_owned(),
        })
    }

    fn case_tag(
        &self,
        _: ResolvedAt<'p>,
        layout: u32,
        _: SourceType,
        _: &[RtType],
    ) -> Result<u32, Error> {
        Ok(layout)
    }

    fn of_layout(&self, _: ResolvedAt<'p>, layout: u32, tag: &u32) -> Result<bool, Error> {
        Ok(layout == *tag)
    }

    fn bundle_tag(&self) -> u32 {
        u32::MAX
    }

    /// A record of a known type is that type wherever it is recorded, so a byte names no layout
    /// here.
    fn byte(&self, _: ResolvedAt<'p>, _: SourceType, byte: u8) -> Result<Value<u32>, Error> {
        Ok(Value::Record {
            tag: u32::MAX,
            fields: vec![Value::Integer(I256::from(byte))],
        })
    }

    /// Only numbers are known here, as the singleton types a call gives number parameters. Any
    /// other type stands as `Unit`, so a run that needs one (a bound call) stops.
    fn canonical(
        &self,
        _: ResolvedAt<'p>,
        ty: SourceType,
        env: &[RtType],
    ) -> Result<RtType, Error> {
        Ok(match ty {
            SourceType::Integer { .. } => RtType::Integer(ty),
            SourceType::Generic { index } => {
                env.get(index as usize).cloned().unwrap_or(RtType::Unit)
            }
            _ => RtType::Unit,
        })
    }

    fn bound_method(&self, _: &RtType, _: &str) -> Option<(ResolvedAt<'p>, Vec<RtType>)> {
        None
    }
}
