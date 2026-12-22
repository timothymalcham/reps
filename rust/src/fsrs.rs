//! FSRS-6, the default [`MemoryModel`].
//!
//! The formulas and default parameters follow the open-source FSRS reference
//! implementations; `tests/reference.rs` checks this file against vectors
//! produced by the Python reference (`fsrs` 6.3.4).

use std::fmt;

use crate::model::{MemoryModel, MemoryState};
use crate::Rating;

/// Number of FSRS-6 parameters.
pub const PARAMETER_COUNT: usize = 21;

pub(crate) const STABILITY_MIN: f64 = 0.001;
pub(crate) const DIFFICULTY_MIN: f64 = 1.0;
pub(crate) const DIFFICULTY_MAX: f64 = 10.0;

pub(crate) const LOWER_BOUNDS: [f64; PARAMETER_COUNT] = [
    STABILITY_MIN,
    STABILITY_MIN,
    STABILITY_MIN,
    STABILITY_MIN,
    1.0,
    0.001,
    0.001,
    0.001,
    0.0,
    0.0,
    0.001,
    0.001,
    0.001,
    0.001,
    0.0,
    0.0,
    1.0,
    0.0,
    0.0,
    0.0,
    0.1,
];
pub(crate) const UPPER_BOUNDS: [f64; PARAMETER_COUNT] = [
    100.0, 100.0, 100.0, 100.0, 10.0, 4.0, 4.0, 0.75, 4.5, 0.8, 3.5, 5.0, 0.25, 0.9, 4.0, 1.0, 6.0,
    2.0, 2.0, 0.8, 0.8,
];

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

/// The FSRS-6 parameters by role. The comments give each one's index in the
/// published parameter list.
#[derive(Debug, Clone, PartialEq)]
struct Weights {
    /// 0–3: stability after a first review, per rating.
    initial_stability: [f64; 4],
    /// 4: difficulty after a first review rated `Again`.
    initial_difficulty: f64,
    /// 5: how fast initial difficulty falls with a better first rating.
    initial_difficulty_rate: f64,
    /// 6: how far one rating step moves difficulty.
    difficulty_step: f64,
    /// 7: pull of difficulty back towards its initial `Easy` value.
    mean_reversion: f64,
    /// 8: log of the base stability gain on recall.
    recall_gain: f64,
    /// 9: how fast that gain shrinks as stability grows.
    recall_stability_decay: f64,
    /// 10: how much more a harder (lower retrievability) recall gains.
    recall_retrievability_gain: f64,
    /// 11: base stability after forgetting.
    forget_scale: f64,
    /// 12: how fast post-lapse stability shrinks with difficulty.
    forget_difficulty_decay: f64,
    /// 13: how much prior stability survives a lapse.
    forget_stability_power: f64,
    /// 14: how much more survives when the lapse came at low retrievability.
    forget_retrievability_gain: f64,
    /// 15: multiplier on the recall gain for `Hard`.
    hard_penalty: f64,
    /// 16: multiplier on the recall gain for `Easy`.
    easy_bonus: f64,
    /// 17: rate of same-day stability change per rating step.
    same_day_gain: f64,
    /// 18: rating offset in the same-day change.
    same_day_offset: f64,
    /// 19: how fast the same-day change shrinks as stability grows.
    same_day_stability_decay: f64,
    /// 20: steepness of the forgetting curve.
    decay: f64,
}

