//! The memory-model interface.
//!
//! The scheduler never hard-codes a forgetting curve. It talks to a
//! [`MemoryModel`], which answers three questions about one learner–item pair:
//! how likely is recall right now, how does a review change the memory, and
//! how long until recall probability decays to a target.

use crate::Rating;

/// Latent memory state of one item for one learner (the "DSR" state).
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct MemoryState {
    /// Days for recall probability to decay from 100% to 90%.
    pub stability: f64,
    /// How hard the item is to strengthen, from 1 (easiest) to 10 (hardest).
    pub difficulty: f64,
}

/// A model of forgetting and of how reviews change memory.
///
/// Implement this to swap in a different model (half-life regression, an
/// ACT-R style model, a learned one) without touching scheduling policy.
/// All durations are in days and may be fractional.
pub trait MemoryModel {
    /// Probability in `[0, 1]` of recalling the item `elapsed_days` after its
    /// last review.
    fn retrievability(&self, state: &MemoryState, elapsed_days: f64) -> f64;

    /// State after the very first review of an item.
    fn initial_state(&self, rating: Rating) -> MemoryState;

    /// State after reviewing an item `elapsed_days` after its previous review.
    fn next_state(&self, state: &MemoryState, elapsed_days: f64, rating: Rating) -> MemoryState;

    /// Days until retrievability decays to `target_retention`.
    fn interval(&self, state: &MemoryState, target_retention: f64) -> f64;
}

impl<M: MemoryModel + ?Sized> MemoryModel for &M {
    fn retrievability(&self, state: &MemoryState, elapsed_days: f64) -> f64 {
        (**self).retrievability(state, elapsed_days)
    }
    fn initial_state(&self, rating: Rating) -> MemoryState {
        (**self).initial_state(rating)
    }
    fn next_state(&self, state: &MemoryState, elapsed_days: f64, rating: Rating) -> MemoryState {
        (**self).next_state(state, elapsed_days, rating)
    }
    fn interval(&self, state: &MemoryState, target_retention: f64) -> f64 {
        (**self).interval(state, target_retention)
    }
}
