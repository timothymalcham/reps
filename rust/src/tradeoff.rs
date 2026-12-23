//! The retention trade-off: what a retention target costs in reviews and
//! buys in recall.

use crate::card::{Card, Phase, Rating, Retention, SECS_PER_DAY};
use crate::fuzz::mix;
use crate::model::MemoryModel;
use crate::scheduler::Scheduler;

/// How [`Scheduler::compare_retention`] simulates a learner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Simulation {
    /// How far ahead to look, in days from an item's first review.
    pub horizon_days: u32,
    /// How many items to simulate. More gives a steadier estimate.
    pub items: u32,
}

impl Default for Simulation {
    /// One year, 2,000 items.
    fn default() -> Self {
        Self {
            horizon_days: 365,
            items: 2_000,
        }
    }
}

/// What one retention target is expected to cost and deliver, per item,
/// over the simulated horizon.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct RetentionOutcome {
    /// The target simulated.
    pub retention: Retention,
    /// Mean reviews per item, counting the first and every learning and
    /// relearning step.
    pub reviews: f64,
    /// Mean times an item was forgotten at a long-interval review.
    pub lapses: f64,
    /// Mean probability of recall across the horizon: the share of the
    /// material the learner could recall on a typical day.
    pub average_recall: f64,
}

impl<M: MemoryModel> Scheduler<M> {
    /// Estimates, for each retention target, how many reviews an item needs
    /// over a horizon and how well it is remembered in return, so an app
    /// can show the trade-off or recommend a setting.
    ///
    /// A higher target means shorter intervals and more reviews, but fewer
    /// lapses and their relearning; a lower one means the opposite. Where
    /// the balance falls depends on the model's parameters, which is why
    /// this is worth running again after fitting them to a learner.
    ///
    /// Each target is tried on the same simulated items under this
    /// scheduler's policy. An item is learned on day 0 and rated
    /// [`Rating::Good`], then reviewed whenever it falls due; at each
    /// long-interval review it is recalled with the probability the model
    /// predicts, rated `Good` if so and [`Rating::Again`] if not. The
    /// simulation is seeded, so the same inputs give the same result, and
    /// the targets share their random draws, so differences between them
    /// are down to the target and not to luck.
    ///
    /// There is no single best target in the result. Recall per review is
    /// always highest at the lowest target, so the useful reading is the
    /// marginal one: how many more reviews the next few points of recall
    /// cost, which rises steeply above about 90%.
    ///
    /// The estimate trusts the model: it describes a learner who forgets as
    /// the model predicts. It ignores the time a review takes and treats
    /// every item as equally worth knowing.
    pub fn compare_retention(
        &self,
        targets: &[Retention],
        simulation: &Simulation,
    ) -> Vec<RetentionOutcome> {
        let simulate = |&retention| self.simulate_target(retention, simulation);
        targets.iter().map(simulate).collect()
    }

    fn simulate_target(&self, retention: Retention, simulation: &Simulation) -> RetentionOutcome {
        let horizon = i64::from(simulation.horizon_days) * SECS_PER_DAY;
        let (mut reviews, mut lapses, mut recall) = (0u64, 0u64, 0.0);
        for item in 0..u64::from(simulation.items) {
            let seed = mix(item);
            let mut draws = 0u64;
            let new = Card::new(0).with_retention(retention);
            let mut card = self.review(&new, Rating::Good, 0).card;
            reviews += 1;
            // The next whole day at which recall has yet to be sampled.
            let mut day = 1;
            loop {
                let at = card.due;
                while day <= simulation.horizon_days && i64::from(day) * SECS_PER_DAY <= at {
                    let sampled_at = i64::from(day) * SECS_PER_DAY;
                    recall += self.retrievability(&card, sampled_at).unwrap_or(0.0);
                    day += 1;
                }
                if at >= horizon {
                    break;
                }
                let rating = match card.phase {
                    Phase::Review => {
                        let predicted = self.retrievability(&card, at).unwrap_or(0.0);
                        let draw = unit_interval(mix(seed ^ draws));
                        draws += 1;
                        Rating::from_recall(draw < predicted)
                    }
                    // Steps are minutes after a review, when recall is near
                    // certain.
                    _ => Rating::Good,
                };
                lapses += u64::from(rating == Rating::Again);
                reviews += 1;
                let next = self.review(&card, rating, at).card;
                // A review always schedules into the future; the guard
                // keeps a misbehaving model from looping forever.
                if next.due <= at {
                    break;
                }
                card = next;
            }
        }
        let items = f64::from(simulation.items.max(1));
        let samples = items * f64::from(simulation.horizon_days.max(1));
        RetentionOutcome {
            retention,
            reviews: reviews as f64 / items,
            lapses: lapses as f64 / items,
            average_recall: recall / samples,
        }
    }
}

