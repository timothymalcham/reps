//! Per-item scheduling state and the review log.

use std::fmt;

use crate::grading::Response;
use crate::history;
use crate::model::MemoryState;

/// Seconds in a day.
pub const SECS_PER_DAY: i64 = 86_400;

/// A self-reported or inferred review outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "lowercase"))]
pub enum Rating {
    /// Retrieval failed.
    #[cfg_attr(feature = "serde", serde(alias = "Again"))]
    Again = 1,
    /// Recalled, with serious effort or help.
    #[cfg_attr(feature = "serde", serde(alias = "Hard"))]
    Hard = 2,
    /// Recalled.
    #[cfg_attr(feature = "serde", serde(alias = "Good"))]
    Good = 3,
    /// Recalled effortlessly.
    #[cfg_attr(feature = "serde", serde(alias = "Easy"))]
    Easy = 4,
}

impl Rating {
    /// Every rating, worst to best.
    pub const ALL: [Rating; 4] = [Rating::Again, Rating::Hard, Rating::Good, Rating::Easy];

    /// Whether the retrieval attempt succeeded.
    pub fn is_recall(self) -> bool {
        self != Rating::Again
    }

    /// Maps a pass/fail outcome (a quiz answer, a habit done or skipped) to
    /// `Good` or `Again`.
    pub fn from_recall(recalled: bool) -> Self {
        if recalled {
            Rating::Good
        } else {
            Rating::Again
        }
    }

    pub(crate) fn grade(self) -> f64 {
        self as u8 as f64
    }
}

/// A target probability of recall, strictly between 0 and 1.
///
/// A review falls due when predicted recall decays to this value. Higher
/// means more retained and more reviews; workload climbs steeply above about
/// 0.95.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(try_from = "f64", into = "f64")
)]
pub struct Retention(f64);

impl Retention {
    /// 90%, a reasonable starting point for ordinary factual learning.
    pub const DEFAULT: Retention = Retention(0.9);

    /// Accepts a probability strictly between 0 and 1.
    pub fn new(probability: f64) -> Result<Self, RetentionError> {
        if probability > 0.0 && probability < 1.0 {
            Ok(Self(probability))
        } else {
            Err(RetentionError(probability))
        }
    }

    /// The probability.
    pub fn get(self) -> f64 {
        self.0
    }
}

impl Default for Retention {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl TryFrom<f64> for Retention {
    type Error = RetentionError;

    fn try_from(probability: f64) -> Result<Self, Self::Error> {
        Self::new(probability)
    }
}

impl From<Retention> for f64 {
    fn from(retention: Retention) -> f64 {
        retention.0
    }
}

/// A retention target that is not strictly between 0 and 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RetentionError(pub f64);

impl fmt::Display for RetentionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "retention is {}, expected a value between 0 and 1 exclusive",
            self.0
        )
    }
}

impl std::error::Error for RetentionError {}

/// Where an item is in its life cycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "lowercase"))]
pub enum Phase {
    /// Never reviewed.
    #[cfg_attr(feature = "serde", serde(alias = "New"))]
    New,
    /// Being learned through short same-session steps.
    #[cfg_attr(feature = "serde", serde(alias = "Learning"))]
    Learning,
    /// Learned; reviewed at long, model-chosen intervals.
    #[cfg_attr(feature = "serde", serde(alias = "Review"))]
    Review,
    /// Forgotten in review and being relearned through short steps.
    #[cfg_attr(feature = "serde", serde(alias = "Relearning"))]
    Relearning,
}

/// Everything the engine needs to persist about one item for one learner.
///
/// A `Card` holds no content and no identity: store it next to your own
/// record (a flashcard, a concept, a habit). Timestamps are Unix seconds.
///
/// With the `serde` feature, a card is stored with a version number, and
/// loading refuses a version this build does not know or a card in a state
/// the scheduler never produces.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(
        try_from = "crate::storage::StoredCard",
        into = "crate::storage::StoredCard"
    )
)]
pub struct Card {
    /// Life-cycle phase.
    pub phase: Phase,
    /// Position in the learning or relearning steps.
    pub step: u32,
    /// Memory state, absent until the first review.
    pub memory: Option<MemoryState>,
    /// When the item should next be reviewed.
    pub due: i64,
    /// When the item was last reviewed.
    pub last_review: Option<i64>,
    /// Total reviews.
    pub reps: u32,
    /// Times the item was forgotten after having been learned.
    pub lapses: u32,
    /// Retention target for this item alone, overriding the scheduler's:
    /// higher for material that is costly to forget, lower for trivia.
    /// Changing it takes effect from the item's next review.
    pub desired_retention: Option<Retention>,
}

