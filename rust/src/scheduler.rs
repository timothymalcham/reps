//! Scheduling policy: turns memory-model predictions into due times.

use std::cmp::Ordering;
use std::fmt;

use crate::card::{Card, Phase, Rating, Retention, ReviewLog, SECS_PER_DAY};
use crate::day::DayBoundary;
use crate::fsrs::Fsrs;
use crate::fuzz;
use crate::grading::{GradingPolicy, Response};
use crate::history::{elapsed_days, Observation, Timeline};
use crate::model::{MemoryModel, MemoryState};

/// Scheduling policy settings.
///
/// Long intervals are whole days and never shorter than one, the granularity
/// the model is fit to. They run from the moment of the review, or from the
/// start of the learner's day if [`day_boundary`](Self::day_boundary) is set.
/// For a very weak memory or a very high target this means predicted recall
/// at the due time can fall below the target: with no
/// learning steps, a new item rated `Again` is due a day later at about 77%
/// against a 90% target. Learning and relearning steps exist to strengthen
/// such items within the session first.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Config {
    /// Recall probability at which a review falls due, for items without a
    /// target of their own.
    pub desired_retention: Retention,
    /// Seconds between same-session reviews of a new item. Empty to send new
    /// items straight to long intervals.
    pub learning_steps: Vec<i64>,
    /// Seconds between same-session reviews of a forgotten item.
    pub relearning_steps: Vec<i64>,
    /// Longest interval the scheduler will set, in days.
    pub maximum_interval_days: u32,
    /// When the learner's day starts. With one set, long intervals fall due
    /// at the start of a day instead of at the time of day of the review.
    #[cfg_attr(feature = "serde", serde(default))]
    pub day_boundary: Option<DayBoundary>,
    /// Move long intervals of three days or more by a small, deterministic
    /// amount, so items reviewed together do not all fall due on the same
    /// day. The spread is about a day at first and 5% for long intervals.
    #[cfg_attr(feature = "serde", serde(default))]
    pub fuzz_intervals: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            desired_retention: Retention::DEFAULT,
            learning_steps: vec![60, 600],
            relearning_steps: vec![600],
            maximum_interval_days: 36_500,
            day_boundary: None,
            fuzz_intervals: false,
        }
    }
}

/// A [`Config`] value the scheduler cannot work with.
#[derive(Debug, Clone, PartialEq)]
pub enum ConfigError {
    /// A learning or relearning step is not positive.
    Step(i64),
    /// `maximum_interval_days` is zero.
    MaximumInterval,
    /// The rollover hour is not 0 to 23, or the UTC offset is a day or more.
    DayBoundary(DayBoundary),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Step(v) => write!(f, "step is {v} seconds, expected a positive duration"),
            Self::MaximumInterval => f.write_str("maximum interval must be at least 1 day"),
            Self::DayBoundary(boundary) => write!(
                f,
                "day boundary has rollover hour {} and UTC offset {} seconds, expected an hour \
                 from 0 to 23 and an offset of less than a day",
                boundary.rollover_hour, boundary.utc_offset_secs
            ),
        }
    }
}

impl std::error::Error for ConfigError {}

/// The result of one review.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reviewed {
    /// The item's new state. Persist it in place of the old one.
    pub card: Card,
    /// A record of the review. Append it to the item's history.
    pub log: ReviewLog,
}

impl Reviewed {
    /// Whether this review is the moment to tell the learner the item is a
    /// leech: it was forgotten at a long-interval review, and that brought
    /// its lapses to `threshold`, or to a further half-threshold beyond it
    /// (rounded up). With a threshold of 8 that is the 8th lapse, then the
    /// 12th, the 16th and so on, so a leech the learner chose to keep is
    /// raised again, but not at every failure. A threshold of 0 turns the
    /// check off.
    pub fn leech_alert(&self, threshold: u32) -> bool {
        let lapsed = self.log.phase == Phase::Review && !self.log.rating.is_recall();
        if !lapsed || !self.card.is_leech(threshold) {
            return false;
        }
        (self.card.lapses - threshold) % threshold.div_ceil(2) == 0
    }
}

/// The outcome of each possible rating, for showing next intervals on answer
/// buttons before the learner chooses.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Preview {
    /// Outcome of [`Rating::Again`].
    pub again: Reviewed,
    /// Outcome of [`Rating::Hard`].
    pub hard: Reviewed,
    /// Outcome of [`Rating::Good`].
    pub good: Reviewed,
    /// Outcome of [`Rating::Easy`].
    pub easy: Reviewed,
}

impl Preview {
    /// The outcome for `rating`.
    pub fn get(&self, rating: Rating) -> &Reviewed {
        match rating {
            Rating::Again => &self.again,
            Rating::Hard => &self.hard,
            Rating::Good => &self.good,
            Rating::Easy => &self.easy,
        }
    }
}

/// How [`Scheduler::due_queue`] orders long-interval reviews.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum QueueOrder {
    /// Items closest to being forgotten first. After a long absence this
    /// spends limited study time where recall is most at risk.
    #[default]
    LowestRetrievability,
    /// Items that have been due longest first.
    DueTime,
}

/// Where a due item sorts in the study queue; variants are in queue order.
pub(crate) enum QueuePosition {
    /// In a learning or relearning step, which is time-sensitive.
    Step { due: i64 },
    /// A long-interval review; lower `key` is studied sooner.
    Review { key: f64 },
    /// Never reviewed.
    New,
}

impl QueuePosition {
    fn group(&self) -> u8 {
        match self {
            Self::Step { .. } => 0,
            Self::Review { .. } => 1,
            Self::New => 2,
        }
    }

    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Step { due: a }, Self::Step { due: b }) => a.cmp(b),
            (Self::Review { key: a }, Self::Review { key: b }) => a.total_cmp(b),
            _ => self.group().cmp(&other.group()),
        }
    }
}

