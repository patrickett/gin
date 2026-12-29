//! The evaluator.
//!
//! A recorded body is a dataflow graph in a postorder arena (`CheckedSourceBody`). It is run by
//! *demand*: the result and the `mut` outputs are asked for, and each node asks for its
//! operands. That gives the semantics the language needs without a separate rule for each
//! construct:
//!
//! * `Select` and `Match` run only the arm that is taken (so an arm that would be refused or
//!   would not terminate costs nothing when not taken, as in a compiled branch);
//! * a loop body is the node range `body_start..loop`, cleared and re-demanded once per pass;
//! * a call runs the callee's body in a fresh frame; the `mut` parameters come back through
//!   `CallOut` nodes;
//! * an array the run holds is read and written where it is; memory itself is not modelled. In a
//!   body that writes, whatever reads or writes an array runs in program order: a read, a write,
//!   a call handed an array, and a loop holding any of them.
//!
//! Generic functions run as templates: the frame carries the concrete types the function was
//! applied to, then the lengths its body works out from them, and only `Call` type arguments,
//! `BoundCall` and number parameters look at them.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use i256::I256;

use super::handover::Handover;
use super::{Error, Modules, Source, Tag, Value};
use crate::ConcreteType;
use crate::source_check::{
    CheckedSourceBody, CheckedSourceBodyKind as Kind, CheckedSourceLoopCarry, CheckedSourceModule,
    MatchRegion, SourceType, apply, compare, regions, wrap_into,
};

/// What a run may cost.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Most nodes evaluated, over the whole run.
    pub fuel: u64,
    /// Most nested calls.
    pub calls: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            fuel: 50_000_000,
            calls: 256,
        }
    }
}

/// What a function gave back: its result, and the value each `mut` parameter holds after it,
/// in the order of the function's `mutated`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome<T = Tag> {
    pub value: Value<T>,
    pub mutated: Vec<Value<T>>,
}

pub struct Interpreter<'p, S: Source<'p> = Modules<'p>> {
    source: S,
    limits: Limits,
    spent: u64,
    depth: usize,
    /// The functions being run, outermost first.
    stack: Vec<&'p str>,
    /// By body, worked out the first time it runs.
    handovers: HashMap<*const CheckedSourceBody, Rc<Handover>>,
}

/// One function being run.
struct Frame<'p, S: Source<'p>> {
    at: S::At,
    name: &'p str,
    body: &'p CheckedSourceBody,
    arguments: Vec<Value<S::Tag>>,
    env: Rc<Vec<ConcreteType>>,
    values: Vec<Option<Value<S::Tag>>>,
    /// For a `Call` node: the `mut` parameters after the call.
    outs: Vec<Option<Vec<Value<S::Tag>>>>,
    /// For a `Loop`/`While` node: the carried values when it ended.
    finals: Vec<Option<Vec<Value<S::Tag>>>>,
    /// How many loop bodies and effectful arms each node sits in. Only for a body that
    /// reaches the machine (`CheckedSourceBody::effects`); see [`Interpreter::run_effects`].
    nesting: Option<Vec<u32>>,
    /// The arrays handed on `mut`: what came back holds the writes, and this node an old copy.
    lent: Vec<bool>,
    /// The calls whose array is, or is held by, one they were given.
    borrowed: Vec<bool>,
    handover: Rc<Handover>,
}

impl<'p> Interpreter<'p, Modules<'p>> {
    /// An interpreter over checked modules, dependencies first and the root last.
    pub fn new<M: AsRef<[CheckedSourceModule]> + ?Sized>(modules: &'p M) -> Self {
        Self::with_limits(modules, Limits::default())
    }

    pub fn with_limits<M: AsRef<[CheckedSourceModule]> + ?Sized>(
        modules: &'p M,
        limits: Limits,
    ) -> Self {
        Self::over(Modules::new(modules.as_ref()), limits)
    }

    /// Run the root module's `#entry` function. The numbers the system starts a program with
    /// are not the interpreter's to give, so an entry that takes them is not run.
    pub fn run_entry(&mut self) -> Result<Outcome, Error> {
        let (root, module) = self.source.root();
        let checked = module.checked();
        let Some(index) = checked.entry else {
            return Err(Error::NoSuchFunction("#entry".to_owned()));
        };
        let function = &checked.functions[index as usize];
        if !function.parameters.is_empty() {
            return Err(Error::Arity {
                function: function.name.clone(),
                expected: function.parameters.len(),
                given: 0,
            });
        }
        self.invoke((root, index as usize), Vec::new(), Vec::new())
    }

    /// Run the function the root module defines under `name` (`Type.method` for a method) on
    /// `arguments`; `types` are the type arguments of a generic function.
    pub fn call(
        &mut self,
        name: &str,
        types: &[ConcreteType],
        arguments: &[Value],
    ) -> Result<Outcome, Error> {
        let (root, module) = self.source.root();
        let index = module
            .checked()
            .functions
            .iter()
            .enumerate()
            .position(|(index, function)| {
                function.name == name
                    && module
                        .function_home(index)
                        .is_some_and(|(home, own)| home == module.name() && own as usize == index)
            })
            .ok_or_else(|| Error::NoSuchFunction(name.to_owned()))?;
        let function = &module.checked().functions[index];
        if function.type_parameters.len() != types.len() {
            return Err(Error::TypeArity {
                function: function.name.clone(),
                expected: function.type_parameters.len(),
                given: types.len(),
            });
        }
        if function.parameters.len() != arguments.len() {
            return Err(Error::Arity {
                function: function.name.clone(),
                expected: function.parameters.len(),
                given: arguments.len(),
            });
        }
        self.invoke((root, index), types.to_vec(), arguments.to_vec())
    }
}

