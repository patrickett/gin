//! The interval each number of a body is known to lie in, and the order facts between numbers.
//!
//! Both are found by identity, which counts up from zero in each function, so reading an
//! interval or the facts about a number is constant work. A narrowing is followed through the
//! facts from the numbers it changed, never over every number the body has made.

use std::collections::{HashMap, HashSet};

use super::*;

/// `left operator right`: an order between two numbers, by identity.
pub(super) type Fact = (u32, BinaryOperator, u32);

/// An interval before a narrowing changed it, so a failed one can be undone.
type Before = Vec<(u32, (I256, I256))>;

/// The interval of each number, by identity.
#[derive(Clone, Default)]
pub(super) struct Scalars {
    bounds: Vec<Option<(I256, I256)>>,
    count: usize,
    /// Numbers narrowed without following their facts: the next settle starts from them too.
    unsettled: Vec<u32>,
}

impl Scalars {
    pub(super) fn get(&self, identity: u32) -> Option<(I256, I256)> {
        self.bounds.get(identity as usize).copied().flatten()
    }

    pub(super) fn get_mut(&mut self, identity: u32) -> Option<&mut (I256, I256)> {
        self.bounds
            .get_mut(identity as usize)
            .and_then(Option::as_mut)
    }

    pub(super) fn contains(&self, identity: u32) -> bool {
        self.get(identity).is_some()
    }

    pub(super) fn insert(&mut self, identity: u32, lower: I256, upper: I256) {
        let index = identity as usize;
        if index >= self.bounds.len() {
            self.bounds.resize(index + 1, None);
        }
        if self.bounds[index].is_none() {
            self.count += 1;
        }
        self.bounds[index] = Some((lower, upper));
        if lower > upper {
            self.unsettled.push(identity);
        }
    }

    /// `identity` was narrowed without following its facts.
    pub(super) fn unsettle(&mut self, identity: u32) {
        self.unsettled.push(identity);
    }

    /// How many numbers have an interval.
    pub(super) fn len(&self) -> usize {
        self.count
    }

    #[cfg(test)]
    pub(super) fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub(super) fn clear(&mut self) {
        self.bounds.clear();
        self.count = 0;
        self.unsettled.clear();
    }

    #[cfg(test)]
    pub(super) fn capacity(&self) -> usize {
        self.bounds.capacity()
    }

    /// Makes `from <= to` (`from < to` when strict) hold of the two intervals: `to` can be no
    /// lower than `from`, `from` no higher than `to`. Returns the numbers it narrowed.
    fn order(
        &mut self,
        from: u32,
        to: u32,
        strict: bool,
        before: &mut Before,
    ) -> Result<[Option<u32>; 2]> {
        let step = if strict { I256::ONE } else { I256::ZERO };
        let (from_lower, _) = self
            .get(from)
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
        let (to_lower, to_upper) = self
            .get(to)
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
        let lower = from_lower
            .checked_add(step)
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
        let upper = to_upper
            .checked_sub(step)
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
        let mut narrowed = [None, None];
        if lower > to_lower {
            before.push((to, (to_lower, to_upper)));
            self.bounds[to as usize] = Some((lower, to_upper));
            narrowed[0] = Some(to);
        }
        let (from_lower, from_upper) = self
            .get(from)
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
        if upper < from_upper {
            before.push((from, (from_lower, from_upper)));
            self.bounds[from as usize] = Some((from_lower, upper));
            narrowed[1] = Some(from);
        }
        Ok(narrowed)
    }

    fn undo(&mut self, before: Before) {
        for (identity, bounds) in before.into_iter().rev() {
            self.bounds[identity as usize] = Some(bounds);
        }
    }
}

/// The order facts, with where each number's facts are in the list.
#[derive(Clone, Default)]
pub(super) struct Facts {
    list: Vec<Fact>,
    about: HashMap<u32, Vec<u32>>,
}

impl Facts {
    pub(super) fn push(&mut self, fact: Fact) {
        let position = self.list.len() as u32;
        self.list.push(fact);
        self.index(fact, position);
    }

    fn index(&mut self, (left, _, right): Fact, position: u32) {
        self.about.entry(left).or_default().push(position);
        if right != left {
            self.about.entry(right).or_default().push(position);
        }
    }

    pub(super) fn retain(&mut self, keep: impl FnMut(&Fact) -> bool) {
        self.list.retain(keep);
        self.about.clear();
        for position in 0..self.list.len() {
            self.index(self.list[position], position as u32);
        }
    }

    pub(super) fn clear(&mut self) {
        self.list.clear();
        self.about.clear();
    }

    pub(super) fn iter(&self) -> std::slice::Iter<'_, Fact> {
        self.list.iter()
    }

    pub(super) fn len(&self) -> usize {
        self.list.len()
    }

    #[cfg(test)]
    pub(super) fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    #[cfg(test)]
    pub(super) fn capacity(&self) -> usize {
        self.list.capacity()
    }

    fn about(&self, identity: u32) -> &[u32] {
        self.about.get(&identity).map_or(&[], Vec::as_slice)
    }
}