/// The spaced repetition engine.
///
/// A scheduler is immutable and holds no per-item state, so one instance can
/// serve every item and every thread. All timestamps are Unix seconds.
#[derive(Debug, Clone, PartialEq)]
pub struct Scheduler<M = Fsrs> {
    model: M,
    config: Config,
}

impl Default for Scheduler<Fsrs> {
    fn default() -> Self {
        Self {
            model: Fsrs::default(),
            config: Config::default(),
        }
    }
}

impl Scheduler<Fsrs> {
    /// A scheduler using FSRS-6 with population parameters.
    pub fn new(config: Config) -> Result<Self, ConfigError> {
        Self::with_model(Fsrs::default(), config)
    }
}

impl<M: MemoryModel> Scheduler<M> {
    /// A scheduler using a custom or personalised memory model.
    pub fn with_model(model: M, config: Config) -> Result<Self, ConfigError> {
        let mut steps = config.learning_steps.iter().chain(&config.relearning_steps);
        if let Some(&step) = steps.find(|&&s| s <= 0) {
            return Err(ConfigError::Step(step));
        }
        if config.maximum_interval_days == 0 {
            return Err(ConfigError::MaximumInterval);
        }
        if let Some(boundary) = config.day_boundary.filter(|boundary| !boundary.is_valid()) {
            return Err(ConfigError::DayBoundary(boundary));
        }
        Ok(Self { model, config })
    }

    /// The scheduling policy in use.
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// The memory model in use.
    pub fn model(&self) -> &M {
        &self.model
    }

    /// Predicted probability that the learner can recall the item at `at`,
    /// or `None` for an item that has never been reviewed.
    ///
    /// `at` may be in the future: ask about an exam date to find the items
    /// that will have slipped by then, and raise their targets.
    pub fn retrievability(&self, card: &Card, at: i64) -> Option<f64> {
        let memory = card.memory?;
        let elapsed = elapsed_days(card.last_review?, at);
        Some(self.model.retrievability(&memory, elapsed))
    }

    /// Records a review at `now` and schedules the next one for when recall
    /// is predicted to decay to the item's retention target, or to the
    /// configured one if the item has none.
    ///
    /// The update uses the time that actually passed, so early and overdue
    /// reviews are handled correctly. A `now` earlier than the last review
    /// (clock skew) is treated as no time having passed.
    pub fn review(&self, card: &Card, rating: Rating, now: i64) -> Reviewed {
        let elapsed = card.last_review.map(|last| elapsed_days(last, now));
        let (memory, retrievability) = match (card.memory, elapsed) {
            (Some(memory), Some(elapsed)) => (
                self.model.next_state(&memory, elapsed, rating),
                Some(self.model.retrievability(&memory, elapsed)),
            ),
            _ => (self.model.initial_state(rating), None),
        };
        let desired_retention = card
            .desired_retention
            .unwrap_or(self.config.desired_retention);

        let steps = match card.phase {
            Phase::New | Phase::Learning => Some((Phase::Learning, &self.config.learning_steps)),
            Phase::Relearning => Some((Phase::Relearning, &self.config.relearning_steps)),
            Phase::Review => None,
        };
        let in_step = match steps {
            Some((phase, steps)) => {
                next_step(steps, card.step, rating).map(|(step, secs)| (phase, step, secs))
            }
            // A lapse starts relearning, if there are relearning steps.
            None if !rating.is_recall() => self
                .config
                .relearning_steps
                .first()
                .map(|&secs| (Phase::Relearning, 0, secs)),
            None => None,
        };
        let (phase, step, scheduled_secs) = in_step.unwrap_or_else(|| {
            let secs = self.long_interval(&memory, desired_retention, card, rating as u64, now);
            (Phase::Review, 0, secs)
        });

        let lapsed = card.phase == Phase::Review && !rating.is_recall();
        Reviewed {
            card: Card {
                phase,
                step,
                memory: Some(memory),
                due: now.saturating_add(scheduled_secs),
                last_review: Some(now),
                reps: card.reps.saturating_add(1),
                lapses: card.lapses.saturating_add(u32::from(lapsed)),
                desired_retention: card.desired_retention,
            },
            log: ReviewLog {
                rating,
                reviewed_at: now,
                elapsed_days: elapsed,
                retrievability,
                phase: card.phase,
                scheduled_secs,
                desired_retention,
                response: None,
            },
        }
    }

    /// Like [`review`](Self::review), graded from what the learner observably
    /// did. The response is kept in the log, so correctness, hints and
    /// response time stay available for analysis and for richer models.
    pub fn review_response(
        &self,
        card: &Card,
        response: &Response,
        policy: &GradingPolicy,
        now: i64,
    ) -> Reviewed {
        let mut reviewed = self.review(card, policy.grade(response), now);
        reviewed.log.response = Some(*response);
        reviewed
    }

    /// The outcome of each rating, without committing to any.
    pub fn preview(&self, card: &Card, now: i64) -> Preview {
        Preview {
            again: self.review(card, Rating::Again, now),
            hard: self.review(card, Rating::Hard, now),
            good: self.review(card, Rating::Good, now),
            easy: self.review(card, Rating::Easy, now),
        }
    }

