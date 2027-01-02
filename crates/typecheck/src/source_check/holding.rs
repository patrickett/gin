//! What values hold, themselves or inside them: the owners and the loans they reach.
use super::*;
use loans::{Loan, LoanRef};

/// An owner, by its position in the high half, or one of its loans, counted from one in the low.
type Node = u64;

/// The owners at a point of the check. A value that borrows holds its loan, and the loans tied to
/// it, rather than the place it borrows, unless `through` says to go on into that place.
pub(super) struct Holding<'o> {
    pub(super) owners: &'o [aggregates::SharedOwner],
    pub(super) through: fn(&Loan) -> bool,
}

/// The nodes reached, ascending.
pub(super) struct Held(Vec<Node>);

fn owner_node(owner: usize) -> Node {
    (owner as Node) << 32
}

fn loan_node(loan: LoanRef) -> Node {
    owner_node(loan.owner) + Node::from(loan.index) + 1
}

impl Holding<'_> {
    fn node(&self, value: &Value) -> Option<Node> {
        let Some(handle) = value.borrow else {
            return value.owner.map(owner_node);
        };
        let through = self
            .owners
            .get(handle.owner)
            .and_then(|owner| owner.lent.get(handle.index as usize))
            .is_some_and(self.through);
        if through {
            value.owner.map(owner_node)
        } else {
            Some(loan_node(handle))
        }
    }

    pub(super) fn reach<'v>(
        &self,
        values: impl Iterator<Item = &'v Value>,
        work: &mut u32,
    ) -> Result<Held> {
        let mut pending: Vec<Node> = values.filter_map(|value| self.node(value)).collect();
        let mut seen = Vec::new();
        while let Some(node) = pending.pop() {
            prepay(work, 1)?;
            if let Err(at) = seen.binary_search(&node) {
                seen.insert(at, node);
                self.follow(node, &mut pending);
            }
        }
        Ok(Held(seen))
    }

    fn follow(&self, node: Node, pending: &mut Vec<Node>) {
        let Some(owner) = self.owners.get((node >> 32) as usize) else {
            return;
        };
        match (node as u32).checked_sub(1) {
            None => pending.extend(owner.children.iter().filter_map(|child| self.node(child))),
            Some(index) => {
                if let Some(loan) = owner.lent.get(index as usize) {
                    pending.extend(loan.tied.iter().copied().map(loan_node));
                }
            }
        }
    }
}

impl Held {
    pub(super) fn owner(&self, owner: usize) -> bool {
        self.0.binary_search(&owner_node(owner)).is_ok()
    }

    pub(super) fn loan(&self, loan: LoanRef) -> bool {
        self.0.binary_search(&loan_node(loan)).is_ok()
    }

    pub(super) fn owners(&self) -> impl Iterator<Item = usize> {
        let nodes = self.0.iter();
        nodes
            .filter(|node| **node as u32 == 0)
            .map(|node| (node >> 32) as usize)
    }

    pub(super) fn loans(&self) -> impl Iterator<Item = LoanRef> {
        self.0.iter().filter_map(|node| {
            Some(LoanRef {
                owner: (node >> 32) as usize,
                index: (*node as u32).checked_sub(1)?,
            })
        })
    }
}

impl<'a> Checker<'a> {
    pub(super) fn held_in(&mut self, value: Value) -> Result<Held> {
        let holding = Holding {
            owners: &self.proof.owners,
            through: |_| false,
        };
        holding.reach([value].iter(), &mut self.remaining)
    }

    /// What the values of the expression being checked hold before any name does.
    pub(super) fn held_unnamed(&mut self) -> Result<Held> {
        let holding = Holding {
            owners: &self.proof.owners,
            through: |_| false,
        };
        holding.reach(self.proof.unnamed.iter(), &mut self.remaining)
    }

    /// What the locals still available hold.
    pub(super) fn held_by_names(&mut self) -> Result<Held> {
        self.held_with(&[])
    }

    /// What is held at all: by the locals still available and by values with no name yet.
    pub(super) fn held_now(&mut self) -> Result<Held> {
        let unnamed = std::mem::take(&mut self.proof.unnamed);
        let held = self.held_with(&unnamed);
        self.proof.unnamed = unnamed;
        held
    }

    fn held_with(&mut self, unnamed: &[Value]) -> Result<Held> {
        self.charge(self.proof.names.len() + 1)?;
        let holding = Holding {
            owners: &self.proof.owners,
            through: |_| false,
        };
        let locals = self.proof.names.iter().map(|(_, value)| value);
        let holders = locals.filter(|value| value.available).chain(unnamed);
        holding.reach(holders, &mut self.remaining)
    }
}
