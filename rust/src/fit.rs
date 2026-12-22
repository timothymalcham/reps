//! Fitting FSRS-6 parameters to one learner's review history.
//!
//! [`fit`] takes the learner's reviews grouped by item and returns an
//! [`Fsrs`] whose 21 parameters minimise the log loss of predicted recall on
//! those reviews, pulled towards [`Fsrs::DEFAULT_PARAMETERS`] so that a
//! learner with little data stays near the population model.
//!
//! ```
//! use reps::fit::{fit, Options, Outcome};
//! use reps::{Fsrs, Rating, Scheduler, Config};
//!
//! // One history per item: `ReviewLog`s, or `(Rating, reviewed_at)` pairs.
//! let histories = vec![
//!     vec![(Rating::Good, 0), (Rating::Good, 86_400), (Rating::Again, 600_000)],
//!     vec![(Rating::Hard, 3_600), (Rating::Good, 200_000)],
//! ];
//! let fitted = fit(&histories, &Options::default());
//!
//! // Three reviews count here, far fewer than `Options::min_reviews`.
//! assert_eq!(fitted.outcome, Outcome::TooFewReviews);
//! assert_eq!(fitted.model, Fsrs::default());
//!
//! // Schedule with the result, then `Scheduler::replay` existing items.
//! let scheduler = Scheduler::with_model(fitted.model, Config::default()).unwrap();
//! # let _ = scheduler;
//! ```
//!
//! # What is fitted
//!
//! Each item's reviews are sorted by time and replayed through the model. A
//! review *counts* when it comes a day or more after the item's previous
//! review: the model's predicted recall just before it is scored against
//! whether the learner recalled (any rating but `Again`). First reviews have
//! no prediction, and reviews within a day of the previous one are not
//! scored, but both still update the item's memory state, so their
//! parameters are fitted through the later reviews that depend on them.
//! These are the same reviews [`ReviewLog::prediction`] yields, so
//! [`Fit::loss`] is comparable with
//! [`calibration::log_loss`](crate::calibration::log_loss).
//!
//! The objective is
//!
//! ```text
//! sum of log loss over counted reviews
//!     + prior_weight * sum over parameters of ((p - default) / spread)^2
//! ```
//!
//! which is a maximum a posteriori estimate under an independent normal
//! prior on each parameter. The prior does not grow with the data, so its
//! pull fades as reviews accumulate. The result never scores worse on this
//! objective than the defaults do, and its parameters are always within the
//! bounds [`Fsrs::new`] enforces.
//!
//! With fewer than [`Options::min_reviews`] counted reviews nothing is
//! fitted: the result is [`Fsrs::default`] with [`Outcome::TooFewReviews`].
//!
//! Fitting is deterministic. Its cost is linear in the number of reviews:
//! about five passes for large histories, and a fixed minimum amount of work
//! (around 50,000 review evaluations) for small ones.
//!
//! # Differences from the Python reference optimizer
//!
//! The method follows the optimizer in the Python `fsrs` package (6.3.4):
//! the same counted reviews, the same loss, Adam with a cosine-annealed step
//! size of 0.04 over batches of 512 counted reviews, parameters clamped to
//! their bounds after every step, and the best parameters seen at the end of
//! any pass kept. The deliberate differences:
//!
//! - **A prior.** The reference fits without regularisation and so needs
//!   512 counted reviews. This crate adds the penalty above, with the
//!   per-parameter spreads published by the FSRS project's stand-alone
//!   optimizer (`fsrs-optimizer`), and so accepts fewer reviews.
//! - **Initial stabilities are fitted as logarithms**, with a spread of one
//!   natural-log unit. They range over five orders of magnitude, where a
//!   fixed additive step and a spread in days both fit poorly.
//! - **Exact elapsed time**, as everywhere in this crate; the reference
//!   truncates it to whole days. Which reviews count is unaffected.
//! - **Whole histories.** The reference uses only the first 64 reviews of
//!   each item.
//! - **Small histories get more passes** than the reference's five, so that
//!   at least about a hundred optimisation steps are taken.
//! - **Batches end at item boundaries**, so a batch can hold slightly more
//!   than 512 counted reviews.
//! - Gradients are computed with forward-mode automatic differentiation
//!   rather than a tensor library.
//!
//! [`ReviewLog::prediction`]: crate::ReviewLog::prediction

