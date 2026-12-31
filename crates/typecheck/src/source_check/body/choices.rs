//! Conditions and the choices they make, recorded so that only what is reached runs.
//!
//! `a and b` is `b` where `a` holds and 0 where it does not; `a or b` is 1 where `a` holds and `b`
//! where it does not. Each comparison after the first is therefore in an arm of the choice before
//! it, and the condition as a whole is one comparison: whether that number is 1.
//!
//! What an arm or a comparison leaves in the locals around it leaves the choice beside its value,
//! in a bundle. Which locals those are is known once both arms are recorded, so the arms are
//! recorded again until the plan they were recorded by is the one they ask for.
use super::super::guards::{Connective, Leaf, Relation};
use super::*;

const FLAG: SourceType = SourceType::Integer {
    lower: I256::ZERO,
    upper: I256::ONE,
};

/// The passes a choice may take to settle: a plan kept from another recording, the locals that
/// change, the conversions of the arms, and the pass that follows them.
pub(super) const PLAN_PASSES_MAX: usize = 4;

/// What comparisons tell of the names they compare, for the ones whose name still holds the
/// number compared.
type Facts<'a> = Vec<(Leaf<'a>, ExitTest)>;

pub(super) struct Condition<'a> {
    pub(super) test: ExitTest,
    facts: Facts<'a>,
    connective: Connective,
    comparisons: usize,
}

impl<'a> Condition<'a> {
    /// Whether a condition of one comparison is decided by the ranges it compares, as the checker
    /// decides it. In a chain the checker may still take both sides, so both are recorded.
    pub(super) fn decided(&self, arena: &[CheckedSourceBodyExpr]) -> Option<bool> {
        if self.comparisons == 1 {
            let made = self.facts.first().map_or(&self.test, |(_, test)| test);
            Checker::recorded_test_truth(made, arena)
        } else {
            None
        }
    }

    /// What is known where the condition holds, or where it fails. A chain tells one side only.
    pub(super) fn told(&self, holds: bool) -> &[(Leaf<'a>, ExitTest)] {
        let telling = match self.connective {
            Connective::And => holds,
            Connective::Or => !holds,
        };
        if telling || self.comparisons == 1 {
            &self.facts
        } else {
            &[]
        }
    }
}

/// How the arms of a choice are recorded.
#[derive(Debug, Clone, Default, PartialEq)]
pub(in crate::source_check) struct ChoicePlan {
    /// The positions in the scope of the locals an arm changes.
    pub(super) changed: Vec<usize>,
    /// With any changed, the type of the value beside them; `None` when it is nothing.
    pub(super) lead: Option<SourceType>,
    /// The arms of a case give numbers and domain values: each domain value is read as its number
    /// in its own arm, as the checker reads it.
    pub(super) reads: bool,
    /// The arms of a case give a union and other cases of this wider one: each union is widened to
    /// it in its own arm.
    pub(super) widens: Option<SourceType>,
    /// With none changed, what each arm is converted to and what the choice then gives.
    converted: Option<(Option<SourceType>, Option<SourceType>, SourceType)>,
}

pub(super) enum Arm<'a> {
    Value(&'a Expression),
    /// The rest of a condition chain, from this arm on.
    Chain(&'a Expression, usize),
}

/// The member of a subject an arm is for: the subject, the member's schema and its binders.
pub(super) type Member<'a> = (u32, usize, Option<&'a PatternFields>);

/// One side of a choice: its value, and what is known or bound where it runs.
pub(super) struct Side<'a, 'f> {
    pub(super) arm: Arm<'a>,
    pub(super) facts: &'f [(Leaf<'a>, ExitTest)],
    pub(super) holds: bool,
    pub(super) member: Option<Member<'a>>,
}

/// What the arms of a case leave behind: the plan they are recorded by, and what they ask for.
pub(super) struct Leaving<'a, 'p> {
    pub(super) plan: &'p ChoicePlan,
    /// The locals before the case, which each arm starts from.
    pub(super) outer: Scope<'a>,
    pub(super) found: Vec<usize>,
    pub(super) values: Vec<u32>,
}

