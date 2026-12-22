//! FSRS-6, the default [`MemoryModel`].
//!
//! The formulas and default parameters follow the open-source FSRS reference
//! implementations; `tests/conformance.rs` checks this file against vectors
//! produced by the Python reference (`fsrs` 6.3.4).
//!
//! The formulas are written once, in [`Formulas`], over any [`Scalar`]:
//! plain `f64` for scheduling, and a number that carries derivatives for
//! parameter fitting. Both therefore always compute the same model.

use std::fmt;
use std::ops::{Add, Div, Mul, Neg, Sub};

use crate::model::{MemoryModel, MemoryState};
use crate::Rating;

/// Number of FSRS-6 parameters.
pub const PARAMETER_COUNT: usize = 21;

const STABILITY_MIN: f64 = 0.001;
const DIFFICULTY_MIN: f64 = 1.0;
const DIFFICULTY_MAX: f64 = 10.0;
/// A review sooner than this after the previous one, in days, changes
/// stability by the same-day formula rather than the recall or forget one.
const SAME_DAY_LIMIT: f64 = 1.0;

/// Everything known about one parameter besides its role, which
/// [`Weights`] names.
struct ParameterSpec {
    /// Population value shipped by the FSRS project.
    default: f64,
    /// Smallest value the formulas are defined for.
    min: f64,
    /// Largest value the formulas are defined for.
    max: f64,
    /// Spread (standard deviation) across learners, in the space the
    /// parameter is fitted in: natural log for the four initial stabilities.
    /// From index 4 on these are `DEFAULT_PARAMS_STDDEV` from the FSRS
    /// project's `fsrs-optimizer`.
    #[cfg_attr(not(feature = "fit"), allow(dead_code))]
    prior_spread: f64,
}

const fn spec(default: f64, min: f64, max: f64, prior_spread: f64) -> ParameterSpec {
    ParameterSpec {
        default,
        min,
        max,
        prior_spread,
    }
}

/// One row per parameter, in the published order.
#[rustfmt::skip]
const PARAMETERS: [ParameterSpec; PARAMETER_COUNT] = [
    spec(0.212,  STABILITY_MIN, 100.0, 1.0),  //  0 initial_stability, Again
    spec(1.2931, STABILITY_MIN, 100.0, 1.0),  //  1 initial_stability, Hard
    spec(2.3065, STABILITY_MIN, 100.0, 1.0),  //  2 initial_stability, Good
    spec(8.2956, STABILITY_MIN, 100.0, 1.0),  //  3 initial_stability, Easy
    spec(6.4133, 1.0,   10.0, 0.57),          //  4 initial_difficulty
    spec(0.8334, 0.001, 4.0,  0.28),          //  5 initial_difficulty_rate
    spec(3.0194, 0.001, 4.0,  0.6),           //  6 difficulty_step
    spec(0.001,  0.001, 0.75, 0.12),          //  7 mean_reversion
    spec(1.8722, 0.0,   4.5,  0.39),          //  8 recall_gain
    spec(0.1666, 0.0,   0.8,  0.18),          //  9 recall_stability_decay
    spec(0.796,  0.001, 3.5,  0.33),          // 10 recall_retrievability_gain
    spec(1.4835, 0.001, 5.0,  0.3),           // 11 forget_scale
    spec(0.0614, 0.001, 0.25, 0.09),          // 12 forget_difficulty_decay
    spec(0.2629, 0.001, 0.9,  0.16),          // 13 forget_stability_power
    spec(1.6483, 0.0,   4.0,  0.57),          // 14 forget_retrievability_gain
    spec(0.6014, 0.0,   1.0,  0.25),          // 15 hard_penalty
    spec(1.8729, 1.0,   6.0,  1.03),          // 16 easy_bonus
    spec(0.5425, 0.0,   2.0,  0.31),          // 17 same_day_gain
    spec(0.0912, 0.0,   2.0,  0.32),          // 18 same_day_offset
    spec(0.0658, 0.0,   0.8,  0.14),          // 19 same_day_stability_decay
    spec(0.1542, 0.1,   0.8,  0.27),          // 20 decay
];