use std::ops::{Add, Div, Mul, Neg, Sub};

use crate::card::{Rating, ReviewLog, SECS_PER_DAY};
use crate::fsrs::{
    Fsrs, DIFFICULTY_MAX, DIFFICULTY_MIN, LOWER_BOUNDS, PARAMETER_COUNT, STABILITY_MIN,
    UPPER_BOUNDS,
};
use crate::model::{MemoryModel, MemoryState};

const N: usize = PARAMETER_COUNT;

/// Parameters fitted as logarithms: the four initial stabilities.
const LOG_FITTED: usize = 4;

/// Spread (standard deviation) of each parameter across learners, in the
/// space it is fitted in. Entries 4 onwards are `DEFAULT_PARAMS_STDDEV` from
/// the FSRS project's `fsrs-optimizer`.
const PRIOR_SPREAD: [f64; N] = [
    1.0, 1.0, 1.0, 1.0, 0.57, 0.28, 0.6, 0.12, 0.39, 0.18, 0.33, 0.3, 0.09, 0.16, 0.57, 0.25, 1.03,
    0.31, 0.32, 0.14, 0.27,
];

const BATCH_SIZE: usize = 512;
const EPOCHS: usize = 5;
const MIN_STEPS: usize = 100;
const LEARNING_RATE: f64 = 0.04;
const ADAM_BETA1: f64 = 0.9;
const ADAM_BETA2: f64 = 0.999;
const ADAM_EPSILON: f64 = 1e-8;
/// Predictions are clamped this far from 0 and 1 before taking logarithms,
/// as in [`calibration::log_loss`](crate::calibration::log_loss).
const PROBABILITY_MARGIN: f64 = 1e-9;
const SHUFFLE_SEED: u64 = 42;

/// One review of one item: what [`fit`] needs from a [`ReviewLog`].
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

/// Settings for [`fit`].
#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    /// Fewest counted reviews (those a day or more after the item's previous
    /// review) to fit from. Below this, [`fit`] returns the default model.
    pub min_reviews: usize,
    /// Strength of the pull towards [`Fsrs::DEFAULT_PARAMETERS`]. Zero fits
    /// the data alone; larger values need more data to move as far. Negative
    /// and NaN values are treated as zero.
    pub prior_weight: f64,
}

impl Options {
    /// The default [`min_reviews`](Self::min_reviews).
    pub const DEFAULT_MIN_REVIEWS: usize = 100;
}

impl Default for Options {
    fn default() -> Self {
        Self {
            min_reviews: Self::DEFAULT_MIN_REVIEWS,
            prior_weight: 1.0,
        }
    }
}

/// Whether [`fit`] fitted anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The parameters were fitted to the reviews.
    Fitted,
    /// There were fewer counted reviews than [`Options::min_reviews`], so
    /// the model is [`Fsrs::default`].
    TooFewReviews,
}

/// The result of [`fit`].
#[derive(Debug, Clone, PartialEq)]
pub struct Fit {
    /// The fitted model, or [`Fsrs::default`] if there were too few reviews.
    pub model: Fsrs,
    /// Whether the parameters were fitted.
    pub outcome: Outcome,
    /// Number of counted reviews: those a day or more after the item's
    /// previous review.
    pub reviews: usize,
    /// Mean log loss of [`Fsrs::default`] on the counted reviews. `None` if
    /// there are none.
    pub default_loss: Option<f64>,
    /// Mean log loss of [`model`](Self::model) on the counted reviews. This
    /// is measured on the data that was fitted, so it flatters the model;
    /// hold out reviews to estimate real predictive accuracy.
    pub loss: Option<f64>,
}