/// Where a recording can be taken back to.
pub(super) struct Rewind {
    nodes: usize,
    conversions: (u32, usize),
    folds: usize,
}

/// Whether the name `leaf` compares, if it is a local, is the same value in both scopes.
pub(super) fn still_names(leaf: &Leaf<'_>, before: &Scope<'_>, after: &Scope<'_>) -> bool {
    let Expr::Name(name) = &leaf.left.value else {
        return false;
    };
    let find = |scope: &Scope<'_>| {
        let local = scope.iter().rev().find(|(local, _)| *local == name);
        local.map(|(_, node)| *node)
    };
    find(before) == find(after)
}

/// The positions below `kept` that differ between two scopes.
pub(super) fn differing(kept: usize, before: &Scope<'_>, after: &Scope<'_>) -> Vec<usize> {
    (0..kept).filter(|&at| before[at] != after[at]).collect()
}

impl Rewind {
    pub(super) fn conversions(&self) -> (u32, usize) {
        self.conversions
    }
}

impl<'a> Checker<'a> {
    pub(super) fn rewind_point(&self, arena: &[CheckedSourceBodyExpr]) -> Rewind {
        Rewind {
            nodes: arena.len(),
            conversions: self.conversion_mark(),
            folds: self.recording.folds.len(),
        }
    }

    pub(super) fn rewind_to(&mut self, point: &Rewind, arena: &mut Vec<CheckedSourceBodyExpr>) {
        arena.truncate(point.nodes);
        self.rewind_conversions(point.conversions);
        self.recording.folds.truncate(point.folds);
    }