/// The orders a fact puts between its numbers: `(from, to, strict)` for `from <= to`, or
/// `from < to` when strict.
fn orderings((left, operator, right): Fact) -> Result<[Option<(u32, u32, bool)>; 2]> {
    Ok(match operator {
        BinaryOperator::Equal => [Some((left, right, false)), Some((right, left, false))],
        BinaryOperator::Less => [Some((left, right, true)), None],
        BinaryOperator::LessOrEqual => [Some((left, right, false)), None],
        BinaryOperator::Greater => [Some((right, left, true)), None],
        BinaryOperator::GreaterOrEqual => [Some((right, left, false)), None],
        _ => return Err(Flaw::unexplained(SourceCheckError::Unsupported)),
    })
}

impl<'a> Checker<'a> {
    pub(super) fn narrow_scalar(&mut self, value: Value) -> Result<()> {
        self.charge(1)?;
        let Some(identity) = value.identity else {
            return self.settle(&[]);
        };
        let bounds = self
            .proof
            .scalars
            .get_mut(identity)
            .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
        bounds.0 = bounds.0.max(value.lower);
        bounds.1 = bounds.1.min(value.upper);
        self.settle(&[identity])
    }

    /// Follows the facts from `changed`, and from whatever was narrowed without following them,
    /// until every fact holds of the intervals. An empty interval, or a cycle of facts that keeps
    /// raising a bound (`a < b`, `b < a`), is no world. When it fails, no interval has changed.
    pub(super) fn settle(&mut self, changed: &[u32]) -> Result<()> {
        let mut start = std::mem::take(&mut self.proof.scalars.unsettled);
        start.extend_from_slice(changed);
        let mut before = Vec::new();
        let settled = self.follow_facts(&start, &mut before);
        if settled.is_err() {
            self.proof.scalars.undo(before);
            self.proof.scalars.unsettled = start;
        }
        settled
    }

    /// Round by round: each round follows the facts of the numbers the last one narrowed. Without
    /// a cycle that keeps raising a bound, the rounds stop before there is one per number.
    fn follow_facts(&mut self, start: &[u32], before: &mut Before) -> Result<()> {
        let mut round = start.to_vec();
        let mut queued = HashMap::new();
        for pass in 0..=self.proof.scalars.len() {
            if round.is_empty() {
                return Ok(());
            }
            let mut next = Vec::new();
            for node in round {
                let (lower, upper) = self
                    .proof
                    .scalars
                    .get(node)
                    .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
                if lower > upper {
                    return Err(self.miswritten(
                        SourceCheckError::Type,
                        SourceCheckCode::ImpossibleClaim,
                        "what is compared here can never hold",
                        "change what is compared",
                    ));
                }
                self.charge(self.proof.facts.about(node).len() + 1)?;
                let facts = &self.proof.facts;
                let scalars = &mut self.proof.scalars;
                for position in facts.about(node) {
                    let fact = facts.list[*position as usize];
                    for (from, to, strict) in orderings(fact)?.into_iter().flatten() {
                        for narrowed in scalars
                            .order(from, to, strict, before)?
                            .into_iter()
                            .flatten()
                        {
                            if queued.insert(narrowed, pass) != Some(pass) {
                                next.push(narrowed);
                            }
                        }
                    }
                }
            }
            round = next;
        }
        Err(self.miswritten(
            SourceCheckError::Type,
            SourceCheckCode::ImpossibleClaim,
            "what is compared here can never hold",
            "change what is compared",
        ))
    }

    pub(super) fn entails(
        &mut self,
        operator: BinaryOperator,
        left: u32,
        right: u32,
    ) -> Result<bool> {
        self.charge(2)?;
        if !self.proof.scalars.contains(left) || !self.proof.scalars.contains(right) {
            return Err(Flaw::unexplained(SourceCheckError::Type));
        }
        match operator {
            BinaryOperator::Equal => {
                Ok(self.reaches(left, right, false)? && self.reaches(right, left, false)?)
            }
            BinaryOperator::Less => self.reaches(left, right, true),
            BinaryOperator::LessOrEqual => self.reaches(left, right, false),
            BinaryOperator::Greater => self.reaches(right, left, true),
            BinaryOperator::GreaterOrEqual => self.reaches(right, left, false),
            _ => Err(Flaw::unexplained(SourceCheckError::Unsupported)),
        }
    }