/// Fits FSRS-6 parameters to one learner's reviews.
///
/// `histories` yields one collection of reviews per item; each review is a
/// [`ReviewLog`], a `(Rating, reviewed_at)` pair, or an [`Observation`], by
/// value or by reference. Reviews within an item need not be in order. All
/// items must belong to the same learner, and items the learner has reviewed
/// only once, or only within single days, contribute nothing.
///
/// See the [module documentation](self) for what is minimised.
pub fn fit<H>(histories: impl IntoIterator<Item = H>, options: &Options) -> Fit
where
    H: IntoIterator,
    H::Item: Into<Observation>,
{
    let items: Vec<Item> = histories
        .into_iter()
        .map(Item::new)
        .filter(|item| item.counted > 0)
        .collect();
    let reviews: usize = items.iter().map(|item| item.counted).sum();
    let default_model = Fsrs::default();
    let default_loss = (reviews > 0).then(|| total_loss(&default_model, &items) / reviews as f64);

    if reviews == 0 || reviews < options.min_reviews {
        return Fit {
            model: default_model,
            outcome: Outcome::TooFewReviews,
            reviews,
            default_loss,
            loss: default_loss,
        };
    }

    let prior_weight = options.prior_weight.max(0.0);
    let model = optimise(&items, reviews, prior_weight).unwrap_or(default_model);
    let loss = Some(total_loss(&model, &items) / reviews as f64);
    Fit {
        model,
        outcome: Outcome::Fitted,
        reviews,
        default_loss,
        loss,
    }
}

/// One item's reviews in time order.
struct Item {
    /// Rating and days since the previous review (unused for the first).
    reviews: Vec<(Rating, f64)>,
    /// Reviews a day or more after the previous one.
    counted: usize,
}

impl Item {
    fn new<H>(history: H) -> Self
    where
        H: IntoIterator,
        H::Item: Into<Observation>,
    {
        let mut observations: Vec<Observation> = history.into_iter().map(Into::into).collect();
        // Stable, so simultaneous reviews keep the caller's order.
        observations.sort_by_key(|observation| observation.reviewed_at);
        let mut previous = None;
        let mut counted = 0;
        let reviews = observations
            .iter()
            .map(|observation| {
                let elapsed = previous.map_or(0.0, |previous: i64| {
                    observation.reviewed_at.saturating_sub(previous) as f64 / SECS_PER_DAY as f64
                });
                counted += usize::from(previous.is_some() && is_counted(elapsed));
                previous = Some(observation.reviewed_at);
                (observation.rating, elapsed)
            })
            .collect();
        Self { reviews, counted }
    }
}

/// Whether a review this long after the previous one is scored. Matches
/// [`ReviewLog::prediction`] and the model's own same-day threshold.
fn is_counted(elapsed_days: f64) -> bool {
    elapsed_days >= 1.0
}

/// Summed log loss of `model` over the counted reviews of `items`.
fn total_loss(model: &Fsrs, items: &[Item]) -> f64 {
    let mut loss = 0.0;
    for item in items {
        let mut state: Option<MemoryState> = None;
        for &(rating, elapsed) in &item.reviews {
            state = Some(match state {
                None => model.initial_state(rating),
                Some(state) => {
                    if is_counted(elapsed) {
                        let p = model
                            .retrievability(&state, elapsed)
                            .clamp(PROBABILITY_MARGIN, 1.0 - PROBABILITY_MARGIN);
                        loss -= if rating.is_recall() {
                            p.ln()
                        } else {
                            (1.0 - p).ln()
                        };
                    }
                    model.next_state(&state, elapsed, rating)
                }
            });
        }
    }
    loss
}

/// The parameters in the space they are fitted in.
type Theta = [f64; N];

fn to_theta(parameters: &[f64; N]) -> Theta {
    let mut theta = *parameters;
    for value in &mut theta[..LOG_FITTED] {
        *value = value.ln();
    }
    theta
}

fn to_parameters(theta: &Theta) -> [f64; N] {
    let mut parameters = *theta;
    for value in &mut parameters[..LOG_FITTED] {
        *value = value.exp();
    }
    // Rounding in `exp` must not leave a value just outside its bounds.
    for (i, value) in parameters.iter_mut().enumerate() {
        *value = value.clamp(LOWER_BOUNDS[i], UPPER_BOUNDS[i]);
    }
    parameters
}

