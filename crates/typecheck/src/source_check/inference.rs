//! Type and number arguments a call leaves out.
//!
//! * `ArrayView.new(storage, len)`: a function of a generic type, called through the type
//!   name, has no receiver to read the type's parameters from.
//! * `identity(x)`: a free generic function written without its leading type arguments.
//!
//! Each missing argument is the one the value arguments determine (their types are unified
//! with the parameter types, numbers included: `[Byte; 16]` against `[element; capacity]`),
//! else the one the expected result type determines, else the call is an error naming the
//! parameter. Written arguments keep their meaning: a call whose argument count equals the
//! written parameter count is explicit, and each argument fewer omits one type parameter,
//! the leading ones first. `ArrayView(Byte, 16).new(...)` names every argument itself.
//!
//! The result is the same list of type arguments an explicit call has, so bounds, number
//! ranges, claims and the recording of the call see no difference.
use super::calls::{CallSite, Function, Parameter, Passing, Settled};
use super::*;
use aggregates::EvalTask;

impl<'a> Checker<'a> {
    /// How many explicit type parameters this call omits, when it leaves any argument to be
    /// inferred. `None`: every type argument is written or comes from the receiver.
    pub(super) fn inference_plan(
        &mut self,
        interface: &Function,
        receiver: Option<&'a Expression>,
        written: usize,
    ) -> Result<Option<usize>> {
        let explicit = interface.parameters.len() - interface.implicit_types;
        let supplied = written + usize::from(receiver.is_some());
        let Some(omitted) = explicit.checked_sub(supplied) else {
            return Ok(None);
        };
        let open_implicit = interface.implicit_types > 0 && !self.is_placed(receiver)?;
        Ok((open_implicit || omitted > 0).then_some(omitted))
    }

    /// Whether the receiver's type is known before it is evaluated: a call's result is not.
    fn is_placed(&mut self, receiver: Option<&'a Expression>) -> Result<bool> {
        match receiver {
            Some(receiver) => self.is_place(receiver),
            None => Ok(false),
        }
    }

    /// `Type(arguments).function`: a function of a generic type with the type written out.
    /// Yields the function and the type arguments the written type supplies.
    pub(super) fn applied_target(
        &mut self,
        callee: &'a Expression,
    ) -> Result<Option<(usize, Vec<SourceType>)>> {
        let Expr::Member { base, name } = &callee.value else {
            return Ok(None);
        };
        let Expr::Call {
            callee: head,
            arguments,
        } = &base.value
        else {
            return Ok(None);
        };
        let Expr::Name(head_name) = &head.value else {
            return Ok(None);
        };
        self.charge(self.proof.generics.len() + 1)?;
        if self.local_position(head_name)?.is_some()
            || self.proof.generics.contains(&head_name.as_str())
        {
            return Ok(None);
        }
        if self.lookup_symbol(head_name, false)?.is_none() || self.gives_fields(&arguments.value)? {
            return Ok(None);
        }
        let scope = self.generic_scope();
        let ty = self.resolve_type(base, &scope)?;
        let (SourceType::Aggregate { id } | SourceType::Sum { id }) = ty else {
            return Err(Flaw::unexplained(SourceCheckError::Type));
        };
        self.name(name)?;
        let schema = self.module.instances[id as usize].schema();
        let owner = self.module.layouts[schema].schema.name.clone();
        let Some(function) = self.layout_method(schema, name)? else {
            let detail = format!("`{owner}` has no function `{}`", name.value);
            return Err(self.explain(
                SourceCheckError::Type,
                SourceCheckCode::UnknownMethod,
                detail,
                explain::Support::Fix("use one the type declares, or add it there".to_owned()),
            ));
        };
        Ok(Some((
            function,
            self.module.instances[id as usize].arguments.clone(),
        )))
    }