    /// `condition` as one comparison, each of its comparisons made only when it is reached.
    /// `noted` when the checker notes which of them its paths pass over.
    pub(super) fn record_condition(
        &mut self,
        condition: &'a Expression,
        noted: bool,
        parameter_count: usize,
        depth: usize,
        arena: &mut Vec<CheckedSourceBodyExpr>,
        scope: &mut Scope<'a>,
    ) -> Option<Condition<'a>> {
        let (connective, leaves) = super::super::guards::conditions(condition)?;
        let noted = noted.then_some(condition.span_id);
        let (test, facts) = self.record_comparisons(
            connective,
            &leaves,
            (0, noted),
            parameter_count,
            depth,
            arena,
            scope,
        )?;
        Some(Condition {
            test,
            facts,
            connective,
            comparisons: leaves.len(),
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn record_comparisons(
        &mut self,
        connective: Connective,
        leaves: &[Leaf<'a>],
        (at, noted): (usize, Option<SpanId>),
        parameter_count: usize,
        depth: usize,
        arena: &mut Vec<CheckedSourceBodyExpr>,
        scope: &mut Scope<'a>,
    ) -> Option<(ExitTest, Facts<'a>)> {
        let leaf = leaves[at];
        let span = leaf.left.span_id;
        let entered = scope.clone();
        let before = self.conversions_recorded;
        let test = self.record_leaf(&leaf, parameter_count, depth, arena, scope)?;
        if let Some(condition) = noted {
            self.recorded_arm((condition, at, Part::Operands), before);
        }
        let mut facts = Facts::new();
        if still_names(&leaf, &entered, scope) {
            facts.push((leaf, test.clone()));
        }
        if at + 1 == leaves.len() {
            return Some((self.single_comparison(&test, span, arena)?, facts));
        }
        let goes_on = connective == Connective::And;
        let choice = self.single_comparison(&test, span, arena)?;
        let kept = scope.len();
        let start = self.rewind_point(arena);
        let mut changed: Vec<usize> = Vec::new();
        for _ in 0..2 {
            let mut found = Vec::new();
            let mut later = Facts::new();
            let mut starts = [0; 2];
            let mut values = [0; 2];
            for (side, holds) in [true, false].into_iter().enumerate() {
                starts[side] = arena.len() as u32;
                let mut inside = scope.clone();
                let mut narrowed = inside.clone();
                let value = if holds == goes_on {
                    for (leaf, test) in &facts {
                        self.narrow_by_test(leaf, test, holds, parameter_count, arena, &mut inside);
                    }
                    narrowed.clone_from(&inside);
                    let (rest, told) = self.record_comparisons(
                        connective,
                        leaves,
                        (at + 1, noted),
                        parameter_count,
                        depth,
                        arena,
                        &mut inside,
                    )?;
                    later = told;
                    found = differing(kept, &narrowed, &inside);
                    self.flag_of(&rest, span, arena)?
                } else {
                    push_integer(arena, span, I256::from(i64::from(holds)))
                };
                let value = self.widened_to(value, FLAG, span, arena)?;
                values[side] = self.arm_bundle(
                    Some(value),
                    &changed,
                    &inside,
                    &narrowed,
                    scope,
                    span,
                    arena,
                )?;
            }
            if found != changed {
                self.rewind_to(&start, arena);
                changed = found;
                continue;
            }
            let region = SelectRegion {
                then_start: starts[0],
                else_start: starts[1],
                exclusive: true,
            };
            let chosen =
                self.select_node(&choice, values[0], values[1], span, Some(region), arena)?;
            let entered = scope.clone();
            let flag = self.unpack_choice(&changed, Some(FLAG), chosen, scope, span, arena)?;
            facts.retain(|(leaf, _)| still_names(leaf, &entered, scope));
            facts.extend(later);
            return Some((Self::is_set(flag, span, arena), facts));
        }
        None
    }

    /// 1 where `test` holds and 0 where it does not.
    pub(super) fn flag_of(
        &mut self,
        test: &ExitTest,
        span: SpanId,
        arena: &mut Vec<CheckedSourceBodyExpr>,
    ) -> Option<u32> {
        let one = push_integer(arena, span, I256::ONE);
        let zero = push_integer(arena, span, I256::ZERO);
        let flag = self.select_node(test, one, zero, span, None, arena)?;
        self.widened_to(flag, FLAG, span, arena)
    }

    pub(super) fn is_set(
        flag: u32,
        span: SpanId,
        arena: &mut Vec<CheckedSourceBodyExpr>,
    ) -> ExitTest {
        ExitTest::Compare {
            relation: Relation::Equal,
            left: flag,
            right: push_integer(arena, span, I256::ONE),
            upper: None,
        }
    }

    /// `test` as one comparison: a membership (`x is in D`, two comparisons sharing their arms)
    /// as whether both flags of its bounds are 1, so that each arm of the choice it makes is a
    /// branch of its own.
    pub(super) fn single_comparison(
        &mut self,
        test: &ExitTest,
        span: SpanId,
        arena: &mut Vec<CheckedSourceBodyExpr>,
    ) -> Option<ExitTest> {
        let ExitTest::Compare {
            relation,
            left,
            right,
            upper: Some(upper),
        } = test
        else {
            return Some(test.clone());
        };
        let mut bound = |checker: &mut Self, relation, right| {
            let test = ExitTest::Compare {
                relation,
                left: *left,
                right,
                upper: None,
            };
            checker.flag_of(&test, span, arena)
        };
        let low = bound(self, Relation::GreaterOrEqual, *right)?;
        let high = bound(self, Relation::LessOrEqual, *upper)?;
        let start = arena.len();
        let both = record_arithmetic(CheckedArithmetic::Add, span, start, (low, high), arena)?;
        Some(ExitTest::Compare {
            relation: if *relation == Relation::Within {
                Relation::Equal
            } else {
                Relation::Less
            },
            left: both,
            right: push_integer(arena, span, I256::from(2)),
            upper: None,
        })
    }

    /// Which member `subject` is, as a test naming the one `pattern` names, and what that
    /// member's arm binds.
    pub(super) fn record_member_test(
        &mut self,
        subject: &'a Expression,
        pattern: &'a VariantPattern,
        parameter_count: usize,
        depth: usize,
        arena: &mut Vec<CheckedSourceBodyExpr>,
        scope: &mut Scope<'a>,
    ) -> Option<(ExitTest, Member<'a>)> {
        let subject = self.record_expr(subject, parameter_count, depth + 1, arena, scope)?;
        let ty = arena[subject as usize].ty;
        let schema = self.recorded_pattern(ty, &pattern.constructor.value)?;
        let mut members = Vec::new();
        for variant in self.recorded_variants(ty) {
            let SourceType::Aggregate { id } = variant else {
                return None;
            };
            members.push(self.module.instances[id as usize].schema());
        }
        if members.is_empty() {
            members.push(schema);
        }
        let (members, named) = self.split_members(ty, schema, Some(pattern), &members)?;
        let test = ExitTest::Tag {
            subject,
            members,
            named,
        };
        Some((test, (subject, schema, pattern.fields.as_ref())))
    }

    /// A choice that gives a value: the first of `sides` where `test` holds, else the second.
    /// `key` is the expression it is, and for a chain which arm.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn record_choice(
        &mut self,
        key: (SpanId, usize),
        test: &ExitTest,
        sides: [Side<'a, '_>; 2],
        parameter_count: usize,
        depth: usize,
        arena: &mut Vec<CheckedSourceBodyExpr>,
        scope: &mut Scope<'a>,
    ) -> Option<u32> {
        let span = key.0;
        let kept = scope.len();
        let start = self.rewind_point(arena);
        let mut plan = self.kept_plan(key, kept);
        for _ in 0..PLAN_PASSES_MAX {
            let mut found = Vec::new();
            let mut starts = [0; 2];
            let mut raw = [0; 2];
            let mut values = [None; 2];
            for (at, side) in sides.iter().enumerate() {
                starts[at] = arena.len() as u32;
                let mut inside = scope.clone();
                if let Some((subject, schema, fields)) = side.member {
                    self.bind_fields(subject, schema, fields, arena, &mut inside)?;
                }
                for (leaf, test) in side.facts {
                    self.narrow_by_test(
                        leaf,
                        test,
                        side.holds,
                        parameter_count,
                        arena,
                        &mut inside,
                    );
                }
                let narrowed = inside.clone();
                raw[at] = self.record_arm(&side.arm, parameter_count, depth, arena, &mut inside)?;
                found.extend(differing(kept, &narrowed, &inside));
                let to = plan
                    .converted
                    .and_then(|(then, other, _)| if at == 0 { then } else { other });
                values[at] = match to {
                    Some(to) => self.arm_as(raw[at], to, span, arena),
                    None => self.arm_value(raw[at], &plan, &inside, &narrowed, scope, span, arena),
                };
            }
            let mut wanted = self.plan_of(found, &raw, arena)?;
            let mut chosen = None;
            if wanted.changed.is_empty() {
                let end = self.rewind_point(arena);
                let joined = self.join_arms(raw[0], raw[1], span, arena, true)?;
                // An arm converted after the other is not its own run of nodes.
                if joined.then_to.is_some() {
                    wanted.converted = Some((joined.then_to, joined.other_to, joined.ty));
                    self.rewind_to(&end, arena);
                }
                chosen = Some((joined.then, joined.other, joined.ty));
            }
            if wanted != plan {
                self.rewind_to(&start, arena);
                plan = wanted;
                continue;
            }
            let region = Some(SelectRegion {
                then_start: starts[0],
                else_start: starts[1],
                exclusive: true,
            });
            let (then, other) = (values[0]?, values[1]?);
            let node = match (plan.converted, chosen) {
                (Some((_, _, ty)), _) => {
                    self.build_select(test, then, other, ty, span, region, arena)?
                }
                (None, Some((then, other, ty))) => {
                    self.build_select(test, then, other, ty, span, region, arena)?
                }
                (None, None) => self.select_node(test, then, other, span, region, arena)?,
            };
            let value = self.unpack_choice(&plan.changed, plan.lead, node, scope, span, arena)?;
            self.recording.plans.insert(key, plan);
            return Some(value);
        }
        None
    }

    pub(super) fn record_arm(
        &mut self,
        arm: &Arm<'a>,
        parameter_count: usize,
        depth: usize,
        arena: &mut Vec<CheckedSourceBodyExpr>,
        scope: &mut Scope<'a>,
    ) -> Option<u32> {
        match *arm {
            Arm::Value(value) => self.record_expr(value, parameter_count, depth + 1, arena, scope),
            Arm::Chain(chain, index) => {
                self.record_chain(chain, index, parameter_count, depth + 1, arena, scope)
            }
        }
    }

    /// The choice on which member a subject is: the first of `arms` for the member `member`
    /// names, the second for every other. A subject whose member is known takes its arm and
    /// nothing else is recorded.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn record_member_choice(
        &mut self,
        key: (SpanId, usize),
        test: &ExitTest,
        arms: [(Arm<'a>, Option<Member<'a>>); 2],
        member: Member<'a>,
        parameter_count: usize,
        depth: usize,
        arena: &mut Vec<CheckedSourceBodyExpr>,
        scope: &mut Scope<'a>,
    ) -> Option<u32> {
        let (subject, named, _) = member;
        if let CheckedSourceBodyKind::Construct { schema, .. } = arena[subject as usize].kind {
            let (arm, binds) = &arms[usize::from(schema as usize != named)];
            let kept = scope.len();
            if let Some((subject, schema, fields)) = *binds {
                self.bind_fields(subject, schema, fields, arena, scope)?;
            }
            let value = self.record_arm(arm, parameter_count, depth, arena, scope)?;
            scope.truncate(kept);
            return Some(value);
        }
        let sides = arms.map(|(arm, member)| Side {
            arm,
            facts: &[],
            holds: true,
            member,
        });
        self.record_choice(key, test, sides, parameter_count, depth, arena, scope)
    }

    /// The plan the choice `key` settled on when it was last recorded. An enclosing choice
    /// records its arms more than once: starting from it keeps nested choices from each doubling
    /// the work.
    pub(super) fn kept_plan(&self, key: (SpanId, usize), kept: usize) -> ChoicePlan {
        self.recording
            .plans
            .get(&key)
            .filter(|plan| plan.changed.iter().all(|&at| at < kept))
            .cloned()
            .unwrap_or_default()
    }

    /// The plan arms giving `values` ask for when `found` are the locals they change.
    pub(super) fn plan_of(
        &self,
        mut found: Vec<usize>,
        values: &[u32],
        arena: &[CheckedSourceBodyExpr],
    ) -> Option<ChoicePlan> {
        found.sort_unstable();
        found.dedup();
        let lead = if found.is_empty() {
            None
        } else {
            Some(self.lead_of(values, arena)?).filter(|ty| *ty != SourceType::Unit)
        };
        Some(ChoicePlan {
            changed: found,
            lead,
            reads: false,
            widens: None,
            converted: None,
        })
    }

    /// Whether arms giving `values` give a number in one and a domain value in another.
    pub(super) fn mixes_numbers(&self, values: &[u32], arena: &[CheckedSourceBodyExpr]) -> bool {
        let mut types = values.iter().map(|node| arena[*node as usize].ty);
        types
            .clone()
            .any(|ty| matches!(ty, SourceType::Integer { .. }))
            && types.any(|ty| self.domain_bounds_of(ty).is_some())
    }

    /// The function's result, when arms giving `values` give a union in one and another type in
    /// another, all of them cases of that result.
    pub(super) fn widens_to(
        &mut self,
        values: &[u32],
        arena: &[CheckedSourceBodyExpr],
    ) -> Option<SourceType> {
        let result @ SourceType::Sum { id } = self.recording.result? else {
            return None;
        };
        let types = || values.iter().map(|node| arena[*node as usize].ty);
        let first = types().next()?;
        if types().all(|ty| ty == first) || !types().any(|ty| matches!(ty, SourceType::Sum { .. }))
        {
            return None;
        }
        let wider = self.sum_variants(id).ok()?;
        for value in values {
            let cases = match arena[*value as usize].ty {
                SourceType::Sum { id } => self.sum_variants(id).ok()?,
                ty => vec![ty],
            };
            if !cases.iter().all(|case| self.case_fits(*case, &wider)) {
                return None;
            }
        }
        Some(result)
    }

    /// The one type `values` have beside the locals that change: a number and a domain value are
    /// a number.
    fn lead_of(&self, values: &[u32], arena: &[CheckedSourceBodyExpr]) -> Option<SourceType> {
        let nodes = || values.iter().copied();
        let numbers = || {
            let mut hull: Option<(I256, I256)> = None;
            for node in nodes() {
                let (low, high) = match arena[node as usize].ty {
                    SourceType::Integer { lower, upper } => (lower, upper),
                    ty => self.domain_bounds_of(ty)?,
                };
                hull = Some(hull.map_or((low, high), |(a, b)| (a.min(low), b.max(high))));
            }
            hull.map(|(lower, upper)| SourceType::Integer { lower, upper })
        };
        join(arena, nodes())
            .or_else(|| self.sum_of(arena, nodes()))
            .or_else(|| self.sum_of_generic(arena, nodes()))
            .or_else(numbers)
    }

    /// What an arm giving `value` ends in: the value, or the bundle of it and each changed local.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn arm_value(
        &mut self,
        value: u32,
        plan: &ChoicePlan,
        inside: &Scope<'a>,
        narrowed: &Scope<'a>,
        before: &Scope<'a>,
        span: SpanId,
        arena: &mut Vec<CheckedSourceBodyExpr>,
    ) -> Option<u32> {
        if plan.changed.is_empty() {
            if let Some(result) = plan.widens
                && matches!(arena[value as usize].ty, SourceType::Sum { .. })
                && arena[value as usize].ty != result
            {
                return self.widened_sum(value, result, span, arena);
            }
            let domain = self.domain_bounds_of(arena[value as usize].ty).is_some();
            return if plan.reads && domain {
                self.read_number(value, span, arena)
            } else {
                Some(value)
            };
        }
        let lead = match plan.lead {
            Some(ty @ SourceType::Integer { .. }) => {
                let number = self.read_number(value, span, arena)?;
                Some(self.lead_to(number, ty, span, arena)?)
            }
            Some(ty) => Some(self.lead_to(value, ty, span, arena)?),
            None => None,
        };
        let bundle = self.arm_bundle(lead, &plan.changed, inside, narrowed, before, span, arena)?;
        if let Some(ty) = plan.lead {
            self.bundle_lead_as(bundle, ty, arena)?;
        }
        Some(bundle)
    }

