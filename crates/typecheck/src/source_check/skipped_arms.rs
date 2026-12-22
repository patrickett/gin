//! The branches of `when` statements the checker proves can never run, so does not check.
//!
//! A body is recorded only when its recording makes as many domain conversions as the checker
//! counted. The recording holds both branches of every `when`, so the conversions of a branch
//! the checker passed over are missing from its count. They are known here: the checker notes
//! each visit of a branch as run or passed over, the recorder notes what each branch it records
//! converts, and the difference is what the branches passed over hold.
//!
//! A pass of a loop whose count is known, and what follows the loop, are parts of the same kind:
//! a pass that returns passes over the later ones and the rest.
//!
//! Only what a path is proved not to reach is noted as passed over, and it counts for the worlds
//! together only when none of them reaches it. A conversion missing for any other reason still
//! leaves the counts apart, and the body unrecorded.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Part {
    /// The operands of a comparison after the first, reached only through the ones before it.
    Operands,
    Then,
    Else,
}

/// Part of a `when`: the span of its condition, which comparison of it, and the part. Of a loop:
/// the span of its body, and `Then` with which pass, or `Else` for what follows the loop.
pub(super) type Arm = (SpanId, usize, Part);

/// The conversions of each branch recorded, in order.
pub(super) type Recorded = Vec<(Arm, u32)>;

/// An arm, on one of the visits a world made of its `when`.
type Visit = (Arm, u32);

#[derive(Debug, Clone, Default)]
pub(super) struct Visits {
    run: Vec<Visit>,
    passed_over: Vec<Visit>,
}

/// How far each list of the log is filled, to put it back there.
pub(super) struct Mark {
    world: (usize, usize),
    all: (usize, usize),
    counts: BTreeMap<(SpanId, usize), u32>,
}

#[derive(Default)]
pub(super) struct SkippedArms {
    /// How often the current world came to each comparison.
    counts: BTreeMap<(SpanId, usize), u32>,
    /// The visits of the current world, and of every world of the function.
    world: Visits,
    all: Visits,
    recorded: Recorded,
}

impl Visits {
    fn lengths(&self) -> (usize, usize) {
        (self.run.len(), self.passed_over.len())
    }

    fn truncate(&mut self, (run, passed_over): (usize, usize)) {
        self.run.truncate(run);
        self.passed_over.truncate(passed_over);
    }

    /// The conversions `recorded` holds in the branches no visit ran. `None` when a branch was
    /// recorded with different counts and which of them a visit is cannot be told.
    fn conversions(&self, recorded: &[(Arm, u32)]) -> Option<u32> {
        if self.passed_over.is_empty() {
            return Some(0);
        }
        let run: BTreeSet<&Visit> = self.run.iter().collect();
        let passed_over: BTreeSet<&Visit> = self.passed_over.iter().collect();
        let mut counts: BTreeMap<Arm, Vec<u32>> = BTreeMap::new();
        for (arm, count) in recorded {
            counts.entry(*arm).or_default().push(*count);
        }
        let mut total = 0u32;
        for (arm, visit) in passed_over.difference(&run) {
            let Some(counts) = counts.get(arm) else {
                continue;
            };
            let same = counts.iter().all(|count| *count == counts[0]);
            let count = match same {
                true => counts[0],
                false => *counts.get(*visit as usize)?,
            };
            total = total.checked_add(count)?;
        }
        Some(total)
    }
}

impl SkippedArms {
    pub(super) fn begin_function(&mut self) {
        *self = Self::default();
    }

    pub(super) fn begin_world(&mut self) {
        self.counts.clear();
        self.world = Visits::default();
    }

    /// The current world comes to comparison `leaf` of `condition`.
    pub(super) fn visit(&mut self, condition: SpanId, leaf: usize) {
        *self.counts.entry((condition, leaf)).or_default() += 1;
    }

    /// Whether `arm` can run on the current visit.
    pub(super) fn note(&mut self, arm: Arm, runs: bool) {
        let visits = self.counts.get(&(arm.0, 0)).copied();
        let visits = match arm.2 {
            Part::Operands => visits,
            _ => self.counts.get(&(arm.0, arm.1)).copied().or(visits),
        };
        let visit = (arm, visits.unwrap_or(1) - 1);
        for visits in [&mut self.world, &mut self.all] {
            match runs {
                true => visits.run.push(visit),
                false => visits.passed_over.push(visit),
            }
        }
    }

    pub(super) fn mark(&self) -> Mark {
        Mark {
            world: self.world.lengths(),
            all: self.all.lengths(),
            counts: self.counts.clone(),
        }
    }

    pub(super) fn rewind(&mut self, mark: Mark) {
        self.world.truncate(mark.world);
        self.all.truncate(mark.all);
        self.counts = mark.counts;
    }

    pub(super) fn begin_recording(&mut self) {
        self.recorded.clear();
    }

    /// The recorded conversions this world passed over.
    pub(super) fn in_world(&self) -> Option<u32> {
        self.world.conversions(&self.recorded)
    }

    /// The recorded conversions every world passed over.
    pub(super) fn in_all_worlds(&self, recorded: &[(Arm, u32)]) -> Option<u32> {
        self.all.conversions(recorded)
    }

    pub(super) fn recorded(&self) -> Recorded {
        self.recorded.clone()
    }
}

impl Checker<'_> {
    /// Where the recorder's count of conversions is, to go back to when it records again.
    pub(super) fn conversion_mark(&self) -> (u32, usize) {
        (self.conversions_recorded, self.skipped_arms.recorded.len())
    }

    pub(super) fn rewind_conversions(&mut self, (conversions, arms): (u32, usize)) {
        self.conversions_recorded = conversions;
        self.skipped_arms.recorded.truncate(arms);
    }

    /// `arm` is recorded: its conversions are those counted since there were `before`.
    pub(super) fn recorded_arm(&mut self, arm: Arm, before: u32) {
        let count = self.conversions_recorded - before;
        self.skipped_arms.recorded.push((arm, count));
    }
}