impl Weights {
    #[rustfmt::skip]
    fn new(parameters: [f64; PARAMETER_COUNT]) -> Self {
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

/// The FSRS-6 memory model.
///
/// [`Fsrs::default`] uses population parameters, which is the right cold
/// start. Once a learner has a review history, fit parameters to it (the
/// `fit` feature does this, as does any FSRS-6 optimizer) and pass them to
/// [`Fsrs::new`].
#[derive(Debug, Clone, PartialEq)]
pub struct Fsrs {
    parameters: [f64; PARAMETER_COUNT],
    w: Weights,
    /// Exponent of the forgetting curve.
    curve_exponent: f64,
    /// Scales elapsed time so that retrievability is 90% at `stability` days.
    curve_factor: f64,
}

impl Fsrs {
    /// Population parameters shipped by the FSRS project.
    pub const DEFAULT_PARAMETERS: [f64; PARAMETER_COUNT] = [
        0.212, 1.2931, 2.3065, 8.2956, 6.4133, 0.8334, 3.0194, 0.001, 1.8722, 0.1666, 0.796,
        1.4835, 0.0614, 0.2629, 1.6483, 0.6014, 1.8729, 0.5425, 0.0912, 0.0658, 0.1542,
    ];

    /// Builds a model from fitted parameters.
    pub fn new(parameters: [f64; PARAMETER_COUNT]) -> Result<Self, ParameterError> {
        for (index, &value) in parameters.iter().enumerate() {
            let (min, max) = (LOWER_BOUNDS[index], UPPER_BOUNDS[index]);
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
        let w = Weights::new(parameters);
        let curve_exponent = -w.decay;
        let curve_factor = 0.9f64.powf(1.0 / curve_exponent) - 1.0;
        Ok(Self {
            parameters,
            w,
            curve_exponent,
            curve_factor,
        })
    }

    /// The parameters this model was built with.
    pub fn parameters(&self) -> &[f64; PARAMETER_COUNT] {
        &self.parameters
    }

    fn initial_difficulty(&self, rating: Rating) -> f64 {
        let steps_above_again = rating.grade() - Rating::Again.grade();
        self.w.initial_difficulty - (self.w.initial_difficulty_rate * steps_above_again).exp() + 1.0
    }

    fn next_difficulty(&self, difficulty: f64, rating: Rating) -> f64 {
        let delta = -self.w.difficulty_step * (rating.grade() - Rating::Good.grade());
        // The closer difficulty is to its maximum, the less it moves.
        let headroom = (DIFFICULTY_MAX - difficulty) / (DIFFICULTY_MAX - DIFFICULTY_MIN);
        let damped = difficulty + delta * headroom;
        let reverted = self.w.mean_reversion * self.initial_difficulty(Rating::Easy)
            + (1.0 - self.w.mean_reversion) * damped;
        reverted.clamp(DIFFICULTY_MIN, DIFFICULTY_MAX)
    }

    /// Stability after a review on the same day as the previous one.
    fn same_day_stability(&self, stability: f64, rating: Rating) -> f64 {
        let steps_above_good = rating.grade() - Rating::Good.grade();
        let mut change = (self.w.same_day_gain * (steps_above_good + self.w.same_day_offset)).exp()
            * stability.powf(-self.w.same_day_stability_decay);
        if rating.is_recall() {
            change = change.max(1.0);
        }
        stability * change
    }

    fn recall_stability(&self, state: &MemoryState, retrievability: f64, rating: Rating) -> f64 {
        let rating_factor = match rating {
            Rating::Hard => self.w.hard_penalty,
            Rating::Easy => self.w.easy_bonus,
            Rating::Again | Rating::Good => 1.0,
        };
        state.stability
            * (1.0
                + self.w.recall_gain.exp()
                    * (DIFFICULTY_MAX + 1.0 - state.difficulty)
                    * state.stability.powf(-self.w.recall_stability_decay)
                    * (((1.0 - retrievability) * self.w.recall_retrievability_gain).exp() - 1.0)
                    * rating_factor)
    }

    fn forget_stability(&self, state: &MemoryState, retrievability: f64) -> f64 {
        let long_term = self.w.forget_scale
            * state.difficulty.powf(-self.w.forget_difficulty_decay)
            * ((state.stability + 1.0).powf(self.w.forget_stability_power) - 1.0)
            * ((1.0 - retrievability) * self.w.forget_retrievability_gain).exp();
        // A lapse never costs less than a same-day failure would.
        let same_day = state.stability / (self.w.same_day_gain * self.w.same_day_offset).exp();
        long_term.min(same_day)
    }
}

impl Default for Fsrs {
    fn default() -> Self {
        Self::new(Self::DEFAULT_PARAMETERS).expect("default parameters are within bounds")
    }
}

impl MemoryModel for Fsrs {
    fn retrievability(&self, state: &MemoryState, elapsed_days: f64) -> f64 {
        (1.0 + self.curve_factor * elapsed_days.max(0.0) / state.stability)
            .powf(self.curve_exponent)
    }

    fn initial_state(&self, rating: Rating) -> MemoryState {
        let [again, hard, good, easy] = self.w.initial_stability;
        let stability = match rating {
            Rating::Again => again,
            Rating::Hard => hard,
            Rating::Good => good,
            Rating::Easy => easy,
        };
        MemoryState {
            stability: stability.max(STABILITY_MIN),
            difficulty: self
                .initial_difficulty(rating)
                .clamp(DIFFICULTY_MIN, DIFFICULTY_MAX),
        }
    }

    fn next_state(&self, state: &MemoryState, elapsed_days: f64, rating: Rating) -> MemoryState {
        let stability = if elapsed_days < 1.0 {
            self.same_day_stability(state.stability, rating)
        } else {
            let retrievability = self.retrievability(state, elapsed_days);
            if rating.is_recall() {
                self.recall_stability(state, retrievability, rating)
            } else {
                self.forget_stability(state, retrievability)
            }
        };
        MemoryState {
            stability: stability.max(STABILITY_MIN),
            difficulty: self.next_difficulty(state.difficulty, rating),
        }
    }

    fn interval(&self, state: &MemoryState, target_retention: f64) -> f64 {
        state.stability / self.curve_factor
            * (target_retention.powf(1.0 / self.curve_exponent) - 1.0)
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
