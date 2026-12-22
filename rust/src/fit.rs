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
//! // Three reviews are scored here, far fewer than `Options::min_reviews`.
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
//! review is *scored* when it comes a day or more after the item's previous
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
//! sum of log loss over scored reviews
//!     + prior_weight * sum over parameters of ((p - default) / spread)^2
//! ```
//!
//! which is a maximum a posteriori estimate under an independent normal
//! prior on each parameter. The prior does not grow with the data, so its
//! pull fades as reviews accumulate. The result never scores worse on this
//! objective than the defaults do, and its parameters are always within the
//! bounds [`Fsrs::new`] enforces.
//!
//! With fewer than [`Options::min_reviews`] scored reviews nothing is
//! fitted: the result is [`Fsrs::default`] with [`Outcome::TooFewReviews`].
//!
//! Fitting is deterministic. Its cost is linear in the number of reviews:
//! about five passes for large histories, and a fixed minimum amount of work
//! (around 50,000 review evaluations) for small ones.
//!
//! # Differences from the Python reference optimizer
//!
//! The method follows the optimizer in the Python `fsrs` package (6.3.4):
//! the same scored reviews, the same loss, Adam with a cosine-annealed step
//! size of 0.04 over batches of 512 scored reviews, parameters clamped to
//! their bounds after every step, and the best parameters seen at the end of
//! any pass kept. The deliberate differences:
//!
//! - **A prior.** The reference fits without regularisation and so needs
//!   512 scored reviews. This crate adds the penalty above, with the
//!   per-parameter spreads published by the FSRS project's stand-alone
//!   optimizer (`fsrs-optimizer`), and so accepts fewer reviews.
//! - **Initial stabilities are fitted as logarithms**, with a spread of one
//!   natural-log unit. They range over five orders of magnitude, where a
//!   fixed additive step and a spread in days both fit poorly.
//! - **Exact elapsed time**, as everywhere in this crate; the reference
//!   truncates it to whole days. Which reviews are scored is unaffected.
//! - **Whole histories.** The reference uses only the first 64 reviews of
//!   each item.
//! - **Small histories get more passes** than the reference's five, so that
//!   at least about a hundred optimisation steps are taken.
//! - **Batches end at item boundaries**, so a batch can hold slightly more
//!   than 512 scored reviews.
//! - Gradients are computed with forward-mode automatic differentiation
//!   rather than a tensor library.
//!
//! [`ReviewLog::prediction`]: crate::ReviewLog::prediction

use std::ops::{Add, Div, Mul, Neg, Sub};

use crate::calibration::{review_loss, PROBABILITY_MARGIN};
use crate::fsrs::{
    Formulas, Fsrs, Scalar, State, LOWER_BOUNDS, PARAMETER_COUNT, PRIOR_SPREAD, UPPER_BOUNDS,
};
pub use crate::history::Observation;
use crate::history::Timeline;
use crate::model::MemoryModel;

const N: usize = PARAMETER_COUNT;

/// Parameters fitted as logarithms: the four initial stabilities.
const LOG_FITTED: usize = 4;

const BATCH_SIZE: usize = 512;
const EPOCHS: usize = 5;
const MIN_STEPS: usize = 100;
const LEARNING_RATE: f64 = 0.04;
const ADAM_BETA1: f64 = 0.9;
const ADAM_BETA2: f64 = 0.999;
const ADAM_EPSILON: f64 = 1e-8;
const SHUFFLE_SEED: u64 = 42;

/// Settings for [`fit`].
#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    /// Fewest scored reviews (those a day or more after the item's previous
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
    /// There were fewer scored reviews than [`Options::min_reviews`], so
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
    /// Number of scored reviews: those a day or more after the item's
    /// previous review.
    pub reviews: usize,
    /// Mean log loss of [`Fsrs::default`] on the scored reviews. `None` if
    /// there are none.
    pub default_loss: Option<f64>,
    /// Mean log loss of [`model`](Self::model) on the scored reviews. This
    /// is measured on the data that was fitted, so it flatters the model;
    /// hold out reviews to estimate real predictive accuracy.
    pub loss: Option<f64>,
}

