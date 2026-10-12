//! # ink-state
//!
//! Undo/redo framework and the change model for non-destructive editing
//! (E2-T5).
//!
//! The design has two layers:
//!
//! 1. [`Change`] — small, **self-inverting** deltas over a [`ink_core::Page`].
//!    Applying a change mutates the page and returns the change that
//!    exactly reverses it; no document snapshots are ever stored.
//! 2. [`History`] — a bounded stack of [`Transaction`]s (grouped changes =
//!    one user action) with undo, redo, the branch-discard rule and
//!    count/byte limits.
//!
//! The framework is headless: it mutates the plain [`ink_core`] model and
//! knows nothing about rendering or input. Guarantees:
//!
//! - undo/redo restore the document **exactly** (equality-checked in
//!   tests), including paint order for insertions and deletions;
//! - a transaction is atomic: a failed change rolls back its prefix and
//!   leaves the stacks untouched;
//! - memory use is bounded by configuration, evicting oldest edits first.

pub mod change;
pub mod history;

mod error;

pub use change::Change;
pub use error::StateError;
pub use history::{History, HistoryLimits, Transaction};