    /// Rebuilds an item's state by applying its review history to `card` as
    /// it was before those reviews: normally a [`Card::new`], carrying the
    /// item's retention target if it has one, or the rebuilt item reverts to
    /// the configured target.
    ///
    /// Use this after changing model parameters or policy, so existing items
    /// pick up the new schedule. `history` holds [`ReviewLog`]s or
    /// `(Rating, reviewed_at)` pairs in any order; only each review's rating
    /// and time are used, and intervals are recomputed under the current
    /// policy. To refresh predictions as well, see
    /// [`calibration::predictions`](crate::calibration::predictions).
    pub fn replay<H>(&self, card: Card, history: H) -> Card
    where
        H: IntoIterator,
        H::Item: Into<Observation>,
    {
        Timeline::new(history)
            .reviews()
            .iter()
            .fold(card, |card, review| {
                self.review(&card, review.rating, review.reviewed_at).card
            })
    }

    /// Seconds from `at` until an item with this memory is next due: the
    /// model's interval in whole days, fuzzed and aligned to the learner's
    /// day as configured. `card` and `salt` only choose the fuzz.
    fn long_interval(
        &self,
        memory: &MemoryState,
        target: Retention,
        card: &Card,
        salt: u64,
        at: i64,
    ) -> i64 {
        let days = self.model.interval(memory, target.get()).round();
        // `as` saturates, and NaN becomes 0, which the clamp lifts to 1.
        let maximum = i64::from(self.config.maximum_interval_days);
        let days = (days as i64).clamp(1, maximum);
        let days = match self.config.fuzz_intervals {
            true => fuzz::apply(days, maximum, card, salt, at),
            false => days,
        };
        let secs = days * SECS_PER_DAY;
        match self.config.day_boundary {
            // Count the days from the start of the learner's day.
            Some(boundary) => boundary
                .start_of_day(at)
                .saturating_add(secs)
                .saturating_sub(at),
            None => secs,
        }
    }

    /// Recomputes when a long-interval item is due, from its memory and
    /// last review, under the current policy. Use it on existing items
    /// after changing the retention target, the model's parameters, the
    /// maximum interval or the day boundary; without it a change only
    /// takes effect as each item is next reviewed.
    ///
    /// The item's memory is untouched. The new due time may already have
    /// passed: after raising the target, items that have decayed below it
    /// are due now. Items that are new or in learning or relearning steps
    /// are returned unchanged.
    ///
    /// With interval fuzz on, the item is fuzzed afresh, so its due time
    /// can move by a few days even if nothing else changed. Calling this
    /// again gives the same result.
    pub fn reschedule(&self, card: &Card) -> Card {
        let (Phase::Review, Some(memory), Some(last_review)) =
            (card.phase, card.memory, card.last_review)
        else {
            return *card;
        };
        let target = card
            .desired_retention
            .unwrap_or(self.config.desired_retention);
        // Fuzz from the review time, not the due time being replaced, so
        // that rescheduling twice changes nothing.
        let as_reviewed = Card {
            due: last_review,
            ..*card
        };
        let secs = self.long_interval(&memory, target, &as_reviewed, fuzz::RESCHEDULE, last_review);
        Card {
            due: last_review.saturating_add(secs),
            ..*card
        }
    }

    /// The due items among `items`, in the order they should be studied.
    ///
    /// Items in learning or relearning steps come first, by due time, because
    /// their short steps are time-sensitive. Long-interval reviews follow in
    /// the given `order`, then never-reviewed items in their original order.
    /// To cap how much is studied in a day, use
    /// [`session`](Self::session) instead.
    pub fn due_queue<'a, T>(
        &self,
        items: impl IntoIterator<Item = (T, &'a Card)>,
        now: i64,
        order: QueueOrder,
    ) -> Vec<T> {
        let due = self.sorted_due(items, now, order);
        due.into_iter().map(|(_, item)| item).collect()
    }

    /// The due items with their queue positions, in queue order.
    pub(crate) fn sorted_due<'a, T>(
        &self,
        items: impl IntoIterator<Item = (T, &'a Card)>,
        now: i64,
        order: QueueOrder,
    ) -> Vec<(QueuePosition, T)> {
        let mut due: Vec<(QueuePosition, T)> = items
            .into_iter()
            .filter(|(_, card)| card.is_due(now))
            .map(|(item, card)| {
                let position = match card.phase {
                    Phase::Learning | Phase::Relearning => QueuePosition::Step { due: card.due },
                    Phase::Review => QueuePosition::Review {
                        key: match order {
                            QueueOrder::LowestRetrievability => {
                                self.retrievability(card, now).unwrap_or(0.0)
                            }
                            QueueOrder::DueTime => card.due as f64,
                        },
                    },
                    Phase::New => QueuePosition::New,
                };
                (position, item)
            })
            .collect();
        // Stable, so ties keep the caller's order.
        due.sort_by(|a, b| a.0.cmp(&b.0));
        due
    }
}

