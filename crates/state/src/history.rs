//! Bounded undo/redo history built purely from [`Change`] inverses.
//!
//! Semantics:
//!
//! - A [`Transaction`] is one user action: an ordered group of changes
//!   applied together and reverted together (E2-T5.3).
//! - [`History::record`] applies the transaction forward and stores its
//!   inverse; **branching rule**: recording after an undo discards the redo
//!   branch (E2-T5.4).
//! - Application is atomic per transaction: if any change fails, the
//!   already-applied prefix is rolled back and the stacks are untouched.
//! - History is bounded by transaction count *and* approximate retained
//!   bytes; the oldest transactions are evicted first (E2-T5.2).
//! - [`History::record_continuous_transform`] and
//!   [`History::record_continuous_viewport`] coalesce consecutive frames of
//!   a drag or camera gesture into a single undoable action;
//!   [`History::seal_continuous`] ends a run so the next gesture records a
//!   fresh step.

use std::collections::VecDeque;

use ink_core::{ObjectId, Page, Viewport};
use ink_geometry::Affine;

use crate::change::Change;
use crate::error::StateError;

/// Bounds for the undo history.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HistoryLimits {
    /// Maximum number of undoable transactions.
    pub max_transactions: usize,
    /// Approximate maximum retained bytes across undoable transactions.
    /// A single transaction larger than this bound is kept anyway (a
    /// transaction can never be split).
    pub max_bytes: usize,
}

impl Default for HistoryLimits {
    fn default() -> Self {
        Self {
            max_transactions: 256,
            max_bytes: 64 * 1024 * 1024,
        }
    }
}

/// One user action: an ordered group of changes applied and reverted as a
/// unit.
#[derive(Clone, Debug, PartialEq)]
pub struct Transaction {
    label: String,
    changes: Vec<Change>,
}

impl Transaction {
    /// Creates an empty transaction with a label.
    #[must_use]
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            changes: Vec::new(),
        }
    }

    /// Creates a transaction from an ordered change list.
    #[must_use]
    pub fn of(label: impl Into<String>, changes: Vec<Change>) -> Self {
        Self {
            label: label.into(),
            changes,
        }
    }

    /// Appends a change (builder style).
    pub fn push(&mut self, change: Change) -> &mut Self {
        self.changes.push(change);
        self
    }

    /// The user-facing label.
    #[must_use]
    pub fn label(&self) -> &str {
        &self.label
    }

    /// The changes in application order.
    #[must_use]
    pub fn changes(&self) -> &[Change] {
        &self.changes
    }

    /// Whether the transaction carries no changes.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    /// Approximate retained bytes.
    #[must_use]
    pub fn byte_size(&self) -> usize {
        48 + self.label.len() + self.changes.iter().map(Change::byte_size).sum::<usize>()
    }

    /// Applies all changes in order and returns the transaction that
    /// exactly reverts them. If any change fails, the prefix already
    /// applied is rolled back and the page is left unchanged.
    fn apply(mut self, page: &mut Page) -> Result<Self, StateError> {
        let mut inverses: Vec<Change> = Vec::with_capacity(self.changes.len());
        for change in self.changes.drain(..) {
            match change.apply(page) {
                Ok(inverse) => inverses.push(inverse),
                Err(error) => {
                    // Undo the prefix, newest change first.
                    for inverse in inverses.into_iter().rev() {
                        let _ = inverse.apply(page);
                    }
                    return Err(error);
                }
            }
        }
        // Reverting a transaction applies the per-change inverses in reverse.
        inverses.reverse();
        Ok(Self {
            label: self.label,
            changes: inverses,
        })
    }
}

/// The undo/redo stack.
#[derive(Debug)]
pub struct History {
    limits: HistoryLimits,
    undo: VecDeque<Transaction>,
    redo: Vec<Transaction>,
    undo_bytes: usize,
    sealed: bool,
}

impl History {
    /// Creates an empty history with the given bounds.
    #[must_use]
    pub fn new(limits: HistoryLimits) -> Self {
        Self {
            limits,
            undo: VecDeque::new(),
            redo: Vec::new(),
            undo_bytes: 0,
            sealed: false,
        }
    }

    /// The active bounds.
    #[must_use]
    pub fn limits(&self) -> HistoryLimits {
        self.limits
    }