/// One column of [`PARAMETERS`] as an array.
macro_rules! column {
    ($field:ident) => {{
        let mut column = [0.0; PARAMETER_COUNT];
        let mut i = 0;
        while i < PARAMETER_COUNT {
            column[i] = PARAMETERS[i].$field;
            i += 1;
        }
        column
    }};
}

#[cfg(feature = "fit")]
pub(crate) const LOWER_BOUNDS: [f64; PARAMETER_COUNT] = column!(min);
#[cfg(feature = "fit")]
pub(crate) const UPPER_BOUNDS: [f64; PARAMETER_COUNT] = column!(max);
#[cfg(feature = "fit")]
pub(crate) const PRIOR_SPREAD: [f64; PARAMETER_COUNT] = column!(prior_spread);

/// A parameter outside the range the FSRS-6 formulas are defined for.
#[derive(Debug, Clone, PartialEq)]
pub struct ParameterError {
    /// Index of the offending parameter.
    pub index: usize,
    /// The rejected value.
    pub value: f64,
    /// Smallest accepted value.
    pub min: f64,
    /// Largest accepted value.
    pub max: f64,
}

impl fmt::Display for ParameterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "FSRS parameter {} is {}, expected a value in [{}, {}]",
            self.index, self.value, self.min, self.max
        )
    }
}

impl std::error::Error for ParameterError {}

/// The arithmetic the formulas need. `f64` computes values; the fitting
/// module's number also carries derivatives.
pub(crate) trait Scalar:
    Copy
    + Add<Output = Self>
    + Sub<Output = Self>
    + Mul<Output = Self>
    + Div<Output = Self>
    + Neg<Output = Self>
{
    /// A number that does not depend on the parameters.
    fn constant(value: f64) -> Self;
    fn value(self) -> f64;
    fn exp(self) -> Self;
    /// `self^exponent`, for a positive `self`.
    fn powf(self, exponent: Self) -> Self;

    fn scale(self, factor: f64) -> Self {
        self * Self::constant(factor)
    }

    fn offset(self, by: f64) -> Self {
        self + Self::constant(by)
    }

    /// At least `min`. NaN becomes `min`.
    fn at_least(self, min: f64) -> Self {
        if self.value() >= min {
            self
        } else {
            Self::constant(min)
        }
    }

    fn clamp(self, min: f64, max: f64) -> Self {
        if self.value() < min {
            Self::constant(min)
        } else if self.value() > max {
            Self::constant(max)
        } else {
            self
        }
    }

    fn min(self, other: Self) -> Self {
        if self.value() <= other.value() {
            self
        } else {
            other
        }
    }
}

impl Scalar for f64 {
    fn constant(value: f64) -> Self {
        value
    }
    fn value(self) -> f64 {
        self
    }
    fn exp(self) -> Self {
        f64::exp(self)
    }
    fn powf(self, exponent: Self) -> Self {
        f64::powf(self, exponent)
    }
}