/// `sum of ((theta - prior mean) / spread)^2`.
fn penalty(theta: &Theta, prior_mean: &Theta) -> f64 {
    (0..N)
        .map(|i| ((theta[i] - prior_mean[i]) / PRIOR_SPREAD[i]).powi(2))
        .sum()
}

/// Minimises the objective, or returns `None` if nothing beat the defaults.
fn optimise(items: &[Item], reviews: usize, prior_weight: f64) -> Option<Fsrs> {
    let prior_mean = to_theta(&Fsrs::DEFAULT_PARAMETERS);
    let lower = to_theta(&LOWER_BOUNDS);
    let upper = to_theta(&UPPER_BOUNDS);

    let batches_per_epoch = reviews.div_ceil(BATCH_SIZE);
    let epochs = EPOCHS.max(MIN_STEPS.div_ceil(batches_per_epoch));
    let total_steps = epochs * batches_per_epoch;

    let mut theta = prior_mean;
    let mut adam = Adam::default();
    let mut order: Vec<usize> = (0..items.len()).collect();
    let mut random = SplitMix64(SHUFFLE_SEED);
    let mut best: Option<Fsrs> = None;
    let mut best_objective = total_loss(&Fsrs::default(), items);

    for _ in 0..epochs {
        random.shuffle(&mut order);
        let mut next = 0;
        while next < order.len() {
            let model = DualModel::new(&to_parameters(&theta));
            let mut gradient = [0.0; N];
            let mut batch_reviews = 0;
            while next < order.len() && batch_reviews < BATCH_SIZE {
                let item = &items[order[next]];
                model.add_loss_gradient(item, &mut gradient);
                batch_reviews += item.counted;
                next += 1;
            }
            // The data gradient is with respect to the parameters; the
            // log-fitted ones need the chain rule.
            let parameters = to_parameters(&theta);
            let batch_share = batch_reviews as f64 / reviews as f64;
            for i in 0..N {
                if i < LOG_FITTED {
                    gradient[i] *= parameters[i];
                }
                gradient[i] += prior_weight * batch_share * 2.0 * (theta[i] - prior_mean[i])
                    / PRIOR_SPREAD[i].powi(2);
            }
            if gradient.iter().any(|g| !g.is_finite()) {
                return best;
            }
            let progress = (adam.steps as f64 / total_steps as f64).min(1.0);
            let learning_rate =
                LEARNING_RATE * 0.5 * (1.0 + (std::f64::consts::PI * progress).cos());
            adam.step(&mut theta, &gradient, learning_rate);
            for i in 0..N {
                theta[i] = theta[i].clamp(lower[i], upper[i]);
            }
        }

        let Ok(candidate) = Fsrs::new(to_parameters(&theta)) else {
            return best;
        };
        let objective = total_loss(&candidate, items) + prior_weight * penalty(&theta, &prior_mean);
        if objective < best_objective {
            best_objective = objective;
            best = Some(candidate);
        }
    }
    best
}

#[derive(Default)]
struct Adam {
    mean: [f64; N],
    variance: [f64; N],
    steps: usize,
}

impl Adam {
    fn step(&mut self, theta: &mut Theta, gradient: &[f64; N], learning_rate: f64) {
        self.steps += 1;
        let steps = self.steps as f64;
        for i in 0..N {
            self.mean[i] = ADAM_BETA1 * self.mean[i] + (1.0 - ADAM_BETA1) * gradient[i];
            self.variance[i] =
                ADAM_BETA2 * self.variance[i] + (1.0 - ADAM_BETA2) * gradient[i] * gradient[i];
            let mean = self.mean[i] / (1.0 - ADAM_BETA1.powf(steps));
            let variance = self.variance[i] / (1.0 - ADAM_BETA2.powf(steps));
            theta[i] -= learning_rate * mean / (variance.sqrt() + ADAM_EPSILON);
        }
    }
}

/// A small deterministic generator for shuffling; statistical quality is
/// irrelevant here.
struct SplitMix64(u64);