    /// Whether `Type(arguments)` builds a value: an argument is a field, named (`inner: x`) or
    /// given by the local of its name (`inner`). A type's arguments are never locals.
    fn gives_fields(&mut self, arguments: &'a [Spanned<Argument>]) -> Result<bool> {
        for argument in arguments {
            self.charge(self.proof.generics.len() + 1)?;
            let given = match &argument.value {
                Argument::Named { .. } => true,
                Argument::Positional(value) => match &value.value {
                    Expr::Name(name) => {
                        !self.proof.generics.contains(&name.as_str())
                            && self.local_position(name)?.is_some()
                    }
                    _ => false,
                },
                Argument::Typed { .. } => false,
            };
            if given {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(super) fn generic_scope(&self) -> Vec<(&'a str, SourceType)> {
        self.proof
            .generics
            .iter()
            .enumerate()
            .map(|(index, name)| {
                (
                    *name,
                    SourceType::Generic {
                        index: index as u32,
                    },
                )
            })
            .collect()
    }

    /// The generic parameters a template mentions.
    fn mentioned_generics(&mut self, root: SourceType, output: &mut Vec<u32>) -> Result<()> {
        let mut pending = vec![root];
        while let Some(ty) = pending.pop() {
            self.charge(1)?;
            match ty {
                SourceType::Generic { index } => output.push(index),
                SourceType::Aggregate { id }
                | SourceType::Sum { id }
                | SourceType::Array { id }
                | SourceType::Sequence { id }
                | SourceType::Function { id } => {
                    let arguments = &self.module.instances[id as usize].arguments;
                    self.charge(arguments.len())?;
                    pending.extend_from_slice(&self.module.instances[id as usize].arguments);
                }
                SourceType::Integer { .. } | SourceType::Unit => {}
            }
        }
        Ok(())
    }

    fn parameter_label(interface: &Function, index: usize) -> String {
        interface
            .signature
            .type_parameters
            .get(index)
            .cloned()
            .unwrap_or_else(|| format!("#{index}"))
    }

    /// A call whose type arguments are partly left to inference. The arguments are evaluated
    /// first, without the parameter types they would be viewed as; the second visit unifies
    /// those with the parameter types, fills what is left from `context` (the type the call
    /// is expected to yield) and then proceeds as an explicit call does.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn inferred_call_tasks(
        &mut self,
        site: CallSite<'a>,
        interface: Rc<Function>,
        omitted: usize,
        visited: bool,
        pending: &mut Vec<EvalTask<'a>>,
        values: &mut Vec<Value>,
    ) -> Result<()> {
        let CallSite {
            expression,
            function,
            receiver,
            arguments,
            expected: context,
            ..
        } = site;
        let list: &[Spanned<Argument>] = arguments.map_or(&[], |arguments| &arguments.value);
        self.charge(self.proof.generics.len() + list.len() * 2)?;
        let scope = self.generic_scope();
        let count = interface
            .parameters
            .iter()
            .filter(|parameter| matches!(parameter, Parameter::Type))
            .count();
        let mut slots: Vec<Option<SourceType>> = vec![None; count];
        if interface.implicit_types > 0 && self.is_placed(receiver)? {
            let known = self.receiver_type_arguments(receiver, interface.implicit_types)?;
            for (slot, ty) in slots.iter_mut().zip(known) {
                *slot = Some(ty);
            }
        }
        let mut supplied: Vec<&'a Expression> = receiver.into_iter().collect();
        for argument in list {
            let Argument::Positional(value) = &argument.value else {
                return Err(self.argument_named(SourceCheckError::Type, argument.span_id));
            };
            supplied.push(value);
        }
        let mut supplied = supplied.into_iter();
        let mut skip = omitted;
        let mut slot = interface.implicit_types;
        let mut expressions: Vec<(&'a Expression, SourceType)> = Vec::new();
        for parameter in interface.parameters.iter().skip(interface.implicit_types) {
            match parameter {
                Parameter::Type if skip > 0 => {
                    skip -= 1;
                    slot += 1;
                }
                Parameter::Type => {
                    let written = supplied.next().ok_or_else(|| {
                        self.wrong_count(function, &interface, list.len(), receiver.is_some())
                    })?;
                    slots[slot] = Some(self.resolve_type(written, &scope)?);
                    slot += 1;
                }
                Parameter::Value(template) => {
                    let written = supplied.next().ok_or_else(|| {
                        self.wrong_count(function, &interface, list.len(), receiver.is_some())
                    })?;
                    expressions.push((written, *template));
                }
            }
        }
        if skip > 0 || supplied.next().is_some() {
            return Err(self.wrong_count(function, &interface, list.len(), receiver.is_some()));
        }
        let passing = interface.value_passing();
        if !visited {
            self.charge(expressions.len() + 1)?;
            self.check_call_borrows(&expressions, &passing)?;
            pending.push(EvalTask::Expression(expression, context, true));
            let arguments = expressions.into_iter().zip(passing).enumerate();
            for (at, ((argument, template), passing)) in arguments.rev() {
                // What the parameter's type does not depend on an open argument for is known.
                let mut mentioned = Vec::new();
                self.mentioned_generics(template, &mut mentioned)?;
                let closed = mentioned
                    .iter()
                    .all(|index| slots.get(*index as usize).is_some_and(Option::is_some));
                let expected = if closed {
                    let known: Vec<SourceType> = slots
                        .iter()
                        .map(|slot| slot.unwrap_or(SourceType::Unit))
                        .collect();
                    Self::argument_context(argument, self.substitute(template, &known)?)
                } else {
                    self.written_rows(argument, template)?
                };
                let place = self.is_lent_place(argument, passing, interface.addressed(at))?;
                if place {
                    pending.push(EvalTask::Borrow(argument, passing == Passing::Mut));
                } else {
                    pending.push(EvalTask::Expression(argument, expected, false));
                }
            }
            return Ok(());
        }
        if values.len() < expressions.len() {
            return Err(Flaw::unexplained(SourceCheckError::Malformed));
        }
        let actual = values.split_off(values.len() - expressions.len());
        self.still_lent(&expressions, &passing)?;
        self.give_arguments(
            &expressions,
            &passing,
            &interface.signature.addressed,
            &actual,
        )?;
        let mut measured = false;
        // Arguments first: they are what the call is given.
        for (position, ((argument, template), value)) in expressions.iter().zip(&actual).enumerate()
        {
            let mut ty = value
                .sum
                .map(|id| SourceType::Sum { id })
                .or(value.structural)
                .unwrap_or(value.ty);
            // A literal given for an array of bytes is as long as its text.
            if let Some(array) = self.text_array_type(argument, *template)? {
                ty = array;
            }
            let mut mentioned = Vec::new();
            self.mentioned_generics(*template, &mut mentioned)?;
            if mentioned.is_empty() {
                continue;
            }
            if self.is_sized(*template)
                && let Some((lower, upper)) = self.view_length(*value)?
            {
                let Some(array) = self.measured_view(argument, *value)? else {
                    let detail = format!(
                        "argument {} of `{}` is an array whose length is known while compiling, but this is a view whose length is only known to be in {lower} to {upper}",
                        position + 1,
                        interface.signature.name,
                    );
                    return Err(self.explain(
                        SourceCheckError::Type,
                        SourceCheckCode::LengthNotShown,
                        detail,
                        explain::Support::Fix(
                            "give an array whose length is known while compiling".to_owned(),
                        ),
                    ));
                };
                ty = array;
                measured = true;
            }
            if self.infer_argument(*template, ty, &mut slots).is_err() {
                let detail = format!(
                    "argument {} of `{}` has type `{}`, which does not agree with the type or number arguments the other arguments give",
                    position + 1,
                    interface.signature.name,
                    self.type_label(ty),
                );
                return Err(self.explain(
                    SourceCheckError::Type,
                    SourceCheckCode::TypeMismatch,
                    detail,
                    explain::Support::Fix(
                        "give arguments that agree, or write the type arguments".to_owned(),
                    ),
                ));
            }
        }
        // Then the type the call is expected to yield.
        if slots.iter().any(Option::is_none)
            && let Some(context) = context
        {
            let mut trial = slots.clone();
            if self
                .infer_argument(interface.signature.result, context, &mut trial)
                .is_ok()
            {
                slots = trial;
            }
        }
        let mut types = Vec::with_capacity(slots.len());
        for (index, slot) in slots.iter().enumerate() {
            let Some(ty) = slot else {
                let name = Self::parameter_label(&interface, index);
                let detail = format!(
                    "cannot infer `{name}` for `{}`: no argument and no expected type determines it",
                    interface.signature.name,
                );
                return Err(self.explain(
                    SourceCheckError::Type,
                    SourceCheckCode::CannotInferType,
                    detail,
                    explain::Support::Fix("write it in the call".to_owned()),
                ));
            };
            types.push(*ty);
        }
        self.check_inferred_numbers(&interface, &types)?;
        let constraints = self.settle_types(&interface, &mut types)?;
        let call = Settled {
            function,
            interface: &interface,
            expressions: &expressions,
            passing: &passing,
            types: &types,
            constraints: &constraints,
        };
        let value = self.finish_call(expression, call, actual)?;
        // A view may be another length on another path, but one call calls one instance.
        if measured && self.settled_differently(expression) {
            let detail = format!(
                "`{}` is given a view whose length differs from path to path, so no one number says how long it is",
                interface.signature.name,
            );
            return Err(self.explain(
                SourceCheckError::Type,
                SourceCheckCode::LengthNotShown,
                detail,
                explain::Support::Fix("make every path give a view of the same length".to_owned()),
            ));
        }
        values.push(value);
        Ok(())
    }

    /// Whether `ty` is `[element; n]` for a number parameter `n`.
    fn is_sized(&self, ty: SourceType) -> bool {
        matches!(ty, SourceType::Array { id }
            if self.module.instances[id as usize].head == CheckedSourceInstanceHead::Sized)
    }

    /// `[1, 2]` given for `[Byte; n]`, or `['hi', 'yo']` for `[[Byte; 2]; n]`: an array of as
    /// many numbers or rows as are written.
    fn written_rows(
        &mut self,
        argument: &'a Expression,
        template: SourceType,
    ) -> Result<Option<SourceType>> {
        let (Expr::Array(array), SourceType::Array { id }) = (&argument.value, template) else {
            return Ok(None);
        };
        let row = self.module.instances[id as usize].arguments[0];
        let rowed = self.flat_element(row).is_some_and(|(leaf, _)| leaf != row);
        if array.length.is_some() || !(rowed || self.is_range(row)) {
            return Ok(None);
        }
        let mut mentioned = Vec::new();
        self.mentioned_generics(row, &mut mentioned)?;
        if !mentioned.is_empty() {
            return Ok(None);
        }
        let extent = u32::try_from(array.elements.len())
            .map_err(|_| Flaw::unexplained(SourceCheckError::Budget))?;
        self.array_type(row, extent).map(Some)
    }

    /// The numbers inferred for a generic type's parameters lie within the ranges it declares.
    fn check_inferred_numbers(&mut self, interface: &Function, types: &[SourceType]) -> Result<()> {
        if interface.implicit_types == 0 {
            return Ok(());
        }
        let Some((owner, _)) = interface.signature.name.rsplit_once('.') else {
            return Ok(());
        };
        self.charge(self.module.type_names.len() + 1)?;
        let Some(schema) = self
            .module
            .type_names
            .iter()
            .find(|(name, _)| name == owner)
            .map(|(_, schema)| *schema)
        else {
            return Ok(());
        };
        self.check_number_arguments(schema, &types[..interface.implicit_types.min(types.len())])
    }
}
