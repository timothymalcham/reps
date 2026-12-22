//! Review histories: the one place that knows how a list of reviews becomes
//! an ordered sequence with elapsed times, and which of them are scored.
//!
//! Replaying, fitting and calibration all read histories through here, so
//! they agree on ordering, on elapsed time, and on what counts.

use crate::card::{Rating, ReviewLog, SECS_PER_DAY};
use crate::model::{MemoryModel, MemoryState};

/// One review of one item: its rating and when it happened. A [`ReviewLog`]
/// or a `(Rating, reviewed_at)` pair converts into one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Observation {
    /// The rating given.
    pub rating: Rating,
    /// When the review happened, in Unix seconds.
    pub reviewed_at: i64,
}

impl From<(Rating, i64)> for Observation {
    fn from((rating, reviewed_at): (Rating, i64)) -> Self {
        Self {
            rating,
            reviewed_at,
        }
    }
}

impl From<&(Rating, i64)> for Observation {
    fn from(pair: &(Rating, i64)) -> Self {
        Self::from(*pair)
    }
}

impl From<&ReviewLog> for Observation {
    fn from(log: &ReviewLog) -> Self {
        Self {
            rating: log.rating,
            reviewed_at: log.reviewed_at,
        }
    }
}

impl From<ReviewLog> for Observation {
    fn from(log: ReviewLog) -> Self {
        Self::from(&log)
    }
}

impl From<&Observation> for Observation {
    fn from(observation: &Observation) -> Self {
        *observation
    }
}

/// Days from one review to the next. A clock that ran backwards counts as no
/// time having passed.
pub(crate) fn elapsed_days(previous: i64, now: i64) -> f64 {
    now.saturating_sub(previous).max(0) as f64 / SECS_PER_DAY as f64
}

/// Whether a review this long after the previous one is scored against the
/// model's prediction. The forgetting curve is fit to recall across days;
/// same-session outcomes would swamp the scores.
pub(crate) fn is_scored(elapsed_days: f64) -> bool {
    elapsed_days >= 1.0
}

/// One review placed in its item's history.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Review {
    pub rating: Rating,
    pub reviewed_at: i64,
    /// Days since the item's previous review; `None` for its first.
    pub elapsed_days: Option<f64>,
}

impl Review {
    pub(crate) fn is_scored(&self) -> bool {
        self.elapsed_days.is_some_and(is_scored)
    }
}

/// One item's reviews, oldest first.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Timeline {
    reviews: Vec<Review>,
    scored: usize,
}

impl Timeline {
    /// Orders `history` by time. Simultaneous reviews keep the given order.
    pub(crate) fn new<H>(history: H) -> Self
    where
        H: IntoIterator,
        H::Item: Into<Observation>,
    {
        let mut observations: Vec<Observation> = history.into_iter().map(Into::into).collect();
        observations.sort_by_key(|observation| observation.reviewed_at);
        let mut previous = None;
        let reviews: Vec<Review> = observations
            .into_iter()
            .map(
                |Observation {
                     rating,
                     reviewed_at,
                 }| {
                    let elapsed_days = previous.map(|previous| elapsed_days(previous, reviewed_at));
                    previous = Some(reviewed_at);
                    Review {
                        rating,
                        reviewed_at,
                        elapsed_days,
                    }
                },
            )
            .collect();
        let scored = reviews.iter().filter(|review| review.is_scored()).count();
        Self { reviews, scored }
    }

    pub(crate) fn reviews(&self) -> &[Review] {
        &self.reviews
    }

    /// Number of scored reviews.
    #[cfg_attr(not(any(test, feature = "fit")), allow(dead_code))]
    pub(crate) fn scored(&self) -> usize {
        self.scored
    }

    /// Walks the history through `model`, calling `on_scored` with the
    /// predicted recall and the outcome of every scored review.
    pub(crate) fn score<M: MemoryModel>(&self, model: &M, mut on_scored: impl FnMut(f64, bool)) {
        let mut state: Option<MemoryState> = None;
        for review in &self.reviews {
            state = Some(match (state, review.elapsed_days) {
                (Some(state), Some(elapsed)) => {
                    if review.is_scored() {
                        on_scored(
                            model.retrievability(&state, elapsed),
                            review.rating.is_recall(),
                        );
                    }
                    model.next_state(&state, elapsed, review.rating)
                }
                _ => model.initial_state(review.rating),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reviews_are_sorted_and_scored_from_a_day_apart() {
        let timeline = Timeline::new([
            (Rating::Good, 3 * SECS_PER_DAY),
            (Rating::Again, 0),
            (Rating::Hard, 600),
            (Rating::Easy, SECS_PER_DAY + 599),
            (Rating::Good, SECS_PER_DAY + 600),
        ]);
        let ratings: Vec<Rating> = timeline
            .reviews()
            .iter()
            .map(|review| review.rating)
            .collect();
        assert_eq!(
            ratings,
            [
                Rating::Again,
                Rating::Hard,
                Rating::Easy,
                Rating::Good,
                Rating::Good
            ]
        );
        assert_eq!(timeline.reviews()[0].elapsed_days, None);
        assert_eq!(
            timeline.reviews()[1].elapsed_days,
            Some(600.0 / SECS_PER_DAY as f64)
        );
        // The first review, and those 600 s, just under a day and 1 s after
        // the previous one, are not scored; the one two days later is.
        assert_eq!(timeline.scored(), 1);
        assert_eq!(
            Timeline::new([(Rating::Good, 0), (Rating::Good, SECS_PER_DAY)]).scored(),
            1
        );
        assert_eq!(Timeline::new(Vec::<Observation>::new()).scored(), 0);
    }
}