/// The FSRS-6 parameters by role, in the published order.
#[derive(Debug, Clone, PartialEq)]
struct Weights<T> {
    /// Stability after a first review, per rating.
    initial_stability: [T; 4],
    /// Difficulty after a first review rated `Again`.
    initial_difficulty: T,
    /// How fast initial difficulty falls with a better first rating.
    initial_difficulty_rate: T,
    /// How far one rating step moves difficulty.
    difficulty_step: T,
    /// Pull of difficulty back towards its initial `Easy` value.
    mean_reversion: T,
    /// Log of the base stability gain on recall.
    recall_gain: T,
    /// How fast that gain shrinks as stability grows.
    recall_stability_decay: T,
    /// How much more a harder (lower retrievability) recall gains.
    recall_retrievability_gain: T,
    /// Base stability after forgetting.
    forget_scale: T,
    /// How fast post-lapse stability shrinks with difficulty.
    forget_difficulty_decay: T,
    /// How much prior stability survives a lapse.
    forget_stability_power: T,
    /// How much more survives when the lapse came at low retrievability.
    forget_retrievability_gain: T,
    /// Multiplier on the recall gain for `Hard`.
    hard_penalty: T,
    /// Multiplier on the recall gain for `Easy`.
    easy_bonus: T,
    /// Rate of same-day stability change per rating step.
    same_day_gain: T,
    /// Rating offset in the same-day change.
    same_day_offset: T,
    /// How fast the same-day change shrinks as stability grows.
    same_day_stability_decay: T,
    /// Steepness of the forgetting curve.
    decay: T,
}

impl<T> Weights<T> {
    #[rustfmt::skip]
    fn new(parameters: [T; PARAMETER_COUNT]) -> Self {
        let [
            s_again, s_hard, s_good, s_easy,
            initial_difficulty, initial_difficulty_rate, difficulty_step, mean_reversion,
            recall_gain, recall_stability_decay, recall_retrievability_gain,
            forget_scale, forget_difficulty_decay, forget_stability_power,
            forget_retrievability_gain,
            hard_penalty, easy_bonus,
            same_day_gain, same_day_offset, same_day_stability_decay,
            decay,
        ] = parameters;
        Self {
            initial_stability: [s_again, s_hard, s_good, s_easy],
            initial_difficulty, initial_difficulty_rate, difficulty_step, mean_reversion,
            recall_gain, recall_stability_decay, recall_retrievability_gain,
            forget_scale, forget_difficulty_decay, forget_stability_power,
            forget_retrievability_gain,
            hard_penalty, easy_bonus,
            same_day_gain, same_day_offset, same_day_stability_decay,
            decay,
        }
    }
}

/// A memory state as `(stability, difficulty)`.
pub(crate) type State<T> = (T, T);

/// The FSRS-6 formulas, written once for every kind of number.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Formulas<T> {
    w: Weights<T>,
    /// Exponent of the forgetting curve.
    curve_exponent: T,
    /// Scales elapsed time so that retrievability is 90% at `stability` days.
    curve_factor: T,
}

impl<T: Scalar> Formulas<T> {
    pub(crate) fn new(parameters: [T; PARAMETER_COUNT]) -> Self {
        let w = Weights::new(parameters);
        let curve_exponent = -w.decay;
        let curve_factor = T::constant(0.9)
            .powf(T::constant(1.0) / curve_exponent)
            .offset(-1.0);
        Self {
            w,
            curve_exponent,
            curve_factor,
        }
    }

    pub(crate) fn retrievability(&self, stability: T, elapsed_days: f64) -> T {
        (self.curve_factor.scale(elapsed_days.max(0.0)) / stability)
            .offset(1.0)
            .powf(self.curve_exponent)
    }

    pub(crate) fn initial_state(&self, rating: Rating) -> State<T> {
        let [again, hard, good, easy] = self.w.initial_stability;
        let stability = match rating {
            Rating::Again => again,
            Rating::Hard => hard,
            Rating::Good => good,
            Rating::Easy => easy,
        };
        (
            stability.at_least(STABILITY_MIN),
            self.initial_difficulty(rating)
                .clamp(DIFFICULTY_MIN, DIFFICULTY_MAX),
        )
    }

    /// The state after a review `elapsed_days` after the previous one, and
    /// the retrievability just before it.
    pub(crate) fn advance(
        &self,
        (stability, difficulty): State<T>,
        elapsed_days: f64,
        rating: Rating,
    ) -> (T, State<T>) {
        let retrievability = self.retrievability(stability, elapsed_days);
        let next = if elapsed_days < SAME_DAY_LIMIT {
            self.same_day_stability(stability, rating)
        } else if rating.is_recall() {
            self.recall_stability(stability, difficulty, retrievability, rating)
        } else {
            self.forget_stability(stability, difficulty, retrievability)
        };
        (
            retrievability,
            (
                next.at_least(STABILITY_MIN),
                self.next_difficulty(difficulty, rating),
            ),
        )
    }

