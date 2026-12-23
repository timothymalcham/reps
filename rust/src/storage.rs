//! The stored form of a [`Card`] and a [`ReviewLog`]: their fields plus a
//! version number, checked when loading.
//!
//! The version is what lets a later release change the stored shape and
//! still read what earlier releases wrote. `vectors/README.md` specifies
//! the shape for other language implementations.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::card::{Card, Phase, Rating, Retention, ReviewLog};
use crate::grading::Response;
use crate::model::MemoryState;

/// The version written into every stored [`Card`] and [`ReviewLog`].
/// Loading accepts this version and data with no version, which is read as
/// version 1, and refuses anything newer.
pub const STORAGE_VERSION: u32 = 1;

fn first_version() -> u32 {
    1
}

/// Why stored data was refused.
#[derive(Debug)]
pub(crate) enum StorageError {
    Version(u32),
    NewWithHistory,
    MissingHistory(Phase),
    Stability(f64),
    Difficulty(f64),
}

impl fmt::Display for StorageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Version(version) => write!(
                f,
                "stored version {version} is newer than this build reads ({STORAGE_VERSION})"
            ),
            Self::NewWithHistory => {
                f.write_str("a new card cannot have a memory state or a last review")
            }
            Self::MissingHistory(phase) => write!(
                f,
                "a card in the {phase:?} phase needs a memory state and a last review"
            ),
            Self::Stability(stability) => {
                write!(f, "stability {stability} is not a positive number")
            }
            Self::Difficulty(difficulty) => write!(f, "difficulty {difficulty} is not a number"),
        }
    }
}

fn check_version(version: u32) -> Result<(), StorageError> {
    match version {
        1..=STORAGE_VERSION => Ok(()),
        // Version 0 was never written; treat it like any unknown version.
        other => Err(StorageError::Version(other)),
    }
}

#[derive(Serialize, Deserialize)]
pub(crate) struct StoredCard {
    #[serde(default = "first_version")]
    version: u32,
    phase: Phase,
    step: u32,
    memory: Option<MemoryState>,
    due: i64,
    last_review: Option<i64>,
    reps: u32,
    lapses: u32,
    #[serde(default)]
    desired_retention: Option<Retention>,
}

impl From<Card> for StoredCard {
    fn from(card: Card) -> Self {
        Self {
            version: STORAGE_VERSION,
            phase: card.phase,
            step: card.step,
            memory: card.memory,
            due: card.due,
            last_review: card.last_review,
            reps: card.reps,
            lapses: card.lapses,
            desired_retention: card.desired_retention,
        }
    }
}

impl TryFrom<StoredCard> for Card {
    type Error = StorageError;

    /// Refuses versions this build does not know and cards in a state the
    /// scheduler never produces, so corrupt data fails at the door rather
    /// than scheduling strangely later.
    fn try_from(stored: StoredCard) -> Result<Self, Self::Error> {
        check_version(stored.version)?;
        match (stored.phase, stored.memory, stored.last_review) {
            (Phase::New, None, None) => {}
            (Phase::New, _, _) => return Err(StorageError::NewWithHistory),
            (_, Some(memory), Some(_)) => {
                if !(memory.stability.is_finite() && memory.stability > 0.0) {
                    return Err(StorageError::Stability(memory.stability));
                }
                if !memory.difficulty.is_finite() {
                    return Err(StorageError::Difficulty(memory.difficulty));
                }
            }
            (phase, _, _) => return Err(StorageError::MissingHistory(phase)),
        }
        Ok(Self {
            phase: stored.phase,
            step: stored.step,
            memory: stored.memory,
            due: stored.due,
            last_review: stored.last_review,
            reps: stored.reps,
            lapses: stored.lapses,
            desired_retention: stored.desired_retention,
        })
    }
}

#[derive(Serialize, Deserialize)]
pub(crate) struct StoredReviewLog {
    #[serde(default = "first_version")]
    version: u32,
    rating: Rating,
    reviewed_at: i64,
    elapsed_days: Option<f64>,
    retrievability: Option<f64>,
    phase: Phase,
    scheduled_secs: i64,
    desired_retention: Retention,
    #[serde(default)]
    response: Option<Response>,
}

impl From<ReviewLog> for StoredReviewLog {
    fn from(log: ReviewLog) -> Self {
        Self {
            version: STORAGE_VERSION,
            rating: log.rating,
            reviewed_at: log.reviewed_at,
            elapsed_days: log.elapsed_days,
            retrievability: log.retrievability,
            phase: log.phase,
            scheduled_secs: log.scheduled_secs,
            desired_retention: log.desired_retention,
            response: log.response,
        }
    }
}

impl TryFrom<StoredReviewLog> for ReviewLog {
    type Error = StorageError;

    fn try_from(stored: StoredReviewLog) -> Result<Self, Self::Error> {
        check_version(stored.version)?;
        Ok(Self {
            rating: stored.rating,
            reviewed_at: stored.reviewed_at,
            elapsed_days: stored.elapsed_days,
            retrievability: stored.retrievability,
            phase: stored.phase,
            scheduled_secs: stored.scheduled_secs,
            desired_retention: stored.desired_retention,
            response: stored.response,
        })
    }
}