/// Fits FSRS-6 parameters to one learner's reviews.
///
/// `histories` yields one collection of reviews per item; each review is a
/// [`ReviewLog`](crate::ReviewLog), a `(Rating, reviewed_at)` pair, or an [`Observation`], by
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
    let items: Vec<Timeline> = histories
        .into_iter()
        .map(Timeline::new)
        .filter(|item| item.scored() > 0)
        .collect();
    let reviews: usize = items.iter().map(Timeline::scored).sum();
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

/// Summed log loss of `model` over the scored reviews of `items`.
fn total_loss<M: MemoryModel>(model: &M, items: &[Timeline]) -> f64 {
    let mut loss = 0.0;
    for item in items {
        item.score(model, |predicted, recalled| {
            loss += review_loss(predicted, recalled)
        });
    }
    loss
}

/// Walks `item` through `formulas`, returning its summed log loss and adding
/// that loss's gradient with respect to the parameters to `gradient`.
fn add_loss_gradient(formulas: &Formulas<Dual>, item: &Timeline, gradient: &mut [f64; N]) -> f64 {
    let mut loss = 0.0;
    let mut state: Option<State<Dual>> = None;
    for review in item.reviews() {
        state = Some(match (state, review.elapsed_days) {
            (Some(state), Some(elapsed)) => {
                let (retrievability, next) = formulas.advance(state, elapsed, review.rating);
                if review.is_scored() {
                    let recalled = review.rating.is_recall();
                    let p = retrievability.value;
                    loss += review_loss(p, recalled);
                    // No slope where the loss clamps the prediction.
                    if p > PROBABILITY_MARGIN && p < 1.0 - PROBABILITY_MARGIN {
                        let slope = if recalled { -1.0 / p } else { 1.0 / (1.0 - p) };
                        for (total, partial) in gradient.iter_mut().zip(retrievability.partials) {
                            *total += slope * partial;
                        }
                    }
                }
                next
            }
            _ => formulas.initial_state(review.rating),
        });
    }
    loss
}

/// The formulas with every parameter marked as a variable to differentiate
/// with respect to.
fn differentiable(parameters: &[f64; N]) -> Formulas<Dual> {
    let mut variables = [Dual::constant(0.0); N];
    for (i, variable) in variables.iter_mut().enumerate() {
        *variable = Dual::parameter(parameters[i], i);
    }
    Formulas::new(variables)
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
fn optimise(items: &[Timeline], reviews: usize, prior_weight: f64) -> Option<Fsrs> {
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
            let formulas = differentiable(&to_parameters(&theta));
            let mut gradient = [0.0; N];
            let mut batch_reviews = 0;
            while next < order.len() && batch_reviews < BATCH_SIZE {
                let item = &items[order[next]];
                add_loss_gradient(&formulas, item, &mut gradient);
                batch_reviews += item.scored();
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

    fn ln(self) -> Self {
        self.chain(self.value.ln(), 1.0 / self.value)
    }

    fn zip(self, other: Dual, value: f64, f: impl Fn(f64, f64) -> f64) -> Self {
        let mut partials = self.partials;
        for (partial, other) in partials.iter_mut().zip(other.partials) {
            *partial = f(*partial, other);
        }
        Self { value, partials }
    }
}

impl Scalar for Dual {
    fn constant(value: f64) -> Self {
        Self {
            value,
            partials: [0.0; N],
        }
    }

    fn value(self) -> f64 {
        self.value
    }

    fn exp(self) -> Self {
        let value = self.value.exp();
        self.chain(value, value)
    }

    fn powf(self, exponent: Dual) -> Self {
        (exponent * self.ln()).exp()
    }

    fn scale(self, factor: f64) -> Self {
        self.chain(self.value * factor, factor)
    }

    fn offset(self, by: f64) -> Self {
        self.chain(self.value + by, 1.0)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Rating, SECS_PER_DAY};

    /// Histories covering every rating, same-day reviews and long gaps.
    fn items() -> Vec<Timeline> {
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
                Timeline::new(history)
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
    fn the_gradient_walk_reports_the_same_loss_as_scoring() {
        for parameters in parameter_sets() {
            let model = Fsrs::new(parameters).unwrap();
            let formulas = differentiable(&parameters);
            for item in items() {
                let expected = total_loss(&model, std::slice::from_ref(&item));
                let actual = add_loss_gradient(&formulas, &item, &mut [0.0; N]);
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
            let formulas = differentiable(&parameters);
            let mut gradient = [0.0; N];
            for item in &items {
                add_loss_gradient(&formulas, item, &mut gradient);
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
}