/// The next `(step, delay in seconds)` within `steps`, or `None` when the
/// item graduates to long intervals.
fn next_step(steps: &[i64], step: u32, rating: Rating) -> Option<(u32, i64)> {
    let index = step as usize;
    // `index` can exceed the steps if the item was scheduled under a longer
    // step list than the current one.
    if steps.is_empty() || (index >= steps.len() && rating.is_recall()) {
        return None;
    }
    match rating {
        Rating::Again => Some((0, steps[0])),
        Rating::Hard => Some((
            step,
            match (index, steps) {
                (0, [only]) => (*only as f64 * 1.5).round() as i64,
                // Halved before adding, so huge steps cannot overflow.
                (0, [first, second, ..]) => first / 2 + second / 2 + (first % 2 + second % 2) / 2,
                _ => steps[index],
            },
        )),
        Rating::Good => steps.get(index + 1).map(|&secs| (step + 1, secs)),
        Rating::Easy => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::MemoryState;

    const DAY: i64 = SECS_PER_DAY;

    fn graduated(scheduler: &Scheduler) -> Card {
        let card = scheduler.review(&Card::new(0), Rating::Easy, 0).card;
        assert_eq!(card.phase, Phase::Review);
        card
    }

    fn retention(probability: f64) -> Retention {
        Retention::new(probability).unwrap()
    }

    #[test]
    fn new_item_walks_the_learning_steps() {
        let s = Scheduler::default();
        let a = s.review(&Card::new(0), Rating::Good, 0).card;
        assert_eq!((a.phase, a.step, a.due), (Phase::Learning, 1, 600));
        let b = s.review(&a, Rating::Good, 600).card;
        assert_eq!(b.phase, Phase::Review);
        assert!(b.due - 600 >= DAY && (b.due - 600) % DAY == 0);
    }

    #[test]
    fn again_restarts_steps_and_hard_repeats_the_step() {
        let s = Scheduler::default();
        let a = s.review(&Card::new(0), Rating::Good, 0).card;
        let again = s.review(&a, Rating::Again, 600);
        assert_eq!((again.card.step, again.log.scheduled_secs), (0, 60));
        let hard_first = s.review(&Card::new(0), Rating::Hard, 0);
        assert_eq!(
            (hard_first.card.step, hard_first.log.scheduled_secs),
            (0, 330)
        );
        let hard_last = s.review(&a, Rating::Hard, 600);
        assert_eq!(
            (hard_last.card.step, hard_last.log.scheduled_secs),
            (1, 600)
        );
    }

    #[test]
    fn single_step_hard_waits_one_and_a_half_steps() {
        let s = Scheduler::new(Config {
            learning_steps: vec![100],
            ..Config::default()
        })
        .unwrap();
        assert_eq!(
            s.review(&Card::new(0), Rating::Hard, 0).log.scheduled_secs,
            150
        );
    }

    #[test]
    fn hard_on_the_first_step_averages_without_overflow() {
        let hard = |steps: Vec<i64>| {
            let s = Scheduler::new(Config {
                learning_steps: steps,
                ..Config::default()
            })
            .unwrap();
            s.review(&Card::new(0), Rating::Hard, 0)
        };
        assert_eq!(hard(vec![3, 5]).log.scheduled_secs, 4);
        assert_eq!(hard(vec![3, 4]).log.scheduled_secs, 3);
        assert_eq!(hard(vec![61, 601]).log.scheduled_secs, 331);
        let huge = hard(vec![i64::MAX, i64::MAX]);
        assert_eq!(
            (huge.log.scheduled_secs, huge.card.due),
            (i64::MAX, i64::MAX)
        );
    }

    #[test]
    fn no_steps_goes_straight_to_long_intervals_even_on_failure() {
        let config = Config {
            learning_steps: vec![],
            relearning_steps: vec![],
            ..Config::default()
        };
        let s = Scheduler::new(config).unwrap();
        for rating in Rating::ALL {
            let first = s.review(&Card::new(0), rating, 0).card;
            assert_eq!(first.phase, Phase::Review);
            let lapse = s.review(&first, Rating::Again, first.due).card;
            assert_eq!((lapse.phase, lapse.lapses), (Phase::Review, 1));
        }
    }

    #[test]
    fn a_lapse_enters_relearning_and_is_counted_once() {
        let s = Scheduler::default();
        let card = graduated(&s);
        let lapse = s.review(&card, Rating::Again, card.due).card;
        assert_eq!(
            (lapse.phase, lapse.lapses, lapse.due - card.due),
            (Phase::Relearning, 1, 600)
        );
        let again = s.review(&lapse, Rating::Again, lapse.due).card;
        assert_eq!(again.lapses, 1);
        let back = s.review(&again, Rating::Good, again.due).card;
        assert_eq!(back.phase, Phase::Review);
        assert!(back.memory.unwrap().stability < card.memory.unwrap().stability);
    }

    #[test]
    fn an_item_with_its_own_target_is_scheduled_for_it() {
        let s = Scheduler::default();
        let card = graduated(&s);
        let secs = |target| {
            let reviewed = s.review(
                &card.with_retention(retention(target)),
                Rating::Good,
                card.due,
            );
            assert_eq!(reviewed.log.desired_retention, retention(target));
            assert_eq!(reviewed.card.desired_retention, Some(retention(target)));
            reviewed.log.scheduled_secs
        };
        let default = s.review(&card, Rating::Good, card.due).log;
        assert_eq!(default.desired_retention, Retention::DEFAULT);
        assert!(secs(0.97) < default.scheduled_secs && default.scheduled_secs < secs(0.8));
    }

    #[test]
    fn preview_and_replay_honour_an_items_own_target() {
        let s = Scheduler::default();
        let new = Card::new(0).with_retention(retention(0.97));
        let mut card = new;
        let mut logs = Vec::new();
        for (rating, days) in [(Rating::Easy, 0), (Rating::Good, 3), (Rating::Hard, 9)] {
            let now = days * DAY;
            let preview = s.preview(&card, now);
            let reviewed = s.review(&card, rating, now);
            assert_eq!(*preview.get(rating), reviewed);
            card = reviewed.card;
            logs.push(reviewed.log);
        }
        assert_eq!(s.replay(new, &logs), card);
        assert_ne!(s.replay(Card::new(0), &logs).due, card.due);

        // History order does not matter, and plain pairs work as well as logs.
        let reversed: Vec<(Rating, i64)> = logs
            .iter()
            .rev()
            .map(|log| (log.rating, log.reviewed_at))
            .collect();
        assert_eq!(s.replay(new, reversed), card);
    }

    #[test]
    fn rescoring_a_history_reproduces_the_logged_predictions() {
        let s = Scheduler::default();
        let mut card = Card::new(0);
        let mut logs = Vec::new();
        for (rating, at) in [
            (Rating::Good, 0),
            (Rating::Good, 600),
            (Rating::Hard, 4 * DAY),
            (Rating::Again, 30 * DAY),
            (Rating::Good, 30 * DAY + 600),
            (Rating::Easy, 33 * DAY),
        ] {
            let reviewed = s.review(&card, rating, at);
            card = reviewed.card;
            logs.push(reviewed.log);
        }
        let logged: Vec<(f64, bool)> = logs.iter().filter_map(|log| log.prediction()).collect();
        assert_eq!(logged.len(), 3);
        assert_eq!(crate::calibration::predictions(s.model(), &logs), logged);

        // A different model predicts differently for the same history.
        let mut parameters = Fsrs::DEFAULT_PARAMETERS;
        parameters[20] = 0.5;
        let other = Fsrs::new(parameters).unwrap();
        assert_ne!(crate::calibration::predictions(&other, &logs), logged);
    }

    #[test]
    fn rejects_targets_outside_zero_to_one() {
        for bad in [0.0, 1.0, -0.5, 1.5, f64::NAN, f64::INFINITY] {
            assert!(Retention::new(bad).is_err(), "{bad}");
        }
        assert_eq!(Retention::new(0.85).unwrap().get(), 0.85);
    }

    #[test]
    fn overdue_success_earns_a_longer_interval_than_on_time() {
        let s = Scheduler::default();
        let card = graduated(&s);
        let on_time = s.review(&card, Rating::Good, card.due).log.scheduled_secs;
        let late = s
            .review(&card, Rating::Good, card.due + 60 * DAY)
            .log
            .scheduled_secs;
        assert!(late > on_time);
    }

    #[test]
    fn retrievability_decays_and_hits_the_target_at_the_due_time() {
        let s = Scheduler::default();
        assert_eq!(s.retrievability(&Card::new(0), 10), None);
        let card = graduated(&s);
        let at_due = s.retrievability(&card, card.due).unwrap();
        // Intervals are whole days, so the target is met to within rounding.
        assert!((at_due - 0.9).abs() < 0.01, "{at_due}");
        assert!(s.retrievability(&card, card.due + 30 * DAY).unwrap() < at_due);
    }

    #[test]
    fn interval_is_capped_and_clock_skew_is_tolerated() {
        let s = Scheduler::new(Config {
            maximum_interval_days: 5,
            ..Config::default()
        })
        .unwrap();
        let card = s.review(&Card::new(0), Rating::Easy, 0).card;
        assert_eq!(card.due, 5 * DAY);
        let skewed = s.review(&card, Rating::Good, -1_000);
        assert_eq!(skewed.log.elapsed_days, Some(0.0));
        assert_eq!(s.review(&card, Rating::Good, i64::MAX).card.due, i64::MAX);
    }

    #[test]
    fn review_response_grades_and_keeps_the_response() {
        let s = Scheduler::default();
        let policy = GradingPolicy {
            fast_secs: Some(2.0),
            slow_secs: None,
        };
        let response = Response {
            correct: true,
            hints_used: 1,
            response_secs: Some(1.0),
        };
        let reviewed = s.review_response(&Card::new(0), &response, &policy, 0);
        assert_eq!(
            (reviewed.log.rating, reviewed.log.response),
            (Rating::Hard, Some(response))
        );
        assert_eq!(reviewed.card, s.review(&Card::new(0), Rating::Hard, 0).card);
        assert_eq!(s.review(&Card::new(0), Rating::Hard, 0).log.response, None);
    }

    #[test]
    fn only_reviews_a_day_or_more_apart_count_towards_calibration() {
        let s = Scheduler::default();
        let first = s.review(&Card::new(0), Rating::Good, 0);
        assert_eq!(first.log.prediction(), None);
        let same_session = s.review(&first.card, Rating::Again, 600);
        assert_eq!(same_session.log.prediction(), None);
        let later = s.review(&first.card, Rating::Again, 3 * DAY).log;
        assert_eq!(
            later.prediction(),
            Some((later.retrievability.unwrap(), false))
        );
    }

    #[test]
    fn queue_puts_steps_first_then_reviews_then_new() {
        let s = Scheduler::default();
        // Due longest ago, but strong enough to still be likely recalled.
        let first = s.review(&Card::new(0), Rating::Easy, 0).card;
        let strong = s.review(&first, Rating::Easy, first.due).card;
        let now = strong.due + 30 * DAY;
        // Due more recently, but weak and now far overdue for its strength.
        let weak = s.review(&Card::new(0), Rating::Easy, now - 28 * DAY).card;
        assert!(strong.due < weak.due);
        assert!(s.retrievability(&strong, now) > s.retrievability(&weak, now));

        let fresh = Card::new(0);
        let learning = s.review(&Card::new(0), Rating::Good, now - 700).card;
        let not_due = s.review(&Card::new(0), Rating::Easy, now - DAY).card;
        let items = [
            ("new", &fresh),
            ("strong", &strong),
            ("not due", &not_due),
            ("weak", &weak),
            ("learning", &learning),
        ];
        assert_eq!(
            s.due_queue(items, now, QueueOrder::LowestRetrievability),
            ["learning", "weak", "strong", "new"]
        );
        assert_eq!(
            s.due_queue(items, now, QueueOrder::DueTime),
            ["learning", "strong", "weak", "new"]
        );
    }

    /// A second, trivial memory model: stability starts at one day, doubles
    /// on recall and resets on a lapse. The interval is the stability, or a
    /// fixed value when one is given.
    struct Doubling {
        interval: Option<f64>,
    }

    impl MemoryModel for Doubling {
        fn retrievability(&self, state: &MemoryState, elapsed_days: f64) -> f64 {
            0.5f64.powf(elapsed_days / state.stability)
        }
        fn initial_state(&self, _: Rating) -> MemoryState {
            MemoryState {
                stability: 1.0,
                difficulty: 5.0,
            }
        }
        fn next_state(&self, state: &MemoryState, _: f64, rating: Rating) -> MemoryState {
            let stability = if rating.is_recall() {
                state.stability * 2.0
            } else {
                1.0
            };
            MemoryState {
                stability,
                ..*state
            }
        }
        fn interval(&self, state: &MemoryState, _: f64) -> f64 {
            self.interval.unwrap_or(state.stability)
        }
    }

    #[test]
    fn scheduling_policy_works_with_any_memory_model() {
        let s = Scheduler::with_model(Doubling { interval: None }, Config::default()).unwrap();
        let learning = s.review(&Card::new(0), Rating::Good, 0).card;
        assert_eq!((learning.phase, learning.due), (Phase::Learning, 600));
        let review = s.review(&learning, Rating::Good, 600).card;
        assert_eq!((review.phase, review.due - 600), (Phase::Review, 2 * DAY));
        assert_eq!(s.retrievability(&review, 600 + 2 * DAY), Some(0.5));
        let longer = s.review(&review, Rating::Good, review.due).card;
        assert_eq!(longer.due - review.due, 4 * DAY);
        let lapse = s.review(&longer, Rating::Again, longer.due).card;
        assert_eq!(
            (lapse.phase, lapse.lapses, lapse.due - longer.due),
            (Phase::Relearning, 1, 600)
        );
        let relearned = s.review(&lapse, Rating::Good, lapse.due).card;
        assert_eq!(
            (relearned.phase, relearned.due - lapse.due),
            (Phase::Review, 2 * DAY)
        );
    }

    #[test]
    fn an_unusable_interval_from_the_model_is_bounded() {
        let config = Config {
            maximum_interval_days: 100,
            ..Config::default()
        };
        let scheduled_days = |interval: f64| {
            let s = Scheduler::with_model(
                Doubling {
                    interval: Some(interval),
                },
                config.clone(),
            );
            s.unwrap()
                .review(&Card::new(0), Rating::Easy, 0)
                .log
                .scheduled_secs
                / DAY
        };
        assert_eq!(scheduled_days(f64::NAN), 1);
        assert_eq!(scheduled_days(-5.0), 1);
        assert_eq!(scheduled_days(0.2), 1);
        assert_eq!(scheduled_days(f64::INFINITY), 100);
        assert_eq!(scheduled_days(41.6), 42);
    }

    /// UTC-5 with days starting at 4am local, which is 9am UTC.
    const NEW_YORK_4AM: DayBoundary = DayBoundary {
        utc_offset_secs: -18_000,
        rollover_hour: 4,
    };
    const HOUR: i64 = 3_600;

    fn with_boundary() -> Scheduler {
        let config = Config {
            day_boundary: Some(NEW_YORK_4AM),
            ..Config::default()
        };
        Scheduler::new(config).unwrap()
    }

    #[test]
    fn with_a_day_boundary_long_intervals_fall_due_at_the_start_of_a_day() {
        let (plain, aligned) = (Scheduler::default(), with_boundary());
        let day_start = 20 * DAY + 9 * HOUR;
        // Reviewed at 9pm local, 17 hours into the learner's day.
        let now = day_start + 17 * HOUR;
        for rating in [Rating::Hard, Rating::Good, Rating::Easy] {
            let card = graduated(&plain);
            let exact = plain.review(&card, rating, now);
            let reviewed = aligned.review(&card, rating, now);
            let days = exact.log.scheduled_secs / DAY;
            assert_eq!(reviewed.card.due, day_start + days * DAY);
            assert_eq!(reviewed.log.scheduled_secs, days * DAY - 17 * HOUR);
            assert_eq!(reviewed.card.memory, exact.card.memory);
        }
    }

    #[test]
    fn a_review_before_the_rollover_belongs_to_the_previous_day() {
        let aligned = with_boundary();
        let day_start = 20 * DAY + 9 * HOUR;
        let config = Config {
            learning_steps: vec![],
            day_boundary: Some(NEW_YORK_4AM),
            ..Config::default()
        };
        let no_steps = Scheduler::new(config).unwrap();
        // 3:30am local with a one-day interval: due at 4am, 30 minutes later.
        let late_night = no_steps.review(&Card::new(0), Rating::Again, day_start - 1_800);
        assert_eq!(
            (late_night.card.phase, late_night.card.due),
            (Phase::Review, day_start)
        );
        // Exactly at the rollover, the same interval lasts the whole day.
        let at_rollover = no_steps.review(&Card::new(0), Rating::Again, day_start);
        assert_eq!(at_rollover.card.due, day_start + DAY);
        // Learning steps are short and stay exact.
        let step = aligned.review(&Card::new(0), Rating::Good, day_start - 60);
        assert_eq!(
            (step.card.phase, step.log.scheduled_secs),
            (Phase::Learning, 600)
        );
    }

    #[test]
    fn a_day_boundary_never_schedules_in_the_past_or_later_than_the_exact_interval() {
        let (plain, aligned) = (Scheduler::default(), with_boundary());
        let card = graduated(&plain);
        for seconds_into_week in (0..7 * DAY).step_by(1_237) {
            let now = card.due + seconds_into_week;
            let exact = plain.review(&card, Rating::Good, now).log.scheduled_secs;
            let secs = aligned.review(&card, Rating::Good, now).log.scheduled_secs;
            assert!(
                secs > exact - DAY && secs <= exact,
                "{now}: {secs} vs {exact}"
            );
            assert!(secs > 0);
        }
        let end_of_time = aligned.review(&card, Rating::Good, i64::MAX);
        assert_eq!(end_of_time.card.due, i64::MAX);
    }

    fn fuzzing(config: Config) -> Scheduler {
        Scheduler::new(Config {
            fuzz_intervals: true,
            ..config
        })
        .unwrap()
    }

    #[test]
    fn fuzz_spreads_items_reviewed_together_around_the_exact_interval() {
        let (plain, fuzzed) = (Scheduler::default(), fuzzing(Config::default()));
        let mut days_seen = std::collections::BTreeMap::new();
        let mut exact_days = 0;
        for created in 0..400 {
            // Items first reviewed a few seconds apart in one session.
            let card = plain
                .review(&Card::new(0), Rating::Easy, 1_000 + 7 * created)
                .card;
            let now = card.due;
            let exact = plain.review(&card, Rating::Good, now);
            let reviewed = fuzzed.review(&card, Rating::Good, now);
            assert_eq!(reviewed.card.memory, exact.card.memory);
            exact_days = exact.log.scheduled_secs / DAY;
            assert_eq!(reviewed.log.scheduled_secs % DAY, 0);
            *days_seen
                .entry(reviewed.log.scheduled_secs / DAY)
                .or_insert(0) += 1;
        }
        let (shortest, longest) = fuzz::range(exact_days, 36_500);
        assert!(shortest < exact_days && exact_days < longest);
        assert_eq!(*days_seen.keys().next().unwrap(), shortest);
        assert_eq!(*days_seen.keys().last().unwrap(), longest);
        // Roughly even: no day takes more than twice its share.
        let share = 400 / days_seen.len();
        assert!(
            days_seen.values().all(|&count| count < 2 * share),
            "{days_seen:?}"
        );
    }

    #[test]
    fn fuzz_leaves_steps_and_short_intervals_alone() {
        let (plain, fuzzed) = (Scheduler::default(), fuzzing(Config::default()));
        let mut card = Card::new(0);
        for (rating, now) in [
            (Rating::Good, 0),
            (Rating::Good, 600),
            (Rating::Again, 3 * DAY),
        ] {
            let exact = plain.review(&card, rating, now);
            assert!(exact.log.scheduled_secs < 3 * DAY);
            assert_eq!(fuzzed.review(&card, rating, now), exact);
            card = exact.card;
        }
    }

    #[test]
    fn fuzzed_previews_match_the_review_whenever_it_happens() {
        let fuzzed = fuzzing(Config::default());
        let card = graduated(&fuzzed);
        let preview = fuzzed.preview(&card, card.due);
        for rating in Rating::ALL {
            // The learner answers a while after the buttons were drawn.
            let later = fuzzed.review(&card, rating, card.due + 45);
            let shown = preview.get(rating).log.scheduled_secs;
            assert_eq!(later.log.scheduled_secs, shown, "{rating:?}");
        }
    }

    #[test]
    fn fuzz_never_exceeds_the_maximum_interval_and_keeps_to_the_day_boundary() {
        let config = Config {
            maximum_interval_days: 10,
            day_boundary: Some(NEW_YORK_4AM),
            ..Config::default()
        };
        let fuzzed = fuzzing(config);
        let day_start = 20 * DAY + 9 * HOUR;
        let mut card = graduated(&fuzzed);
        for visit in 0..40 {
            let now = card.due.max(day_start) + visit * 977;
            card = fuzzed.review(&card, Rating::Easy, now).card;
            assert!(card.due - now <= 10 * DAY);
            assert_eq!((card.due - day_start).rem_euclid(DAY), 0);
        }
    }

    #[test]
    fn rescheduling_under_an_unchanged_policy_changes_nothing() {
        let boundary = Config {
            day_boundary: Some(NEW_YORK_4AM),
            ..Config::default()
        };
        for config in [Config::default(), boundary] {
            let s = Scheduler::new(config).unwrap();
            let mut card = Card::new(0);
            for (rating, at) in [
                (Rating::Good, 5),
                (Rating::Good, 700),
                (Rating::Hard, 4 * DAY + 999),
                (Rating::Again, 30 * DAY),
                (Rating::Good, 30 * DAY + 600),
                (Rating::Easy, 33 * DAY),
            ] {
                card = s.review(&card, rating, at).card;
                assert_eq!(s.reschedule(&card), card, "{rating:?} at {at}");
            }
        }
    }

    #[test]
    fn rescheduling_applies_a_changed_policy_from_the_last_review() {
        let old = Scheduler::default();
        let card = old.review(&graduated(&old), Rating::Good, 9 * DAY).card;
        let interval = |s: &Scheduler| (s.reschedule(&card).due - 9 * DAY) / DAY;
        let with = |config: Config| Scheduler::new(config).unwrap();

        let stricter = with(Config {
            desired_retention: retention(0.97),
            ..Config::default()
        });
        let laxer = with(Config {
            desired_retention: retention(0.8),
            ..Config::default()
        });
        let capped = with(Config {
            maximum_interval_days: 5,
            ..Config::default()
        });
        assert!(interval(&stricter) < interval(&old) && interval(&old) < interval(&laxer));
        assert_eq!(interval(&capped), 5);
        // What a review under the new policy would have set.
        let reviewed_strictly = stricter
            .review(&graduated(&old), Rating::Good, 9 * DAY)
            .card;
        assert_eq!(stricter.reschedule(&card), reviewed_strictly);

        // Memory, counts and the item's own target are untouched.
        let own = card.with_retention(retention(0.8));
        let rescheduled = stricter.reschedule(&own);
        assert_eq!(
            rescheduled,
            Card {
                due: rescheduled.due,
                ..own
            }
        );
        assert_eq!((rescheduled.due - 9 * DAY) / DAY, interval(&laxer));
    }

    #[test]
    fn rescheduling_leaves_new_and_step_items_alone_and_is_stable_under_fuzz() {
        let fuzzed = fuzzing(Config::default());
        let new = Card::new(77);
        let learning = fuzzed.review(&new, Rating::Good, 100).card;
        assert_eq!(fuzzed.reschedule(&new), new);
        assert_eq!(fuzzed.reschedule(&learning), learning);

        let card = fuzzed
            .review(&graduated(&fuzzed), Rating::Good, 9 * DAY)
            .card;
        let once = fuzzed.reschedule(&card);
        assert_eq!(fuzzed.reschedule(&once), once);
        let exact = (Scheduler::default().reschedule(&card).due - 9 * DAY) / DAY;
        let (shortest, longest) = fuzz::range(exact, 36_500);
        assert!((shortest..=longest).contains(&((once.due - 9 * DAY) / DAY)));
    }

    #[test]
    fn a_moved_due_date_changes_only_when_the_item_is_due() {
        let s = Scheduler::default();
        let card = graduated(&s);
        let postponed = card.due_at(card.due + 20 * DAY);
        assert_eq!(
            postponed,
            Card {
                due: card.due + 20 * DAY,
                ..card
            }
        );
        assert!(!postponed.is_due(card.due) && postponed.is_due(card.due + 20 * DAY));
        // The late review is scored on the time that really passed.
        let late = s.review(&postponed, Rating::Good, postponed.due);
        let same_moment = s.review(&card, Rating::Good, postponed.due);
        assert_eq!(late.card.memory, same_moment.card.memory);
        assert_eq!(late.log.elapsed_days, same_moment.log.elapsed_days);
    }

    #[test]
    fn a_reset_item_is_new_again_but_keeps_its_own_target() {
        let s = Scheduler::default();
        let studied = s.review(&graduated(&s), Rating::Again, 9 * DAY).card;
        assert_eq!(studied.reset(50 * DAY), Card::new(50 * DAY));
        let own = studied.with_retention(retention(0.95));
        let reset = own.reset(50 * DAY);
        assert_eq!(reset, Card::new(50 * DAY).with_retention(retention(0.95)));
        // It then schedules exactly as a new item would.
        assert_eq!(
            s.review(&reset, Rating::Good, 51 * DAY).card,
            s.review(
                &Card::new(0).with_retention(retention(0.95)),
                Rating::Good,
                51 * DAY
            )
            .card
        );
    }

    /// Forgets a graduated item `times` times, relearning it in between,
    /// and returns every review along the way.
    fn forget_repeatedly(times: u32) -> Vec<Reviewed> {
        let s = Scheduler::default();
        let mut card = graduated(&s);
        let mut reviews = Vec::new();
        for _ in 0..times {
            for rating in [Rating::Again, Rating::Good] {
                let reviewed = s.review(&card, rating, card.due);
                card = reviewed.card;
                reviews.push(reviewed);
            }
        }
        reviews
    }

    #[test]
    fn an_item_becomes_a_leech_at_the_threshold_and_stays_one() {
        let reviews = forget_repeatedly(6);
        let leech_from = reviews.iter().position(|r| r.card.is_leech(4)).unwrap();
        assert_eq!(reviews[leech_from].card.lapses, 4);
        assert!(reviews[leech_from..].iter().all(|r| r.card.is_leech(4)));
        assert!(!reviews[leech_from - 1].card.is_leech(4));
        // Zero turns the check off, even for an item never forgotten.
        assert!(reviews
            .iter()
            .all(|r| !r.card.is_leech(0) && !r.leech_alert(0)));
    }

    #[test]
    fn the_alert_fires_at_the_threshold_then_every_half_threshold() {
        let alerts = |threshold| -> Vec<u32> {
            let reviews = forget_repeatedly(13);
            let alerting = reviews.iter().filter(|r| r.leech_alert(threshold));
            alerting.map(|r| r.card.lapses).collect()
        };
        assert_eq!(alerts(8), [8, 12]);
        assert_eq!(alerts(4), [4, 6, 8, 10, 12]);
        // Half of an odd threshold rounds up; half of 1 is 1.
        assert_eq!(alerts(5), [5, 8, 11]);
        assert_eq!(alerts(1), (1..=13).collect::<Vec<_>>());
    }

    #[test]
    fn only_a_lapse_raises_the_alert() {
        let s = Scheduler::default();
        let reviews = forget_repeatedly(4);
        let lapse = reviews[6];
        assert!(lapse.leech_alert(4));
        // The relearning review that follows has the same lapse count.
        let relearned = reviews[7];
        assert_eq!(relearned.card.lapses, 4);
        assert!(relearned.card.is_leech(4) && !relearned.leech_alert(4));
        // Failing a relearning step is not another lapse.
        let failed_step = s.review(&lapse.card, Rating::Again, lapse.card.due);
        assert_eq!(failed_step.card.lapses, 4);
        assert!(!failed_step.leech_alert(4));
        // A reset clears the count.
        assert!(!relearned.card.reset(0).is_leech(4));
    }

    #[test]
    fn rejects_invalid_config() {
        let bad = |c: Config| Scheduler::new(c).unwrap_err();
        assert_eq!(
            bad(Config {
                relearning_steps: vec![0],
                ..Config::default()
            }),
            ConfigError::Step(0)
        );
        assert_eq!(
            bad(Config {
                maximum_interval_days: 0,
                ..Config::default()
            }),
            ConfigError::MaximumInterval
        );
        let midnight_at_25 = DayBoundary {
            utc_offset_secs: 0,
            rollover_hour: 25,
        };
        assert_eq!(
            bad(Config {
                day_boundary: Some(midnight_at_25),
                ..Config::default()
            }),
            ConfigError::DayBoundary(midnight_at_25)
        );
    }
}
