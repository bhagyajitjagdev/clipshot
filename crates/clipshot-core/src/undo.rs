//! Snapshot undo and redo (E-02, ED-13, A1).
//!
//! Each step stores the whole state as it was before the change, the way
//! ShareX's editor does. A new change clears the redo stack.

use std::collections::VecDeque;

/// Most undo steps kept; older ones are dropped.
pub const UNDO_LIMIT: usize = 50;

#[derive(Clone, Debug)]
pub struct History<T> {
    undo: VecDeque<T>,
    redo: Vec<T>,
    limit: usize,
}

impl<T> Default for History<T> {
    fn default() -> Self {
        Self::new(UNDO_LIMIT)
    }
}

impl<T> History<T> {
    pub fn new(limit: usize) -> Self {
        Self {
            undo: VecDeque::new(),
            redo: Vec::new(),
            limit: limit.max(1),
        }
    }

    /// Records `before`, the state just before a change.
    pub fn record(&mut self, before: T) {
        self.redo.clear();
        if self.undo.len() == self.limit {
            self.undo.pop_front();
        }
        self.undo.push_back(before);
    }

    /// Returns the state to go back to, keeping `current` for redo.
    pub fn undo(&mut self, current: T) -> Option<T> {
        let previous = self.undo.pop_back()?;
        self.redo.push(current);
        Some(previous)
    }

    /// Returns the state to go forward to, keeping `current` for undo.
    pub fn redo(&mut self, current: T) -> Option<T> {
        let next = self.redo.pop()?;
        self.undo.push_back(current);
        Some(next)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_and_redo_walk_the_states() {
        let mut h = History::default();
        let mut state = 0;
        for next in 1..=3 {
            h.record(state);
            state = next;
        }
        state = h.undo(state).unwrap();
        assert_eq!(state, 2);
        state = h.undo(state).unwrap();
        assert_eq!(state, 1);
        state = h.redo(state).unwrap();
        assert_eq!(state, 2);
        assert!(h.can_redo());
        // A new change clears redo.
        h.record(state);
        assert!(!h.can_redo());
    }

    #[test]
    fn depth_is_capped() {
        let mut h = History::new(50);
        for i in 0..60 {
            h.record(i);
        }
        let mut state = 60;
        let mut steps = 0;
        while let Some(s) = h.undo(state) {
            state = s;
            steps += 1;
        }
        assert_eq!(steps, 50);
        assert_eq!(state, 10);
    }
}