impl SplitMix64 {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn shuffle(&mut self, values: &mut [usize]) {
        for i in (1..values.len()).rev() {
            let j = (self.next() % (i as u64 + 1)) as usize;
            values.swap(i, j);
        }
    }
}

/// A value together with its partial derivatives with respect to the 21
/// parameters (forward-mode automatic differentiation).
#[derive(Clone, Copy)]
struct Dual {
    value: f64,
    partials: [f64; N],
}

impl Dual {
    fn constant(value: f64) -> Self {
        Self {
            value,
            partials: [0.0; N],
        }
    }

    fn parameter(value: f64, index: usize) -> Self {
        let mut partials = [0.0; N];
        partials[index] = 1.0;
        Self { value, partials }
    }

    /// `f(self)`, given `f`'s value and derivative at `self.value`.
    fn chain(self, value: f64, derivative: f64) -> Self {
        Self {
            value,
            partials: self.partials.map(|partial| partial * derivative),
        }
    }

    fn exp(self) -> Self {
        let value = self.value.exp();
        self.chain(value, value)
    }

    fn ln(self) -> Self {
        self.chain(self.value.ln(), 1.0 / self.value)
    }

    /// `self^exponent`, for a positive `self`.
    fn pow(self, exponent: Dual) -> Self {
        (exponent * self.ln()).exp()
    }

    /// Like `f64::clamp`: no derivative where the bound is active.
    fn clamp(self, min: f64, max: f64) -> Self {
        if self.value < min {
            Self::constant(min)
        } else if self.value > max {
            Self::constant(max)
        } else {
            self
        }
    }

    fn at_least(self, min: f64) -> Self {
        self.clamp(min, f64::INFINITY)
    }

    fn min(self, other: Dual) -> Self {
        if other.value < self.value {
            other
        } else {
            self
        }
    }

    fn zip(self, other: Dual, value: f64, f: impl Fn(f64, f64) -> f64) -> Self {
        let mut partials = self.partials;
        for (partial, other) in partials.iter_mut().zip(other.partials) {
            *partial = f(*partial, other);
        }
        Self { value, partials }
    }
}

impl Add for Dual {
    type Output = Dual;
    fn add(self, other: Dual) -> Dual {
        self.zip(other, self.value + other.value, |a, b| a + b)
    }
}

impl Sub for Dual {
    type Output = Dual;
    fn sub(self, other: Dual) -> Dual {
        self.zip(other, self.value - other.value, |a, b| a - b)
    }
}

// The product rule mixes operators.
#[allow(clippy::suspicious_arithmetic_impl)]
impl Mul for Dual {
    type Output = Dual;
    fn mul(self, other: Dual) -> Dual {
        self.zip(other, self.value * other.value, |a, b| {
            a * other.value + b * self.value
        })
    }
}

// The quotient rule mixes operators.
#[allow(clippy::suspicious_arithmetic_impl)]
impl Div for Dual {
    type Output = Dual;
    fn div(self, other: Dual) -> Dual {
        let value = self.value / other.value;
        self.zip(other, value, |a, b| (a - b * value) / other.value)
    }
}

impl Neg for Dual {
    type Output = Dual;
    fn neg(self) -> Dual {
        self.chain(-self.value, -1.0)
    }
}

impl Add<f64> for Dual {
    type Output = Dual;
    fn add(self, other: f64) -> Dual {
        self.chain(self.value + other, 1.0)
    }
}

impl Sub<f64> for Dual {
    type Output = Dual;
    fn sub(self, other: f64) -> Dual {
        self + -other
    }
}

impl Mul<f64> for Dual {
    type Output = Dual;
    fn mul(self, other: f64) -> Dual {
        self.chain(self.value * other, other)
    }
}

/// The FSRS-6 formulas of [`Fsrs`], carrying derivatives. The two must stay
/// identical; `values_match_the_model` checks that they are.
struct DualModel {
    w: [Dual; N],
    curve_factor: Dual,
}