impl<'p, S: Source<'p>> Interpreter<'p, S> {
    /// An interpreter over the functions `source` holds.
    pub fn over(source: S, limits: Limits) -> Self {
        Self {
            source,
            limits,
            spent: 0,
            depth: 0,
            stack: Vec::new(),
            handovers: HashMap::new(),
        }
    }

    /// Nodes evaluated so far.
    pub fn steps(&self) -> u64 {
        self.spent
    }

    fn frame(
        at: S::At,
        name: &'p str,
        body: &'p CheckedSourceBody,
        types: Vec<ConcreteType>,
        arguments: Vec<Value<S::Tag>>,
        handover: Rc<Handover>,
    ) -> Frame<'p, S> {
        let count = body.expressions.len();
        Frame {
            at,
            name,
            body,
            arguments,
            env: Rc::new(types),
            values: vec![None; count],
            outs: vec![None; count],
            finals: vec![None; count],
            nesting: None,
            lent: vec![false; count],
            borrowed: vec![false; count],
            handover,
        }
    }

    /// The value of the node `id` of the function at `at`, when it depends on no parameter.
    pub fn node(&mut self, at: S::At, id: u32) -> Result<Value<S::Tag>, Error> {
        let missing = || Error::NoBody(String::new());
        let function = self.source.info(at).ok_or_else(missing)?;
        let body = function.body.ok_or_else(missing)?;
        let mut frame = Self::frame(
            at,
            function.name,
            body,
            Vec::new(),
            Vec::new(),
            Rc::default(),
        );
        self.eval(&mut frame, id)
    }

    /// Run the function at `at` on `arguments`; `types` are its written type arguments. The
    /// recorded body that calls it fixes how many there are, so they are not counted again here.
    /// The numbers its body works out from them (its lengths) follow them.
    pub fn invoke(
        &mut self,
        at: S::At,
        mut types: Vec<ConcreteType>,
        arguments: Vec<Value<S::Tag>>,
    ) -> Result<Outcome<S::Tag>, Error> {
        let Some(function) = self.source.info(at) else {
            return Err(Error::NoBody(String::new()));
        };
        if function.code {
            return Err(Error::Unsupported {
                what: "machine code",
                function: function.name.to_owned(),
            });
        }
        let Some(body) = function.body else {
            return Err(Error::NoBody(function.name.to_owned()));
        };
        if self.depth >= self.limits.calls {
            return Err(Error::DepthExceeded(self.limits.calls));
        }
        for length in &body.lengths {
            let number = length.value(|index| match types.get(index as usize) {
                Some(ConcreteType::Integer(SourceType::Integer { lower, upper }))
                    if lower == upper =>
                {
                    Some(*lower)
                }
                _ => None,
            });
            types.push(number.map_or(ConcreteType::Unit, |number| {
                ConcreteType::Integer(SourceType::Integer {
                    lower: number,
                    upper: number,
                })
            }));
        }
        let handover = self
            .handovers
            .entry(std::ptr::from_ref(body))
            .or_insert_with(|| Rc::new(Handover::new(body)))
            .clone();
        let mut frame = Self::frame(at, function.name, body, types, arguments, handover);
        self.depth += 1;
        self.stack.push(function.name);
        let result = self
            .start(&mut frame)
            .and_then(|()| self.finish(&mut frame));
        self.stack.pop();
        self.depth -= 1;
        result
    }

    /// A body that reaches the machine runs its effects whether or not a value depends on them,
    /// in order, each only when the region it sits in runs. The interpreter has no machine, so
    /// reaching one is an error, found before anything else runs.
    fn start(&mut self, frame: &mut Frame<'p, S>) -> Result<(), Error> {
        if !frame.body.effects {
            return Ok(());
        }
        let body = frame.body;
        let at = frame.at;
        // The same regions the lowering branches on: one definition (`regions`).
        let nesting = regions::nesting(body, &|kind| self.effectful(at, body, kind));
        frame.nesting = Some(nesting);
        self.run_effects(frame, 0..body.expressions.len(), 0)
    }

    /// Run the effectful nodes of `range` that sit exactly `level` regions deep, in order, whether
    /// or not a value depends on them. A call that reaches machine code among them is an error;
    /// calls that turn out pure just run.
    fn run_effects(
        &mut self,
        frame: &mut Frame<'p, S>,
        range: std::ops::Range<usize>,
        level: u32,
    ) -> Result<(), Error> {
        let Some(nesting) = &frame.nesting else {
            return Ok(());
        };
        let effectful =
            |id: usize| self.effectful(frame.at, frame.body, &frame.body.expressions[id].kind);
        let due: Vec<u32> = range
            .filter(|&id| {
                nesting[id] == level
                    && match frame.body.expressions[id].kind {
                        Kind::Loop { body_start, .. } | Kind::While { body_start, .. } => {
                            (body_start as usize..id).any(effectful)
                        }
                        // An arm that reads or writes memory does so where the choice stands.
                        Kind::Select { .. } | Kind::Match { .. } => {
                            self.lazy_arms(frame.at, frame.body, id).is_some()
                        }
                        _ => effectful(id),
                    }
            })
            .map(|id| id as u32)
            .collect();
        for id in due {
            self.eval(frame, id)?;
        }
        Ok(())
    }

    /// Whether `kind` runs where it stands rather than when its value is wanted: what touches
    /// memory, and a call handed an array, or a record that may view one, which must read it before
    /// a later write does.
    fn effectful(&self, at: S::At, body: &CheckedSourceBody, kind: &Kind) -> bool {
        match kind {
            Kind::Load { .. }
            | Kind::ElementBorrow { .. }
            | Kind::ArraysEqual { .. }
            | Kind::Store { .. }
            | Kind::BoundCall { .. } => true,
            Kind::Call {
                callee, arguments, ..
            } => {
                arguments.iter().any(|argument| {
                    matches!(
                        body.expressions[*argument as usize].ty,
                        SourceType::Array { .. }
                            | SourceType::Aggregate { .. }
                            | SourceType::Sum { .. }
                    )
                }) || self
                    .source
                    .resolve(at, *callee)
                    .and_then(|callee| self.source.info(callee))
                    .is_none_or(|function| {
                        function.code || function.body.is_none_or(|body| body.effects)
                    })
            }
            _ => false,
        }
    }

    /// The two arms of a choice that must not both run, as node ranges, when an arm reaches an
    /// instruction and its nodes belong to it alone (the rule `lower` lowers by).
    fn lazy_arms(
        &self,
        at: S::At,
        body: &CheckedSourceBody,
        id: usize,
    ) -> Option<(std::ops::Range<usize>, std::ops::Range<usize>)> {
        regions::lazy_arms(body, id, &|kind| self.effectful(at, body, kind))
    }

    fn finish(&mut self, frame: &mut Frame<'p, S>) -> Result<Outcome<S::Tag>, Error> {
        let value = self.eval(frame, frame.body.root)?;
        let mut mutated = Vec::with_capacity(frame.body.outputs.len());
        for output in &frame.body.outputs {
            mutated.push(self.eval(frame, *output)?);
        }
        Ok(Outcome { value, mutated })
    }

    fn inconsistent(frame: &Frame<'p, S>, node: u32, what: impl Into<String>) -> Error {
        Error::Inconsistent {
            function: frame.name.to_owned(),
            node,
            what: what.into(),
        }
    }

    fn integer(&mut self, frame: &mut Frame<'p, S>, node: u32) -> Result<I256, Error> {
        match self.eval(frame, node)? {
            Value::Integer(value) => Ok(value),
            other => Err(Self::inconsistent(
                frame,
                node,
                format!("expected an integer, found {other:?}"),
            )),
        }
    }

    /// The number the type parameter `generic` of the running function stands for.
    fn number(frame: &Frame<'p, S>, node: u32, generic: u32) -> Result<I256, Error> {
        match frame.env.get(generic as usize) {
            Some(ConcreteType::Integer(SourceType::Integer { lower, upper })) if lower == upper => {
                Ok(*lower)
            }
            _ => Err(Self::inconsistent(
                frame,
                node,
                "a number parameter the call gave no number for",
            )),
        }
    }

    /// Where element `index` of the array `pointer` holds sits. Only an array the run holds is
    /// read or written; memory itself is not modelled.
    fn element(
        &mut self,
        frame: &mut Frame<'p, S>,
        node: u32,
        pointer: u32,
        index: u32,
    ) -> Result<usize, Error> {
        if frame.values[pointer as usize].is_none() || frame.lent[pointer as usize] {
            self.eval(frame, pointer)?;
        }
        let Some(Value::Array(elements)) = &frame.values[pointer as usize] else {
            return Err(Error::Unsupported {
                what: "raw memory outside the arrays a run holds",
                function: frame.name.to_owned(),
            });
        };
        let count = elements.len();
        let at = self.integer(frame, index)?;
        usize::try_from(at.as_i128())
            .ok()
            .filter(|at| *at < count)
            .ok_or_else(|| Self::inconsistent(frame, node, "an element past the array's end"))
    }

    fn eval(&mut self, frame: &mut Frame<'p, S>, id: u32) -> Result<Value<S::Tag>, Error> {
        if let Some(value) = &frame.values[id as usize] {
            if frame.lent[id as usize] {
                return Err(Self::copied_array(frame));
            }
            return Ok(value.clone());
        }
        self.spent += 1;
        if self.spent > self.limits.fuel {
            return Err(Error::OutOfFuel(self.limits.fuel));
        }
        // Each family has a frame of its own: a run nests one per value it waits for.
        let expr = &frame.body.expressions[id as usize];
        let value = match &expr.kind {
            Kind::Return { value }
            | Kind::Block { result: value, .. }
            | Kind::Widen { operand: value } => self.eval(frame, *value)?,
            Kind::Construct { .. }
            | Kind::Bundle { .. }
            | Kind::Part { .. }
            | Kind::Field { .. }
            | Kind::VariantField { .. } => self.part(frame, id)?,
            Kind::Match { .. } | Kind::Select { .. } => self.chosen(frame, id)?,
            Kind::Call { .. } | Kind::BoundCall { .. } | Kind::CallOut { .. } => {
                self.called(frame, id)?
            }
            Kind::Loop { .. }
            | Kind::While { .. }
            | Kind::LoopCounter
            | Kind::LoopCarried
            | Kind::LoopResult { .. } => self.looped(frame, id)?,
            Kind::Load { .. } | Kind::ElementBorrow { .. } | Kind::Store { .. } => {
                self.memory(frame, id)?
            }
            _ => self.plain(frame, id)?,
        };
        // The checker proved every integer node inside its domain. Re-check that claim.
        if let (SourceType::Integer { lower, upper }, Value::Integer(n)) = (expr.ty, &value)
            && (*n < lower || *n > upper)
        {
            return Err(Error::DomainViolated {
                function: frame.name.to_owned(),
                node: id,
                value: *n,
                lower,
                upper,
            });
        }
        frame.values[id as usize] = Some(value.clone());
        Ok(value)
    }

    /// A record or bundle made, or a part of one read.
    fn part(&mut self, frame: &mut Frame<'p, S>, id: u32) -> Result<Value<S::Tag>, Error> {
        let expr = &frame.body.expressions[id as usize];
        Ok(match &expr.kind {
            Kind::Construct { schema, fields } => {
                let tag = self
                    .source
                    .case_tag(frame.at, *schema, expr.ty, &frame.env)?;
                let mut values = Vec::with_capacity(fields.len());
                for field in fields {
                    values.push(self.eval(frame, *field)?);
                }
                Value::Record {
                    tag,
                    fields: values,
                }
            }
            // A bundle is an untagged record of its parts.
            Kind::Bundle { parts } => {
                let mut values = Vec::with_capacity(parts.len());
                for part in parts {
                    values.push(self.eval(frame, *part)?);
                }
                Value::Record {
                    tag: self.source.bundle_tag(),
                    fields: values,
                }
            }
            Kind::Part { bundle, index } => match self.eval(frame, *bundle)? {
                Value::Record { mut fields, .. } if (*index as usize) < fields.len() => {
                    fields.swap_remove(*index as usize)
                }
                other => {
                    return Err(Self::inconsistent(
                        frame,
                        id,
                        format!("no part {index} in {other:?}"),
                    ));
                }
            },
            Kind::Field { record, index } => match self.eval(frame, *record)? {
                Value::Record { mut fields, .. } if (*index as usize) < fields.len() => {
                    fields.swap_remove(*index as usize)
                }
                other => {
                    return Err(Self::inconsistent(
                        frame,
                        id,
                        format!("no field {index} in {other:?}"),
                    ));
                }
            },
            Kind::VariantField {
                subject,
                schema,
                index,
            } => match self.eval(frame, *subject)? {
                Value::Record { tag, mut fields }
                    if self.source.of_layout(frame.at, *schema, &tag)?
                        && (*index as usize) < fields.len() =>
                {
                    fields.swap_remove(*index as usize)
                }
                _ => {
                    return Err(Self::inconsistent(
                        frame,
                        id,
                        format!("payload field {index} of layout {schema} read from another case"),
                    ));
                }
            },
            _ => return Err(Self::inconsistent(frame, id, "a node of another family")),
        })
    }

    /// The arm a choice takes.
    fn chosen(&mut self, frame: &mut Frame<'p, S>, id: u32) -> Result<Value<S::Tag>, Error> {
        let expr = &frame.body.expressions[id as usize];
        Ok(match &expr.kind {
            Kind::Match { subject, arms, .. } => {
                let Value::Record { tag, .. } = self.eval(frame, *subject)? else {
                    return Err(Self::inconsistent(
                        frame,
                        id,
                        "a match over something that is not a record",
                    ));
                };
                // Exactly one arm is the subject's case. A source that tells cases apart only by
                // layout cannot pick between twins, and stops.
                let mut chosen = None;
                for arm in arms {
                    if self
                        .source
                        .case_tag(frame.at, arm.schema, arm.case, &frame.env)?
                        == tag
                    {
                        if chosen.is_some() {
                            return Err(Self::inconsistent(frame, id, "two arms for one case"));
                        }
                        chosen = Some(arm.body);
                    }
                }
                let Some(arm) = chosen else {
                    return Err(Self::inconsistent(
                        frame,
                        id,
                        format!("no arm for member {tag:?}"),
                    ));
                };
                if let (Some(nesting), Some(region), Some((member, others))) = (
                    &frame.nesting,
                    Self::match_region(frame.body, id),
                    self.lazy_arms(frame.at, frame.body, id as usize),
                ) {
                    let range = if arm == region.member_body {
                        member
                    } else {
                        others
                    };
                    let level = nesting[id as usize] + 1;
                    self.run_effects(frame, range, level)?;
                }
                self.eval(frame, arm)?
            }
            Kind::Select {
                comparison,
                left,
                right,
                then_branch,
                else_branch,
                region,
            } => {
                let left = self.integer(frame, *left)?;
                let right = self.integer(frame, *right)?;
                let holds = compare(*comparison, left, right).ok_or_else(|| {
                    Self::inconsistent(frame, id, "a selection by a non-comparison")
                })?;
                if let (Some(nesting), Some(_), Some((taken, other))) = (
                    &frame.nesting,
                    region,
                    self.lazy_arms(frame.at, frame.body, id as usize),
                ) {
                    let range = if holds { taken } else { other };
                    let level = nesting[id as usize] + 1;
                    self.run_effects(frame, range, level)?;
                }
                self.eval(frame, if holds { *then_branch } else { *else_branch })?
            }
            _ => return Err(Self::inconsistent(frame, id, "a node of another family")),
        })
    }

    /// A call, or what it left in a `mut` parameter.
    fn called(&mut self, frame: &mut Frame<'p, S>, id: u32) -> Result<Value<S::Tag>, Error> {
        let expr = &frame.body.expressions[id as usize];
        Ok(match &expr.kind {
            Kind::Call {
                callee,
                arguments,
                type_arguments,
            } => {
                let mut values = Vec::with_capacity(arguments.len());
                for argument in arguments {
                    values.push(self.argument(frame, *argument)?);
                }
                let mut types = Vec::with_capacity(type_arguments.len());
                for ty in type_arguments {
                    types.push(self.source.canonical(frame.at, *ty, &frame.env)?);
                }
                let callee = self.source.resolve(frame.at, *callee).ok_or_else(|| {
                    self.source
                        .unrecorded(frame.at, *callee)
                        .unwrap_or_else(|| {
                            Self::inconsistent(
                                frame,
                                id,
                                "a callee that is not part of the program",
                            )
                        })
                })?;
                self.hand_over(frame, id, callee, types, arguments, values)?
            }
            Kind::BoundCall {
                generic,
                method,
                arguments,
                ..
            } => {
                let mut values = Vec::with_capacity(arguments.len());
                for argument in arguments {
                    values.push(self.argument(frame, *argument)?);
                }
                let given = frame.env.get(*generic as usize);
                let found = given.and_then(|given| self.source.bound_method(given, method));
                let Some((provider, implicit)) = found else {
                    return Err(Error::BoundNotSatisfied {
                        ty: given.map_or("?".to_owned(), ConcreteType::spell),
                        method: method.clone(),
                    });
                };
                self.hand_over(frame, id, provider, implicit, arguments, values)?
            }
            Kind::CallOut { call, index } => {
                self.eval(frame, *call)?;
                let outs = frame.outs[*call as usize].as_mut();
                match outs.and_then(|outs| outs.get_mut(*index as usize)) {
                    Some(value) => Self::take(value, frame.handover.alone(id)),
                    None => {
                        return Err(Self::inconsistent(
                            frame,
                            id,
                            "a call out that the call did not give",
                        ));
                    }
                }
            }
            _ => return Err(Self::inconsistent(frame, id, "a node of another family")),
        })
    }

    /// A loop run to its end, or a value it carried out.
    fn looped(&mut self, frame: &mut Frame<'p, S>, id: u32) -> Result<Value<S::Tag>, Error> {
        let expr = &frame.body.expressions[id as usize];
        Ok(match &expr.kind {
            Kind::Loop {
                start,
                end,
                counter,
                body_start,
                carried,
            } => {
                let first = self.integer(frame, *start)?;
                let last = self.integer(frame, *end)?;
                let mut carry = Vec::with_capacity(carried.len());
                for slot in carried {
                    carry.push(self.eval(frame, slot.initial)?);
                }
                let mut number = first;
                while number <= last {
                    self.spent += 1;
                    if self.spent > self.limits.fuel {
                        return Err(Error::OutOfFuel(self.limits.fuel));
                    }
                    Self::clear(frame, *body_start, id);
                    frame.values[*counter as usize] = Some(Value::Integer(number));
                    for (slot, value) in carried.iter().zip(&carry) {
                        frame.values[slot.placeholder as usize] = Some(value.clone());
                    }
                    carry.clear();
                    if let Some(nesting) = &frame.nesting {
                        let level = nesting[id as usize] + 1;
                        self.run_effects(frame, *body_start as usize..id as usize, level)?;
                    }
                    for slot in carried {
                        carry.push(self.eval(frame, slot.next)?);
                    }
                    number = number.checked_add(I256::ONE).ok_or_else(|| {
                        Self::inconsistent(frame, id, "a loop counter left the checker's width")
                    })?;
                }
                Self::leave_initial(frame, carried);
                frame.finals[id as usize] = Some(carry);
                Value::Unit
            }
            Kind::While {
                comparison,
                negated,
                left,
                right,
                body_start,
                split: _,
                carried,
                exit,
            } => {
                let mut carry = Vec::with_capacity(carried.len());
                for slot in carried {
                    carry.push(self.eval(frame, slot.initial)?);
                }
                loop {
                    self.spent += 1;
                    if self.spent > self.limits.fuel {
                        return Err(Error::OutOfFuel(self.limits.fuel));
                    }
                    Self::clear(frame, *body_start, id);
                    for (slot, value) in carried.iter().zip(&carry) {
                        frame.values[slot.placeholder as usize] = Some(value.clone());
                    }
                    let left = self.integer(frame, *left)?;
                    let right = self.integer(frame, *right)?;
                    let holds = compare(*comparison, left, right).ok_or_else(|| {
                        Self::inconsistent(frame, id, "a while over a non-comparison")
                    })?;
                    let mut go = holds != *negated;
                    if let Some(flag) = exit {
                        go &= carry.get(*flag as usize) == Some(&Value::integer(0));
                    }
                    if !go {
                        break;
                    }
                    carry.clear();
                    if let Some(nesting) = &frame.nesting {
                        let level = nesting[id as usize] + 1;
                        self.run_effects(frame, *body_start as usize..id as usize, level)?;
                    }
                    for slot in carried {
                        carry.push(self.eval(frame, slot.next)?);
                    }
                }
                Self::leave_initial(frame, carried);
                frame.finals[id as usize] = Some(carry);
                Value::Unit
            }
            Kind::LoopCounter | Kind::LoopCarried => {
                return Err(Self::inconsistent(
                    frame,
                    id,
                    "a loop value read outside its pass",
                ));
            }
            Kind::LoopResult { looped, index } => {
                self.eval(frame, *looped)?;
                match frame.finals[*looped as usize]
                    .as_mut()
                    .and_then(|f| f.get_mut(*index as usize))
                {
                    Some(value) => Self::take(value, frame.handover.alone(id)),
                    None => {
                        return Err(Self::inconsistent(
                            frame,
                            id,
                            "a loop result the loop did not carry",
                        ));
                    }
                }
            }
            _ => return Err(Self::inconsistent(frame, id, "a node of another family")),
        })
    }

    /// An element of an array, read or written.
    fn memory(&mut self, frame: &mut Frame<'p, S>, id: u32) -> Result<Value<S::Tag>, Error> {
        let expr = &frame.body.expressions[id as usize];
        Ok(match &expr.kind {
            // An element of an array the run holds, read where it is.
            Kind::Load { pointer, index } | Kind::ElementBorrow { pointer, index } => {
                let at = self.element(frame, id, *pointer, *index)?;
                match &frame.values[*pointer as usize] {
                    Some(Value::Array(elements)) => elements[at].clone(),
                    _ => unreachable!("`element` found an array here"),
                }
            }
            // An element of an array the run holds, written where it is. An array inside another
            // value is a copy here, so a write to it would be lost.
            Kind::Store {
                pointer,
                index,
                value,
            } => {
                if !Self::holds_array(frame, *pointer) {
                    return Err(Self::copied_array(frame));
                }
                let at = self.element(frame, id, *pointer, *index)?;
                let element = self.eval(frame, *value)?;
                match &mut frame.values[*pointer as usize] {
                    Some(Value::Array(elements)) => Arc::make_mut(elements)[at] = element,
                    _ => unreachable!("`element` found an array here"),
                }
                Value::Unit
            }
            _ => return Err(Self::inconsistent(frame, id, "a node of another family")),
        })
    }

    /// A node that is none of the others.
    fn plain(&mut self, frame: &mut Frame<'p, S>, id: u32) -> Result<Value<S::Tag>, Error> {
        let expr = &frame.body.expressions[id as usize];
        Ok(match &expr.kind {
            Kind::Parameter { index } => {
                let Some(argument) = frame.arguments.get_mut(*index as usize) else {
                    return Err(Self::inconsistent(frame, id, "a parameter given nothing"));
                };
                let value = Self::take(argument, frame.handover.alone(id));
                if let (SourceType::Integer { lower, upper }, Value::Integer(n)) = (expr.ty, &value)
                    && (*n < lower || *n > upper)
                {
                    return Err(Error::ArgumentOutOfDomain {
                        function: frame.name.to_owned(),
                        value: *n,
                        lower,
                        upper,
                    });
                }
                value
            }
            Kind::Integer(value) => Value::Integer(*value),
            Kind::Unit => Value::Unit,
            Kind::NumberParameter { generic } => Value::Integer(Self::number(frame, id, *generic)?),
            Kind::ArraysEqual { left, right, .. } => {
                let sides = [*left, *right].map(|side| Ok(self.eval(frame, side)?.numbers()));
                let [left, right] = sides;
                let (Some(left), Some(right)) = (left?, right?) else {
                    let what = "a comparison of something other than arrays of numbers";
                    return Err(Self::inconsistent(frame, id, what));
                };
                Value::Integer(I256::from(u8::from(left == right)))
            }
            Kind::ArrayLiteral { elements } | Kind::StaticArray { elements } => {
                let mut values = Vec::with_capacity(elements.len());
                for element in elements {
                    values.push(self.eval(frame, *element)?);
                }
                Value::Array(Arc::new(values))
            }
            Kind::RepeatArray { element, count } => {
                Value::Array(Arc::new(vec![self.eval(frame, *element)?; *count as usize]))
            }
            Kind::RepeatSized { element, generic } => {
                let count = Self::number(frame, id, *generic)?;
                let count = usize::try_from(count.as_i128()).map_err(|_| {
                    Self::inconsistent(frame, id, "an array of a negative number of elements")
                })?;
                Value::Array(Arc::new(vec![self.eval(frame, *element)?; count]))
            }
            // A part of an array is an address into it, not a value of its own.
            Kind::SubArray { .. } => {
                return Err(Error::Unsupported {
                    what: "a part of an array",
                    function: frame.name.to_owned(),
                });
            }
            Kind::Layout { .. } => {
                return Err(Error::Unsupported {
                    what: "a size that depends on a type parameter",
                    function: frame.name.to_owned(),
                });
            }
            Kind::Hole => {
                return Err(Error::HoleReached {
                    function: frame.name.to_owned(),
                    arguments: frame.arguments.iter().map(Value::brief).collect(),
                    node: id,
                    stack: self.stack.iter().map(|name| (*name).to_owned()).collect(),
                });
            }
            Kind::Binary {
                operator,
                left,
                right,
            } => {
                let left = self.integer(frame, *left)?;
                let right = self.integer(frame, *right)?;
                let result = apply(*operator, left, right).ok_or_else(|| {
                    Self::inconsistent(frame, id, "arithmetic left the checker's integer width")
                })?;
                Value::Integer(result)
            }
            Kind::Wrap { operand } => {
                let SourceType::Integer { lower, upper } = expr.ty else {
                    return Err(Self::inconsistent(
                        frame,
                        id,
                        "a wrap into a type that is not an integer domain",
                    ));
                };
                let operand = self.integer(frame, *operand)?;
                let wrapped = wrap_into(operand, lower, upper).ok_or_else(|| {
                    Self::inconsistent(frame, id, "a wrap wider than the checker's integers")
                })?;
                Value::Integer(wrapped)
            }
            Kind::Undefined => {
                return Err(Self::inconsistent(
                    frame,
                    id,
                    "a value that is never read was read",
                ));
            }
            _ => return Err(Self::inconsistent(frame, id, "a node of another family")),
        })
    }

    fn copied_array(frame: &Frame<'p, S>) -> Error {
        Error::Unsupported {
            what: "a write into an array held inside another value",
            function: frame.name.to_owned(),
        }
    }

    /// Whether the node is where its array is kept: an array inside another value is a copy
    /// here, so a write to it would be lost.
    fn holds_array(frame: &Frame<'p, S>, node: u32) -> bool {
        !frame.borrowed[node as usize]
            && matches!(
                frame.body.expressions[node as usize].kind,
                Kind::RepeatArray { .. }
                    | Kind::RepeatSized { .. }
                    | Kind::ArrayLiteral { .. }
                    | Kind::Parameter { .. }
                    | Kind::Call { .. }
                    | Kind::BoundCall { .. }
                    | Kind::CallOut { .. }
                    | Kind::LoopCarried
                    | Kind::LoopResult { .. }
            )
    }

    /// The arrays a loop carried are read from the loop once it ended.
    fn leave_initial(frame: &mut Frame<'p, S>, carried: &[CheckedSourceLoopCarry]) {
        for slot in carried {
            if matches!(frame.values[slot.initial as usize], Some(Value::Array(_))) {
                frame.lent[slot.initial as usize] = true;
            }
        }
    }

    /// Run the call `id`, and note which nodes of the caller its writes leave behind.
    fn hand_over(
        &mut self,
        frame: &mut Frame<'p, S>,
        id: u32,
        callee: S::At,
        types: Vec<ConcreteType>,
        arguments: &[u32],
        values: Vec<Value<S::Tag>>,
    ) -> Result<Value<S::Tag>, Error> {
        let arrays: Vec<bool> = values
            .iter()
            .map(|value| matches!(value, Value::Array(_)))
            .collect();
        // Held only where the result may be one of them: an array still held is copied on write.
        let given = match frame.body.expressions[id as usize].ty {
            SourceType::Unit
            | SourceType::Integer { .. }
            | SourceType::Aggregate { .. }
            | SourceType::Sum { .. } => Vec::new(),
            _ => values.clone(),
        };
        let outcome = self.invoke(callee, types, values)?;
        if let Value::Array(result) = &outcome.value {
            frame.borrowed[id as usize] = given
                .iter()
                .chain(&outcome.mutated)
                .any(|value| value.holds(result));
        }
        let body = self.source.info(callee).and_then(|function| function.body);
        for &parameter in body.map_or(&[][..], |body| &body.mutated) {
            let node = arguments[parameter as usize];
            if !arrays[parameter as usize] {
                continue;
            }
            if !Self::holds_array(frame, node) {
                return Err(Self::copied_array(frame));
            }
            frame.lent[node as usize] = true;
        }
        frame.outs[id as usize] = Some(outcome.mutated);
        Ok(outcome.value)
    }

    /// What `held` holds, given up when nothing else will ask for it.
    fn take(held: &mut Value<S::Tag>, last: bool) -> Value<S::Tag> {
        if last {
            std::mem::replace(held, Value::Unit)
        } else {
            held.clone()
        }
    }

    /// The value of `id` for a call, given up by this frame when only the call reads it.
    fn argument(&mut self, frame: &mut Frame<'p, S>, id: u32) -> Result<Value<S::Tag>, Error> {
        let value = self.eval(frame, id)?;
        if frame.handover.once(id) {
            frame.values[id as usize] = None;
        }
        Ok(value)
    }

    fn match_region(body: &CheckedSourceBody, id: u32) -> Option<MatchRegion> {
        match &body.expressions[id as usize].kind {
            Kind::Match { region, .. } => *region,
            _ => None,
        }
    }

    /// Forget what the nodes `from..to` held, so the next pass of a loop recomputes them.
    fn clear(frame: &mut Frame<'p, S>, from: u32, to: u32) {
        for node in from as usize..to as usize {
            frame.values[node] = None;
            frame.outs[node] = None;
            frame.finals[node] = None;
            frame.lent[node] = false;
            frame.borrowed[node] = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Limits as CheckLimits;
    use crate::source_check::{CheckedSourceBodyExpr, check_module};
    use ast::SpanId;

    /// The one thing the interpreter re-checks: a node whose value leaves the domain the
    /// checker recorded for it. The checker never produces such a body, so this one is forged.
    #[test]
    fn a_value_outside_the_recorded_domain_is_reported_as_a_checker_bug() {
        let file = parser::parse_strict("f(n in 0 to 9) in 0 to 9: return n\n").unwrap();
        let program = vec![check_module("main", &file, &[], CheckLimits::default()).unwrap()];
        let checked = program[0].checked();
        let forged = CheckedSourceBody {
            effects: false,
            expressions: vec![CheckedSourceBodyExpr {
                span: SpanId::from(0),
                ty: SourceType::Integer {
                    lower: I256::ZERO,
                    upper: I256::from(3),
                },
                kind: Kind::Integer(I256::from(5)),
            }],
            root: 0,
            outputs: Vec::new(),
            mutated: Vec::new(),
            lengths: Vec::new(),
        };
        let mut frame = Frame {
            at: (0, 0),
            name: &checked.functions[0].name,
            body: &forged,
            arguments: Vec::new(),
            env: Rc::new(Vec::new()),
            values: vec![None],
            outs: vec![None],
            finals: vec![None],
            nesting: None,
            lent: vec![false],
            borrowed: vec![false],
            handover: Rc::default(),
        };
        let mut interpreter = Interpreter::new(&program);
        let error = interpreter.eval(&mut frame, 0).unwrap_err();
        assert!(
            matches!(error, Error::DomainViolated { node: 0, .. }),
            "{error:?}"
        );
    }
}