    /// Whether [`History::undo`] has work to do.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// Whether [`History::redo`] has work to do.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Number of undoable transactions.
    #[must_use]
    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }

    /// Number of redoable transactions.
    #[must_use]
    pub fn redo_len(&self) -> usize {
        self.redo.len()
    }

    /// Approximate retained bytes on the undo stack.
    #[must_use]
    pub fn undo_bytes(&self) -> usize {
        self.undo_bytes
    }

    /// Label of the next undoable action, when any.
    #[must_use]
    pub fn undo_label(&self) -> Option<&str> {
        self.undo.back().map(Transaction::label)
    }

    /// Label of the next redoable action, when any.
    #[must_use]
    pub fn redo_label(&self) -> Option<&str> {
        self.redo.last().map(Transaction::label)
    }

    /// Clears both stacks.
    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.undo_bytes = 0;
    }

    /// Applies `transaction` to `page` and records it as one undoable
    /// action. Empty transactions are ignored. Recording discards the redo
    /// branch.
    ///
    /// # Errors
    /// Propagates [`StateError`]; the page and both stacks are left
    /// unchanged (per-transaction atomicity).
    pub fn record(&mut self, page: &mut Page, transaction: Transaction) -> Result<(), StateError> {
        if transaction.is_empty() {
            return Ok(());
        }
        let inverse = transaction.apply(page)?;
        self.redo.clear();
        // A discrete action is a hard boundary: continuous updates never
        // merge into it.
        self.sealed = true;
        self.push_undo(inverse);
        Ok(())
    }

    /// Undoes the latest transaction, returning its label.
    ///
    /// # Errors
    /// [`StateError`] when the transaction no longer matches the document
    /// (never expected in normal use; the transaction is dropped).
    pub fn undo(&mut self, page: &mut Page) -> Result<Option<String>, StateError> {
        let Some(transaction) = self.undo.pop_back() else {
            return Ok(None);
        };
        self.undo_bytes = self.undo_bytes.saturating_sub(transaction.byte_size());
        let label = transaction.label().to_string();
        let inverse = transaction.apply(page)?;
        self.redo.push(inverse);
        self.sealed = true;
        Ok(Some(label))
    }

    /// Re-applies the most recently undone transaction, returning its label.
    ///
    /// # Errors
    /// Same conditions as [`History::undo`].
    pub fn redo(&mut self, page: &mut Page) -> Result<Option<String>, StateError> {
        let Some(transaction) = self.redo.pop() else {
            return Ok(None);
        };
        let label = transaction.label().to_string();
        let inverse = transaction.apply(page)?;
        self.sealed = true;
        self.push_undo(inverse);
        Ok(Some(label))
    }

    /// Records a continuous transform update (e.g. a drag frame), merging
    /// it into the previous entry when both are single `SetTransform`
    /// edits of the same object and no redo branch is open. Returns `true`
    /// when the update was merged, `false` when it started a new entry.
    ///
    /// This is what keeps a 200-frame drag as one undo step: the existing
    /// inverse already restores the state from before the drag started.
    ///
    /// # Errors
    /// [`StateError::ObjectNotFound`] for an unknown object.
    pub fn record_continuous_transform(
        &mut self,
        page: &mut Page,
        id: ObjectId,
        to: Affine,
    ) -> Result<bool, StateError> {
        let inverse = Change::SetTransform { id, to }.apply(page)?;
        if !self.sealed && self.redo.is_empty() {
            if let Some(top) = self.undo.back() {
                if let [Change::SetTransform { id: top_id, .. }] = top.changes() {
                    if *top_id == id {
                        return Ok(true);
                    }
                }
            }
        }
        self.redo.clear();
        self.sealed = false;
        self.push_undo(Transaction::of("Transform object", vec![inverse]));
        Ok(false)
    }

    /// Records a continuous camera update (one frame of a pan/zoom
    /// gesture), merging it into the previous entry when both are single
    /// [`Change::SetViewport`] edits and no redo branch is open or seal
    /// pending. Returns `true` when the update was merged.
    ///
    /// Callers should [`History::seal_continuous`] when the gesture ends so
    /// the next gesture becomes a separate undo step. The final renormalized
    /// viewport is recorded through this method as well, before sealing.
    ///
    /// # Errors
    /// Propagates [`StateError`]; the page and both stacks are left
    /// unchanged.
    pub fn record_continuous_viewport(
        &mut self,
        page: &mut Page,
        to: Viewport,
    ) -> Result<bool, StateError> {
        let inverse = Change::SetViewport { to }.apply(page)?;
        if !self.sealed && self.redo.is_empty() {
            if let Some(top) = self.undo.back() {
                if let [Change::SetViewport { .. }] = top.changes() {
                    return Ok(true);
                }
            }
        }
        self.redo.clear();
        self.sealed = false;
        self.push_undo(Transaction::of("Move camera", vec![inverse]));
        Ok(false)
    }

    /// Ends the current continuous run (gesture end, tool switch). The next
    /// continuous update starts a fresh undo step instead of merging.
    pub fn seal_continuous(&mut self) {
        self.sealed = true;
    }

    fn push_undo(&mut self, transaction: Transaction) {
        self.undo_bytes += transaction.byte_size();
        self.undo.push_back(transaction);
        while self.undo.len() > self.limits.max_transactions
            || (self.undo_bytes > self.limits.max_bytes && self.undo.len() > 1)
        {
            let Some(evicted) = self.undo.pop_front() else {
                break;
            };
            self.undo_bytes = self.undo_bytes.saturating_sub(evicted.byte_size());
        }
    }
}