impl DualModel {
    fn new(parameters: &[f64; N]) -> Self {
        let mut w = [Dual::constant(0.0); N];
        for (i, w) in w.iter_mut().enumerate() {
            *w = Dual::parameter(parameters[i], i);
        }
        let decay = w[20];
        // 0.9^(-1 / decay) - 1
        let curve_factor = (Dual::constant(-0.9f64.ln()) / decay).exp() - 1.0;
        Self { w, curve_factor }
    }

    fn retrievability(&self, stability: Dual, elapsed_days: f64) -> Dual {
        (self.curve_factor * elapsed_days / stability + 1.0).pow(-self.w[20])
    }

    fn initial_difficulty(&self, rating: Rating) -> Dual {
        let steps_above_again = rating.grade() - Rating::Again.grade();
        self.w[4] - (self.w[5] * steps_above_again).exp() + 1.0
    }

    fn initial_state(&self, rating: Rating) -> (Dual, Dual) {
        let stability = self.w[rating as usize - 1].at_least(STABILITY_MIN);
        let difficulty = self
            .initial_difficulty(rating)
            .clamp(DIFFICULTY_MIN, DIFFICULTY_MAX);
        (stability, difficulty)
    }

    fn next_difficulty(&self, difficulty: Dual, rating: Rating) -> Dual {
        let delta = self.w[6] * -(rating.grade() - Rating::Good.grade());
        let headroom = (-difficulty + DIFFICULTY_MAX) * (1.0 / (DIFFICULTY_MAX - DIFFICULTY_MIN));
        let damped = difficulty + delta * headroom;
        let reverted =
            self.w[7] * self.initial_difficulty(Rating::Easy) + (-self.w[7] + 1.0) * damped;
        reverted.clamp(DIFFICULTY_MIN, DIFFICULTY_MAX)
    }

    fn same_day_stability(&self, stability: Dual, rating: Rating) -> Dual {
        let steps_above_good = rating.grade() - Rating::Good.grade();
        let mut change =
            (self.w[17] * (self.w[18] + steps_above_good)).exp() * stability.pow(-self.w[19]);
        if rating.is_recall() {
            change = change.at_least(1.0);
        }
        stability * change
    }

    fn recall_stability(
        &self,
        stability: Dual,
        difficulty: Dual,
        retrievability: Dual,
        rating: Rating,
    ) -> Dual {
        let gain = self.w[8].exp()
            * (-difficulty + (DIFFICULTY_MAX + 1.0))
            * stability.pow(-self.w[9])
            * (((-retrievability + 1.0) * self.w[10]).exp() - 1.0);
        let gain = match rating {
            Rating::Hard => gain * self.w[15],
            Rating::Easy => gain * self.w[16],
            Rating::Again | Rating::Good => gain,
        };
        stability * (gain + 1.0)
    }

    fn forget_stability(&self, stability: Dual, difficulty: Dual, retrievability: Dual) -> Dual {
        let long_term = self.w[11]
            * difficulty.pow(-self.w[12])
            * ((stability + 1.0).pow(self.w[13]) - 1.0)
            * ((-retrievability + 1.0) * self.w[14]).exp();
        let same_day = stability / (self.w[17] * self.w[18]).exp();
        long_term.min(same_day)
    }

