//! Measuring how well predicted recall matches what learners actually did.
//!
//! Feed these the pairs from [`ReviewLog::prediction`](crate::ReviewLog::prediction),
//! or from [`predictions`] to score a different model on the same history:
//!
//! ```
//! # let logs: Vec<reps::ReviewLog> = Vec::new();
//! let loss = reps::calibration::log_loss(logs.iter().filter_map(|log| log.prediction()));
//! ```
//!
//! A model that says "80%" should be right about 80% of the time. Track
//! these numbers before and after changing parameters or models, and slice
//! them by learner, content type and item age: an aggregate can hide severe
//! miscalibration in one region.
//!
//! Every function skips NaN predictions and clamps the rest to `[0, 1]`.

use crate::history::{Observation, Timeline};
use crate::model::MemoryModel;

/// Predictions are kept this far from 0 and 1 before taking logarithms.
pub(crate) const PROBABILITY_MARGIN: f64 = 1e-9;

/// Negative log-likelihood of one outcome under one prediction.
pub(crate) fn review_loss(predicted: f64, recalled: bool) -> f64 {
    let p = predicted.clamp(PROBABILITY_MARGIN, 1.0 - PROBABILITY_MARGIN);
    -if recalled { p.ln() } else { (1.0 - p).ln() }
}

/// What `model` predicts for one item's review history: a
/// `(predicted recall, recalled)` pair for every review a day or more after
/// the previous one, oldest first. Reviews may be given in any order.
///
/// Use this to score a model other than the one the logs were recorded
/// under, for example to compare a newly fitted model with the old one on
/// held-out items. The predictions stored in the logs themselves stay as
/// they were when the reviews happened.
pub fn predictions<M, H>(model: &M, history: H) -> Vec<(f64, bool)>
where
    M: MemoryModel,
    H: IntoIterator,
    H::Item: Into<Observation>,
{
    let mut predictions = Vec::new();
    Timeline::new(history).score(model, |predicted, recalled| {
        predictions.push((predicted, recalled))
    });
    predictions
}

/// Mean negative log-likelihood of the outcomes; lower is better. `None` if
/// there are no predictions.
pub fn log_loss(predictions: impl IntoIterator<Item = (f64, bool)>) -> Option<f64> {
    mean(sanitized(predictions).map(|(p, recalled)| review_loss(p, recalled)))
}

/// Mean squared error of the predicted probabilities; lower is better. `None`
/// if there are no predictions.
pub fn brier_score(predictions: impl IntoIterator<Item = (f64, bool)>) -> Option<f64> {
    mean(sanitized(predictions).map(|(p, recalled)| (p - outcome(recalled)).powi(2)))
}

/// One band of predicted probabilities in a calibration curve.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bin {
    /// Mean predicted recall of the reviews in this band.
    pub predicted: f64,
    /// Fraction of them actually recalled.
    pub observed: f64,
    /// Number of reviews in this band.
    pub count: u64,
}

/// A calibration curve: predictions grouped into `bins` equal-width bands
/// over `[0, 1]`, lowest first, empty bands omitted. For a well calibrated
/// model `predicted` and `observed` agree in every band.
pub fn curve(predictions: impl IntoIterator<Item = (f64, bool)>, bins: usize) -> Vec<Bin> {
    if bins == 0 {
        return Vec::new();
    }
    // Per band: sum of predictions, number recalled, number of reviews.
    let mut totals = vec![(0.0, 0u64, 0u64); bins];
    for (p, recalled) in sanitized(predictions) {
        let band = ((p * bins as f64) as usize).min(bins - 1);
        let (sum, hits, count) = &mut totals[band];
        *sum += p;
        *hits += u64::from(recalled);
        *count += 1;
    }
    totals
        .into_iter()
        .filter(|&(_, _, count)| count > 0)
        .map(|(sum, hits, count)| Bin {
            predicted: sum / count as f64,
            observed: hits as f64 / count as f64,
            count,
        })
        .collect()
}

fn sanitized(
    predictions: impl IntoIterator<Item = (f64, bool)>,
) -> impl Iterator<Item = (f64, bool)> {
    predictions
        .into_iter()
        .filter(|(p, _)| !p.is_nan())
        .map(|(p, recalled)| (p.clamp(0.0, 1.0), recalled))
}

fn outcome(recalled: bool) -> f64 {
    f64::from(u8::from(recalled))
}

fn mean(values: impl Iterator<Item = f64>) -> Option<f64> {
    let (sum, count) = values.fold((0.0, 0u64), |(sum, count), v| (sum + v, count + 1));
    (count > 0).then_some(sum / count as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scores_reward_confident_correct_predictions() {
        assert_eq!(log_loss([]), None);
        assert_eq!(brier_score([]), None);
        let good = [(0.9, true), (0.1, false)];
        let bad = [(0.1, true), (0.9, false)];
        assert!(log_loss(good).unwrap() < log_loss(bad).unwrap());
        assert!((brier_score(good).unwrap() - 0.01).abs() < 1e-12);
        assert!(log_loss([(1.0, false)]).unwrap().is_finite());
    }

    #[test]
    fn invalid_predictions_are_skipped_or_clamped() {
        assert_eq!(log_loss([(f64::NAN, true)]), None);
        assert_eq!(brier_score([(f64::NAN, true), (1.0, true)]), Some(0.0));
        assert_eq!(brier_score([(7.0, true), (-3.0, false)]), Some(0.0));
        assert_eq!(curve([(f64::NAN, true)], 10), []);
    }

    #[test]
    fn curve_groups_predictions_into_bands() {
        let predictions = [
            (0.05, false),
            (0.82, true),
            (0.88, false),
            (0.84, true),
            (1.0, true),
        ];
        let bins = curve(predictions, 10);
        assert_eq!(bins.len(), 3);
        assert_eq!((bins[0].count, bins[0].observed), (1, 0.0));
        assert_eq!(bins[1].count, 3);
        assert!((bins[1].predicted - (0.82 + 0.88 + 0.84) / 3.0).abs() < 1e-12);
        assert!((bins[1].observed - 2.0 / 3.0).abs() < 1e-12);
        assert_eq!(
            (bins[2].count, bins[2].predicted, bins[2].observed),
            (1, 1.0, 1.0)
        );
        assert_eq!(curve(predictions, 0), []);
    }
}
