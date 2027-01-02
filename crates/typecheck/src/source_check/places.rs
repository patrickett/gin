//! A place as it is written: `grid.[0].inner.n` starts at `grid` and steps into it. Brackets
//! around any part of it name the same place, so they are dropped.
use super::*;

#[derive(Clone, Copy)]
enum Step<'e> {
    Field(&'e Name),
    /// One element, or a part of an array when a length is written.
    Select(&'e SelectExpression),
}

pub(super) struct Place<'e> {
    /// What the first step is taken from: a local, or anything else that is no step itself.
    pub root: &'e Expression,
    /// Each step, with the place it leads to.
    steps: Vec<(Step<'e>, &'e Expression)>,
}

/// One element of an array a place goes through, `pair.[0]` of `pair.[0].inner.n`, and the fields
/// below it.
pub(super) struct Element<'e> {
    pub place: &'e Expression,
    pub select: &'e SelectExpression,
    pub fields: Vec<&'e Name>,
}

/// `expression` without the brackets around it.
pub(super) fn ungrouped(mut expression: &Expression) -> &Expression {
    while let Expr::Group(inner) = &expression.value {
        expression = inner;
    }
    expression
}

impl<'e> Place<'e> {
    pub fn of(expression: &'e Expression) -> Self {
        let mut root = ungrouped(expression);
        let mut steps = Vec::new();
        loop {
            let (step, base) = match &root.value {
                Expr::Member { base, name } => (Step::Field(name), &**base),
                Expr::Select(select) => (Step::Select(select), &select.base),
                _ => break,
            };
            steps.push((step, root));
            root = ungrouped(base);
        }
        steps.reverse();
        Self { root, steps }
    }

    /// How many expressions the place is written with, brackets aside.
    pub fn length(&self) -> usize {
        self.steps.len() + 1
    }

    /// The name the place starts at.
    pub fn name(&self) -> Option<&'e str> {
        match &self.root.value {
            Expr::Name(name) => Some(name.as_str()),
            _ => None,
        }
    }

    /// The name `a.b.c` starts at and the fields below it, when it steps through no index.
    pub fn path(&self) -> Option<(&'e str, Vec<&'e Name>)> {
        let fields = self.fields();
        (fields.len() == self.steps.len()).then_some((self.name()?, fields))
    }

    /// The fields between the root and the first index.
    pub fn fields(&self) -> Vec<&'e Name> {
        self.steps
            .iter()
            .map_while(|(step, _)| step.field())
            .collect()
    }

    /// [`Self::fields`] by name, as a loan or an effect keeps them.
    pub fn field_names(&self) -> Vec<String> {
        self.fields()
            .iter()
            .map(|field| field.value.clone())
            .collect()
    }

    /// The first index the place steps through.
    pub fn first_select(&self) -> Option<&'e SelectExpression> {
        self.steps.iter().find_map(|(step, _)| step.select())
    }

    /// Every index the place steps through, from the first.
    pub fn selects(&self) -> impl Iterator<Item = &'e SelectExpression> + use<'e> {
        let selects: Vec<_> = self
            .steps
            .iter()
            .filter_map(|(step, _)| step.select())
            .collect();
        selects.into_iter()
    }

    /// Whether the place is a field, at any depth, of something an index names.
    pub fn is_field_of_element(&self) -> bool {
        let mut below = self
            .steps
            .iter()
            .skip_while(|(step, _)| step.select().is_none());
        below.any(|(step, _)| step.field().is_some())
    }

    /// The last element the place goes through.
    pub fn element(&self) -> Option<Element<'e>> {
        let last = self
            .steps
            .iter()
            .rposition(|(step, _)| step.select().is_some())?;
        let fields = self.steps[last + 1..]
            .iter()
            .filter_map(|(step, _)| step.field())
            .collect();
        let (step, place) = self.steps[last];
        let select = step.select().filter(|select| select.length.is_none())?;
        Some(Element {
            place,
            select,
            fields,
        })
    }

    /// The array the place is an element of, through every index it ends in, and how many those
    /// are: `h.grid` and 2 for `h.grid.[n].[1]`.
    pub fn whole_array(&self) -> (&'e Expression, usize) {
        let steps = self.steps.iter().rev();
        let depth = steps
            .take_while(|(step, _)| step.select().is_some_and(|select| select.length.is_none()))
            .count();
        let above = self.steps[..self.steps.len() - depth].last();
        (above.map_or(self.root, |(_, place)| *place), depth)
    }
}

impl<'e> Step<'e> {
    fn field(self) -> Option<&'e Name> {
        match self {
            Self::Field(name) => Some(name),
            Self::Select(_) => None,
        }
    }

    fn select(self) -> Option<&'e SelectExpression> {
        match self {
            Self::Select(select) => Some(select),
            Self::Field(_) => None,
        }
    }
}