/// A uniform number in `[0, 1)` from the top 53 bits of `bits`.
fn unit_interval(bits: u64) -> f64 {
    (bits >> 11) as f64 / (1u64 << 53) as f64
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scheduler::Config;

    fn targets(values: &[f64]) -> Vec<Retention> {
        values.iter().map(|&p| Retention::new(p).unwrap()).collect()
    }

    fn compare(values: &[f64]) -> Vec<RetentionOutcome> {
        Scheduler::default().compare_retention(&targets(values), &Simulation::default())
    }

    #[test]
    fn a_higher_target_costs_more_reviews_and_buys_more_recall() {
        let outcomes = compare(&[0.75, 0.8, 0.85, 0.9, 0.95]);
        for pair in outcomes.windows(2) {
            assert!(pair[0].average_recall < pair[1].average_recall, "{pair:?}");
            assert!(pair[0].lapses > pair[1].lapses, "{pair:?}");
        }
        assert!(outcomes[4].reviews > outcomes[3].reviews);
        assert!(outcomes[4].reviews > 1.5 * outcomes[0].reviews.min(outcomes[3].reviews));
    }

    #[test]
    fn average_recall_sits_between_the_target_and_certainty() {
        for outcome in compare(&[0.8, 0.9, 0.95]) {
            let target = outcome.retention.get();
            // Recall decays from about 1 to the target between reviews, and
            // an interval rounded up or a lapse dips a little below it.
            assert!(outcome.average_recall > target - 0.03, "{outcome:?}");
            assert!(outcome.average_recall < 1.0);
            assert!(outcome.reviews >= 3.0, "first review, a step and a review");
        }
    }

    #[test]
    fn the_simulation_is_repeatable_and_steadies_with_more_items() {
        assert_eq!(compare(&[0.9]), compare(&[0.9]));
        let with_items = |items| {
            let simulation = Simulation {
                items,
                ..Simulation::default()
            };
            Scheduler::default().compare_retention(&targets(&[0.9]), &simulation)[0]
        };
        let (small, large) = (with_items(500), with_items(4_000));
        assert!((small.reviews - large.reviews).abs() < 0.05 * large.reviews);
        assert!((small.average_recall - large.average_recall).abs() < 0.01);
    }

    #[test]
    fn lapses_match_the_recall_the_model_predicts() {
        // No steps, so every review after the first is a long-interval one
        // answered at about the target.
        let config = Config {
            learning_steps: vec![],
            relearning_steps: vec![],
            ..Config::default()
        };
        let scheduler = Scheduler::new(config).unwrap();
        let simulation = Simulation {
            horizon_days: 730,
            items: 4_000,
        };
        let outcome = scheduler.compare_retention(&targets(&[0.85]), &simulation)[0];
        let lapse_rate = outcome.lapses / (outcome.reviews - 1.0);
        assert!((lapse_rate - 0.15).abs() < 0.02, "{lapse_rate}");
    }

    #[test]
    fn empty_and_degenerate_inputs_are_safe() {
        let scheduler = Scheduler::default();
        assert!(scheduler
            .compare_retention(&[], &Simulation::default())
            .is_empty());
        let none = Simulation {
            horizon_days: 0,
            items: 0,
        };
        let outcome = scheduler.compare_retention(&targets(&[0.9]), &none)[0];
        assert_eq!(
            (outcome.reviews, outcome.lapses, outcome.average_recall),
            (0.0, 0.0, 0.0)
        );
        let no_days = Simulation {
            horizon_days: 0,
            items: 3,
        };
        let outcome = scheduler.compare_retention(&targets(&[0.9]), &no_days)[0];
        assert_eq!((outcome.reviews, outcome.average_recall), (1.0, 0.0));
    }

    #[test]
    fn draws_are_uniform_on_the_unit_interval() {
        assert_eq!(unit_interval(0), 0.0);
        assert!(unit_interval(u64::MAX) < 1.0);
        let mean: f64 = (0..10_000).map(|i| unit_interval(mix(i))).sum::<f64>() / 10_000.0;
        assert!((mean - 0.5).abs() < 0.01, "{mean}");
    }
}