    /// What the arm of a case giving `value` ends in, and `scope` as it was before the case.
    pub(super) fn leave_arm(
        &mut self,
        value: u32,
        leaving: &mut Leaving<'a, '_>,
        scope: &mut Scope<'a>,
        span: SpanId,
        arena: &mut Vec<CheckedSourceBodyExpr>,
    ) -> Option<u32> {
        let outer = &leaving.outer;
        leaving.found.extend(differing(outer.len(), outer, scope));
        leaving.values.push(value);
        let left = self.arm_value(value, leaving.plan, scope, outer, outer, span, arena);
        scope.clone_from(outer);
        left
    }

    /// The value of `chosen`, with each changed local rebound to its part of it.
    pub(super) fn unpack_choice(
        &mut self,
        changed: &[usize],
        lead: Option<SourceType>,
        chosen: u32,
        scope: &mut Scope<'a>,
        span: SpanId,
        arena: &mut Vec<CheckedSourceBodyExpr>,
    ) -> Option<u32> {
        if changed.is_empty() {
            return Some(chosen);
        }
        self.unpack_changed(
            changed,
            usize::from(lead.is_some()),
            chosen,
            scope,
            span,
            arena,
        )?;
        Some(match lead {
            Some(ty) => push(
                arena,
                span,
                ty,
                CheckedSourceBodyKind::Part {
                    bundle: chosen,
                    index: 0,
                },
            ),
            None => push(arena, span, SourceType::Unit, CheckedSourceBodyKind::Unit),
        })
    }
}