    fn initial_difficulty(&self, rating: Rating) -> T {
        let steps_above_again = rating.grade() - Rating::Again.grade();
        (self.w.initial_difficulty
            - self
                .w
                .initial_difficulty_rate
                .scale(steps_above_again)
                .exp())
        .offset(1.0)
    }

    fn next_difficulty(&self, difficulty: T, rating: Rating) -> T {
        let delta = self
            .w
            .difficulty_step
            .scale(-(rating.grade() - Rating::Good.grade()));
        // The closer difficulty is to its maximum, the less it moves.
        let headroom =
            (-difficulty).offset(DIFFICULTY_MAX) / T::constant(DIFFICULTY_MAX - DIFFICULTY_MIN);
        let damped = difficulty + delta * headroom;
        let reverted = self.w.mean_reversion * self.initial_difficulty(Rating::Easy)
            + (-self.w.mean_reversion).offset(1.0) * damped;
        reverted.clamp(DIFFICULTY_MIN, DIFFICULTY_MAX)
    }

    fn same_day_stability(&self, stability: T, rating: Rating) -> T {
        let steps_above_good = rating.grade() - Rating::Good.grade();
        let mut change = (self.w.same_day_gain * self.w.same_day_offset.offset(steps_above_good))
            .exp()
            * stability.powf(-self.w.same_day_stability_decay);
        if rating.is_recall() {
            change = change.at_least(1.0);
        }
        stability * change
    }

    fn recall_stability(
        &self,
        stability: T,
        difficulty: T,
        retrievability: T,
        rating: Rating,
    ) -> T {
        let gain = self.w.recall_gain.exp()
            * (-difficulty).offset(DIFFICULTY_MAX + 1.0)
            * stability.powf(-self.w.recall_stability_decay)
            * ((-retrievability).offset(1.0) * self.w.recall_retrievability_gain)
                .exp()
                .offset(-1.0);
        let gain = match rating {
            Rating::Hard => gain * self.w.hard_penalty,
            Rating::Easy => gain * self.w.easy_bonus,
            Rating::Again | Rating::Good => gain,
        };
        stability * gain.offset(1.0)
    }

    fn forget_stability(&self, stability: T, difficulty: T, retrievability: T) -> T {
        let long_term = self.w.forget_scale
            * difficulty.powf(-self.w.forget_difficulty_decay)
            * stability
                .offset(1.0)
                .powf(self.w.forget_stability_power)
                .offset(-1.0)
            * ((-retrievability).offset(1.0) * self.w.forget_retrievability_gain).exp();
        // A lapse never costs less than a same-day failure would.
        let same_day = stability / (self.w.same_day_gain * self.w.same_day_offset).exp();
        long_term.min(same_day)
    }
}

/// The FSRS-6 memory model.
///
/// [`Fsrs::default`] uses population parameters, which is the right cold
/// start. Once a learner has a review history, fit parameters to it (the
/// `fit` feature, or any FSRS-6 optimizer) and pass them to [`Fsrs::new`].
#[derive(Debug, Clone, PartialEq)]
pub struct Fsrs {
    parameters: [f64; PARAMETER_COUNT],
    formulas: Formulas<f64>,
}

impl Fsrs {
    /// Population parameters shipped by the FSRS project.
    pub const DEFAULT_PARAMETERS: [f64; PARAMETER_COUNT] = column!(default);

