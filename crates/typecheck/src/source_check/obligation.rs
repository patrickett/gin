//! What a value still owes: whether it must be ended, and which of its slots were moved out.

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Obligation {
    pub(super) live: bool,
    /// Everything the value held went elsewhere.
    pub(super) drained: bool,
    /// The slots moved out, ascending.
    pub(super) moved: Vec<u32>,
}

impl Obligation {
    pub(super) fn is_moved(&self, slot: u32) -> bool {
        self.moved.binary_search(&slot).is_ok()
    }

    /// Move `slot` out of the `extent` there are. When it was the last one, the value has nothing
    /// left to end.
    pub(super) fn take(&mut self, slot: u32, extent: u32) {
        let Err(at) = self.moved.binary_search(&slot) else {
            return;
        };
        self.moved.insert(at, slot);
        if self.moved.len() == extent as usize {
            self.drained = true;
            self.live = false;
        }
    }

    /// Put a value back into `slot`.
    pub(super) fn refill(&mut self, slot: u32) {
        if let Ok(at) = self.moved.binary_search(&slot) {
            self.moved.remove(at);
            self.drained = false;
        }
    }
}