    /// Replays `item`, returning its summed log loss and adding that loss's
    /// gradient with respect to the parameters to `gradient`.
    fn add_loss_gradient(&self, item: &Item, gradient: &mut [f64; N]) -> f64 {
        let mut loss = 0.0;
        let mut state: Option<(Dual, Dual)> = None;
        for &(rating, elapsed) in &item.reviews {
            state = Some(match state {
                None => self.initial_state(rating),
                Some((stability, difficulty)) => {
                    let next = if is_counted(elapsed) {
                        let retrievability = self.retrievability(stability, elapsed);
                        let p = retrievability.value;
                        let clamped = p.clamp(PROBABILITY_MARGIN, 1.0 - PROBABILITY_MARGIN);
                        let (review_loss, slope) = if rating.is_recall() {
                            (-clamped.ln(), -1.0 / clamped)
                        } else {
                            (-(1.0 - clamped).ln(), 1.0 / (1.0 - clamped))
                        };
                        loss += review_loss;
                        // No slope where the clamp is active.
                        if p == clamped {
                            for (total, partial) in gradient.iter_mut().zip(retrievability.partials)
                            {
                                *total += slope * partial;
                            }
                        }
                        if rating.is_recall() {
                            self.recall_stability(stability, difficulty, retrievability, rating)
                        } else {
                            self.forget_stability(stability, difficulty, retrievability)
                        }
                    } else {
                        self.same_day_stability(stability, rating)
                    };
                    (
                        next.at_least(STABILITY_MIN),
                        self.next_difficulty(difficulty, rating),
                    )
                }
            });
        }
        loss
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Histories covering every rating, same-day reviews and long gaps.
    fn items() -> Vec<Item> {
        let mut random = SplitMix64(7);
        (0..40)
            .map(|_| {
                let mut at = 0;
                let history: Vec<(Rating, i64)> = (0..12)
                    .map(|_| {
                        let rating = Rating::ALL[(random.next() % 4) as usize];
                        at += match random.next() % 4 {
                            0 => 600,
                            1 => SECS_PER_DAY,
                            2 => 5 * SECS_PER_DAY + 1234,
                            _ => 40 * SECS_PER_DAY,
                        };
                        (rating, at)
                    })
                    .collect();
                Item::new(history)
            })
            .collect()
    }

    /// Parameter sets away from the bounds, where the loss is smooth.
    fn parameter_sets() -> [[f64; N]; 2] {
        let mut defaults = Fsrs::DEFAULT_PARAMETERS;
        // The default sits on its lower bound.
        defaults[7] = 0.01;
        [
            defaults,
            [
                0.5, 1.0, 4.0, 12.0, 5.5, 0.6, 2.0, 0.05, 1.5, 0.2, 1.0, 1.8, 0.1, 0.3, 1.2, 0.5,
                2.5, 0.4, 0.2, 0.1, 0.3,
            ],
        ]
    }

    #[test]
    fn values_match_the_model() {
        for parameters in parameter_sets() {
            let model = Fsrs::new(parameters).unwrap();
            let dual = DualModel::new(&parameters);
            for item in items() {
                let expected = total_loss(&model, std::slice::from_ref(&item));
                let actual = dual.add_loss_gradient(&item, &mut [0.0; N]);
                assert!(
                    (actual - expected).abs() <= 1e-12 * expected.abs().max(1.0),
                    "{actual} != {expected}"
                );
            }
        }
    }

    #[test]
    fn gradient_matches_finite_differences() {
        let items = items();
        for parameters in parameter_sets() {
            let dual = DualModel::new(&parameters);
            let mut gradient = [0.0; N];
            for item in &items {
                dual.add_loss_gradient(item, &mut gradient);
            }
            for i in 0..N {
                let h = 1e-6;
                let loss_at = |delta: f64| {
                    let mut shifted = parameters;
                    shifted[i] += delta;
                    total_loss(&Fsrs::new(shifted).unwrap(), &items)
                };
                let numeric = (loss_at(h) - loss_at(-h)) / (2.0 * h);
                assert!(
                    (gradient[i] - numeric).abs() <= 1e-4 * numeric.abs().max(1.0),
                    "parameter {i}: {} != {numeric}",
                    gradient[i]
                );
            }
        }
    }

    #[test]
    fn reviews_are_sorted_and_counted_from_a_day_apart() {
        let item = Item::new([
            (Rating::Good, 3 * SECS_PER_DAY),
            (Rating::Again, 0),
            (Rating::Hard, 600),
            (Rating::Easy, SECS_PER_DAY + 599),
            (Rating::Good, SECS_PER_DAY + 600),
        ]);
        let ratings: Vec<Rating> = item.reviews.iter().map(|&(rating, _)| rating).collect();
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
        // The first review, and those 600 s, just under a day and 1 s after
        // the previous one, do not count; the one two days later does.
        assert_eq!(item.counted, 1);
        assert_eq!(
            Item::new([(Rating::Good, 0), (Rating::Good, SECS_PER_DAY)]).counted,
            1
        );
    }
}