    /// Builds a model from fitted parameters.
    pub fn new(parameters: [f64; PARAMETER_COUNT]) -> Result<Self, ParameterError> {
        for (index, &value) in parameters.iter().enumerate() {
            let ParameterSpec { min, max, .. } = PARAMETERS[index];
            // Written so that NaN fails the check.
            if !(value >= min && value <= max) {
                return Err(ParameterError {
                    index,
                    value,
                    min,
                    max,
                });
            }
        }
        Ok(Self {
            parameters,
            formulas: Formulas::new(parameters),
        })
    }

    /// The parameters this model was built with.
    pub fn parameters(&self) -> &[f64; PARAMETER_COUNT] {
        &self.parameters
    }
}

impl Default for Fsrs {
    fn default() -> Self {
        Self::new(Self::DEFAULT_PARAMETERS).expect("default parameters are within bounds")
    }
}

impl MemoryModel for Fsrs {
    fn retrievability(&self, state: &MemoryState, elapsed_days: f64) -> f64 {
        self.formulas.retrievability(state.stability, elapsed_days)
    }

    fn initial_state(&self, rating: Rating) -> MemoryState {
        let (stability, difficulty) = self.formulas.initial_state(rating);
        MemoryState {
            stability,
            difficulty,
        }
    }

    fn next_state(&self, state: &MemoryState, elapsed_days: f64, rating: Rating) -> MemoryState {
        let (_, (stability, difficulty)) =
            self.formulas
                .advance((state.stability, state.difficulty), elapsed_days, rating);
        MemoryState {
            stability,
            difficulty,
        }
    }

    fn interval(&self, state: &MemoryState, target_retention: f64) -> f64 {
        state.stability / self.formulas.curve_factor
            * (target_retention.powf(1.0 / self.formulas.curve_exponent) - 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stability_is_the_interval_for_ninety_percent_recall() {
        let model = Fsrs::default();
        let state = MemoryState {
            stability: 12.5,
            difficulty: 5.0,
        };
        assert!((model.retrievability(&state, 12.5) - 0.9).abs() < 1e-12);
        assert!((model.interval(&state, 0.9) - 12.5).abs() < 1e-9);
        assert_eq!(model.retrievability(&state, 0.0), 1.0);
    }

    #[test]
    fn interval_inverts_retrievability() {
        let model = Fsrs::default();
        let state = MemoryState {
            stability: 40.0,
            difficulty: 3.0,
        };
        for target in [0.7, 0.8, 0.85, 0.95, 0.99] {
            let days = model.interval(&state, target);
            assert!((model.retrievability(&state, days) - target).abs() < 1e-9);
        }
    }

    #[test]
    fn better_ratings_never_yield_less_stability() {
        let model = Fsrs::default();
        let state = MemoryState {
            stability: 10.0,
            difficulty: 5.0,
        };
        for elapsed in [0.0, 1.0, 10.0, 100.0] {
            let s: Vec<f64> = Rating::ALL
                .iter()
                .map(|&r| model.next_state(&state, elapsed, r).stability)
                .collect();
            assert!(
                s.windows(2).all(|w| w[0] <= w[1]),
                "elapsed {elapsed}: {s:?}"
            );
        }
    }

    #[test]
    fn a_lapse_never_raises_stability() {
        let model = Fsrs::default();
        for stability in [0.5, 5.0, 50.0, 500.0] {
            let state = MemoryState {
                stability,
                difficulty: 6.0,
            };
            for elapsed in [0.0, 1.0, 30.0, 1000.0] {
                assert!(model.next_state(&state, elapsed, Rating::Again).stability <= stability);
            }
        }
    }

    #[test]
    fn rejects_out_of_range_and_nan_parameters() {
        let mut w = Fsrs::DEFAULT_PARAMETERS;
        w[20] = 0.0;
        assert_eq!(Fsrs::new(w).unwrap_err().index, 20);
        w = Fsrs::DEFAULT_PARAMETERS;
        w[3] = f64::NAN;
        assert_eq!(Fsrs::new(w).unwrap_err().index, 3);
    }
}