    /// Whether the facts order `from` before `to`, through some fact that is strict when `strict`.
    fn reaches(&mut self, from: u32, to: u32, strict: bool) -> Result<bool> {
        let mut seen = HashSet::new();
        let mut pending = vec![(from, false)];
        while let Some((node, path_strict)) = pending.pop() {
            self.charge(1)?;
            if node == to && (!strict || path_strict) {
                return Ok(true);
            }
            if !seen.insert((node, path_strict)) {
                continue;
            }
            self.charge(self.proof.facts.about(node).len())?;
            let facts = &self.proof.facts;
            for position in facts.about(node) {
                let fact = facts.list[*position as usize];
                for (edge_from, edge_to, edge_strict) in orderings(fact)?.into_iter().flatten() {
                    if !self.proof.scalars.contains(edge_from)
                        || !self.proof.scalars.contains(edge_to)
                    {
                        return Err(Flaw::unexplained(SourceCheckError::Type));
                    }
                    if edge_from == node {
                        pending.push((edge_to, path_strict || edge_strict));
                    }
                }
            }
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The earlier way: every fact over every interval, pass after pass, until none changes.
    fn every_fact(bounds: &mut [(I256, I256)], facts: &[Fact]) -> Result<()> {
        let mut next = bounds.to_vec();
        for _ in 0..=next.len() {
            let mut changed = false;
            for fact in facts {
                for (from, to, strict) in orderings(*fact)?.into_iter().flatten() {
                    let (from, to) = (from as usize, to as usize);
                    let step = if strict { I256::ONE } else { I256::ZERO };
                    let lower = next[from]
                        .0
                        .checked_add(step)
                        .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
                    let upper = next[to]
                        .1
                        .checked_sub(step)
                        .ok_or_else(|| Flaw::unexplained(SourceCheckError::Type))?;
                    if lower > next[to].0 {
                        next[to].0 = lower;
                        changed = true;
                    }
                    if upper < next[from].1 {
                        next[from].1 = upper;
                        changed = true;
                    }
                }
            }
            if next.iter().any(|(lower, upper)| lower > upper) {
                return Err(Flaw::unexplained(SourceCheckError::Type));
            }
            if !changed {
                bounds.copy_from_slice(&next);
                return Ok(());
            }
        }
        Err(Flaw::unexplained(SourceCheckError::Type))
    }

    #[test]
    fn following_what_changed_agrees_with_every_fact_every_pass() {
        use BinaryOperator::*;
        let operators = [Equal, Less, LessOrEqual, Greater, GreaterOrEqual];
        let numbers = [
            I256::MIN,
            I256::from(-3),
            I256::from(-1),
            I256::ZERO,
            I256::ONE,
            I256::from(2),
            I256::from(5),
            I256::MAX,
        ];
        let mut seed = 2026u32;
        let mut next = move || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 16) as usize
        };
        let interval = |next: &mut dyn FnMut() -> usize| {
            let (a, b) = (
                numbers[next() % numbers.len()],
                numbers[next() % numbers.len()],
            );
            (a.min(b), a.max(b))
        };
        let source = parser::parse_strict("").unwrap();
        for _ in 0..3000 {
            let mut checker = Checker::new(&source, crate::Limits::default());
            let count = 1 + next() % 6;
            let mut expected = Vec::new();
            for identity in 0..count {
                let (lower, upper) = interval(&mut next);
                let value = checker
                    .fresh_value(SourceType::Integer { lower, upper })
                    .unwrap();
                assert_eq!(value.identity, Some(identity as u32));
                expected.push((lower, upper));
            }
            let mut facts = Vec::new();
            for _ in 0..10 {
                let identity = (next() % count) as u32;
                let (got, want) = match next() % 3 {
                    0 => {
                        let fact = (
                            identity,
                            operators[next() % operators.len()],
                            (next() % count) as u32,
                        );
                        facts.push(fact);
                        checker.proof.facts.push(fact);
                        (
                            checker.settle(&[fact.0, fact.2]),
                            every_fact(&mut expected, &facts),
                        )
                    }
                    1 => {
                        let (lower, upper) = interval(&mut next);
                        let mut value = Value::integer(lower, upper);
                        value.identity = Some(identity);
                        let own = &mut expected[identity as usize];
                        *own = (own.0.max(lower), own.1.min(upper));
                        (
                            checker.narrow_scalar(value),
                            every_fact(&mut expected, &facts),
                        )
                    }
                    _ => {
                        let bounds = checker.proof.scalars.get_mut(identity).unwrap();
                        if bounds.0 < bounds.1 {
                            bounds.0 = bounds.0.checked_add(I256::ONE).unwrap();
                            expected[identity as usize].0 = bounds.0;
                        }
                        checker.proof.scalars.unsettle(identity);
                        (Ok(()), Ok(()))
                    }
                };
                let kind = |outcome: Result<()>| outcome.map_err(|flaw| flaw.kind);
                assert_eq!(kind(got), kind(want), "{facts:?}");
                for (identity, bounds) in expected.iter().enumerate() {
                    assert_eq!(
                        checker.proof.scalars.get(identity as u32),
                        Some(*bounds),
                        "{facts:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_narrowing_without_facts_reads_only_its_own_interval() {
        let source = parser::parse_strict("").unwrap();
        let mut checker = Checker::new(&source, crate::Limits::default());
        let wide = SourceType::Integer {
            lower: I256::ZERO,
            upper: I256::from(100),
        };
        let values: Vec<Value> = (0..2000)
            .map(|_| checker.fresh_value(wide).unwrap())
            .collect();
        let mut value = values[1999];
        value.lower = I256::from(10);
        value.upper = I256::from(20);
        let before = checker.remaining;
        checker.narrow_scalar(value).unwrap();
        assert!(before - checker.remaining < 10);
        assert_eq!(
            checker.proof.scalars.get(1999),
            Some((I256::from(10), I256::from(20)))
        );
    }
}
