//! Unions in registers: testing a member, building one, and moving a value between unions.

use super::*;

impl Context<'_> {
    /// An `i1` that holds when `value`, a `ty`, is its member `case`.
    pub(crate) fn member_test(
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
    pub(crate) fn payload_of(
        &self,
        ty: &SourceType,
        value: &str,
        case: &SourceType,
    ) -> Option<String> {
        let parts: Vec<&str> = value.split(", ").filter(|part| !part.is_empty()).collect();
        let mut payload = Vec::new();
        for k in self.payload_registers(ty, self.schema_of(case)?)? {
            payload.push(*parts.get(k)?);
        }
        Some(payload.join(", "))
    }

    /// Member `case`, whose payload registers are `payload`, as a value of the sum `to`. A number
    /// case becomes `to`'s number case.
    pub(crate) fn encode_member(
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
    pub(crate) fn reencode(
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
    pub(crate) fn reencode_into(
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
                    self.select_registers(
                        &format!("re{id}_{k}s"),
                        &test,
                        (&encoded, &rest),
                        to,
                        ops,
                    )?
                }
            });
        }
        chosen
    }

    /// `value`, a `from` union, as a `to` union holding all its cases. When every member has
    /// the same tag in both and payloads start after the tag in both, the registers are kept and
    /// zeros pad them to the wider union's width.
    pub(crate) fn widen_sum(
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
    pub(crate) fn into_number_case(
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
        let value = self.to_register(value, from, &format!("zn{id}"), ops);
        self.encode_member(&value, &number_case, to, id, ops)
    }

    /// `then_value` or `else_value`, values of `ty`, by `condition`, register by register.
    pub(crate) fn select_registers(
        &self,
        id: &str,
        condition: &str,
        (then_value, else_value): (&str, &str),
        ty: &SourceType,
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
                "    {name} = arith.select {condition}, {then_value}, {else_value} : {}",
                self.number_type(ty)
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
}

/// `values` as runs of consecutive values, `(first, count)`, lowest first.
pub(crate) fn value_runs(values: impl Iterator<Item = i64>) -> Vec<(i64, i64)> {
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