impl Card {
    /// A never-reviewed item, due immediately.
    pub fn new(now: i64) -> Self {
        Self {
            phase: Phase::New,
            step: 0,
            memory: None,
            due: now,
            last_review: None,
            reps: 0,
            lapses: 0,
            desired_retention: None,
        }
    }

    /// This item with its own retention target.
    pub fn with_retention(self, desired_retention: Retention) -> Self {
        Self {
            desired_retention: Some(desired_retention),
            ..self
        }
    }

    /// This item due at `due` instead: postponed, brought forward, or
    /// pinned to a date the learner chose. Nothing else changes. The next
    /// review still updates memory from the time that actually passed, so
    /// an item studied later than its schedule intended is treated as the
    /// overdue review it is.
    pub fn due_at(self, due: i64) -> Self {
        Self { due, ..self }
    }

    /// This item as if never reviewed, due at `now`: memory, phase and
    /// counts are cleared, and its own retention target, if any, is kept.
    ///
    /// Reviews logged before a reset no longer describe the item. Keep them
    /// for fitting and calibration if you like, but leave them out of
    /// [`Scheduler::replay`](crate::Scheduler::replay).
    pub fn reset(self, now: i64) -> Self {
        Self {
            desired_retention: self.desired_retention,
            ..Self::new(now)
        }
    }

    /// Whether the item is a leech: forgotten at a long-interval review at
    /// least `threshold` times. Leeches soak up study time without sticking,
    /// and usually need rewriting, splitting or a mnemonic rather than more
    /// reviews. Anki's default threshold is 8. A threshold of 0 turns the
    /// check off.
    ///
    /// To act once when an item becomes a leech rather than on every look,
    /// see [`Reviewed::leech_alert`](crate::Reviewed::leech_alert).
    pub fn is_leech(&self, threshold: u32) -> bool {
        threshold > 0 && self.lapses >= threshold
    }

    /// Whether the item is due at `now`.
    pub fn is_due(&self, now: i64) -> bool {
        self.due <= now
    }
}

/// A record of one review. Persist these: they are the raw data for fitting
/// model parameters, for measuring calibration, and for
/// [`Scheduler::replay`](crate::Scheduler::replay).
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(
        try_from = "crate::storage::StoredReviewLog",
        into = "crate::storage::StoredReviewLog"
    )
)]
pub struct ReviewLog {
    /// The rating given.
    pub rating: Rating,
    /// When the review happened.
    pub reviewed_at: i64,
    /// Days since the previous review, absent for a first review.
    pub elapsed_days: Option<f64>,
    /// The model's predicted recall probability just before this review,
    /// absent for a first review.
    pub retrievability: Option<f64>,
    /// Phase the item was in before this review.
    pub phase: Phase,
    /// Seconds from this review to the new due time.
    pub scheduled_secs: i64,
    /// The retention target the new due time was scheduled for. Recording it
    /// lets you compare outcomes across targets, including targets you
    /// assigned at random as an experiment.
    pub desired_retention: Retention,
    /// What the learner observably did, when the review was graded with
    /// [`Scheduler::review_response`](crate::Scheduler::review_response).
    pub response: Option<Response>,
}

impl ReviewLog {
    /// The `(predicted recall, recalled)` pair this review contributes to
    /// calibration measurement.
    ///
    /// `None` for a first review, which has no prediction, and for a review
    /// less than a day after the previous one: the forgetting curve is fit to
    /// recall across days, and same-session outcomes would swamp the scores.
    pub fn prediction(&self) -> Option<(f64, bool)> {
        history::is_scored(self.elapsed_days?)
            .then_some((self.retrievability?, self.rating.is_recall()))
    }
}
