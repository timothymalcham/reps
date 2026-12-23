//! Workload forecast: how much study the coming days hold.

use crate::card::{Card, Phase, Rating, SECS_PER_DAY};
use crate::model::MemoryModel;
use crate::scheduler::Scheduler;

/// The study forecast for one day.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ForecastDay {
    /// When the day starts. The first day starts at the learner's day
    /// boundary if one is configured, and otherwise at the time of the
    /// forecast, with each later day 24 hours on.
    pub start: i64,
    /// Never-reviewed items introduced.
    pub new_items: u32,
    /// Reviews of items in learning or relearning steps.
    pub steps: u32,
    /// Long-interval reviews.
    pub reviews: u32,
    /// How many of the long-interval reviews the model expects to be
    /// forgotten: the sum of one minus each predicted recall.
    pub expected_forgotten: f64,
}

impl<M: MemoryModel> Scheduler<M> {
    /// Projects the study load for each of the next `days` days, the first
    /// being today.
    ///
    /// The forecast plays every item forward under the current policy,
    /// assuming each review happens when it falls due and is rated
    /// [`Rating::Good`]. An item whose next interval is short therefore
    /// appears more than once. Everything already due, however overdue, is
    /// counted today.
    ///
    /// Never-reviewed items are introduced `new_items_per_day` a day in the
    /// order supplied, starting today; pass 0 to forecast existing items
    /// only. Daily review limits are not applied: the forecast shows what
    /// falls due, which is what a limit has to be judged against.
    ///
    /// Forgotten items come back sooner and add relearning steps, which this
    /// does not simulate, so treat the review counts as a floor.
    /// [`expected_forgotten`](ForecastDay::expected_forgotten) says how many
    /// such items to expect.
    pub fn forecast<'a>(
        &self,
        cards: impl IntoIterator<Item = &'a Card>,
        now: i64,
        days: u32,
        new_items_per_day: u32,
    ) -> Vec<ForecastDay> {
        let first_start = match self.config().day_boundary {
            Some(boundary) => boundary.start_of_day(now),
            None => now,
        };
        let start_of = |day: u32| first_start.saturating_add(i64::from(day) * SECS_PER_DAY);
        let mut forecast: Vec<ForecastDay> = (0..days)
            .map(|day| ForecastDay {
                start: start_of(day),
                new_items: 0,
                steps: 0,
                reviews: 0,
                expected_forgotten: 0.0,
            })
            .collect();

        let mut new_items_seen: u32 = 0;
        for card in cards {
            let mut card = *card;
            let mut at = card.due.max(now);
            if card.phase == Phase::New {
                let Some(day) = new_items_seen.checked_div(new_items_per_day) else {
                    continue;
                };
                new_items_seen = new_items_seen.saturating_add(1);
                at = at.max(start_of(day));
            }
            loop {
                let day = at.saturating_sub(first_start).div_euclid(SECS_PER_DAY);
                let Some(load) = usize::try_from(day).ok().and_then(|d| forecast.get_mut(d)) else {
                    break;
                };
                match card.phase {
                    Phase::New => load.new_items += 1,
                    Phase::Learning | Phase::Relearning => load.steps += 1,
                    Phase::Review => {
                        load.reviews += 1;
                        let recall = self.retrievability(&card, at).unwrap_or(1.0);
                        load.expected_forgotten += 1.0 - recall.clamp(0.0, 1.0);
                    }
                }
                card = self.review(&card, Rating::Good, at).card;
                // A review always schedules into the future; the guard keeps
                // a misbehaving model from looping forever.
                if card.due <= at {
                    break;
                }
                at = card.due;
            }
        }
        forecast
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::day::DayBoundary;
    use crate::scheduler::Config;

    const DAY: i64 = SECS_PER_DAY;
    const NOW: i64 = 500 * DAY + 7_000;

    /// A card in long-interval review, due `due_in` seconds from `NOW`.
    fn review_card(scheduler: &Scheduler, interval_days: i64, due_in: i64) -> Card {
        let mut card = scheduler.review(&Card::new(0), Rating::Easy, 0).card;
        assert_eq!(card.phase, Phase::Review);
        card.due = NOW + due_in;
        card.last_review = Some(card.due - interval_days * DAY);
        card
    }

    fn totals(forecast: &[ForecastDay]) -> Vec<(u32, u32, u32)> {
        let counts = |day: &ForecastDay| (day.new_items, day.steps, day.reviews);
        forecast.iter().map(counts).collect()
    }

    #[test]
    fn reviews_are_counted_on_the_day_they_fall_due() {
        let s = Scheduler::default();
        let cards = [
            review_card(&s, 8, -30 * DAY), // long overdue: today
            review_card(&s, 8, 0),         // due this instant: today
            review_card(&s, 8, DAY - 1),   // last second of today
            review_card(&s, 8, DAY),       // first second of tomorrow
            review_card(&s, 8, 3 * DAY + 5),
            review_card(&s, 8, 4 * DAY), // beyond the horizon
        ];
        let forecast = s.forecast(&cards, NOW, 4, 0);
        assert_eq!(
            totals(&forecast),
            [(0, 0, 3), (0, 0, 1), (0, 0, 0), (0, 0, 1)]
        );
        let starts: Vec<i64> = forecast.iter().map(|day| day.start).collect();
        assert_eq!(starts, [NOW, NOW + DAY, NOW + 2 * DAY, NOW + 3 * DAY]);
    }

    #[test]
    fn items_with_short_intervals_come_round_again() {
        let config = Config {
            learning_steps: vec![],
            ..Config::default()
        };
        let s = Scheduler::new(config).unwrap();
        // Rated Again when new: very weak, so intervals start at a day.
        let weak = s.review(&Card::new(0), Rating::Again, NOW - DAY).card;
        let forecast = s.forecast([&weak], NOW, 30, 0);
        let reviews: u32 = forecast.iter().map(|day| day.reviews).sum();
        assert!(reviews >= 4, "{reviews} reviews in 30 days");
        // Each review is of the card the previous one produced.
        let mut card = weak;
        let mut expected = vec![0; 30];
        while (card.due.max(NOW) - NOW) / DAY < 30 {
            let at = card.due.max(NOW);
            expected[((at - NOW) / DAY) as usize] += 1;
            card = s.review(&card, Rating::Good, at).card;
        }
        let actual: Vec<u32> = forecast.iter().map(|day| day.reviews).collect();
        assert_eq!(actual, expected);
    }

    #[test]
    fn new_items_are_introduced_at_the_daily_rate_and_taken_through_their_steps() {
        let s = Scheduler::default();
        let cards: Vec<Card> = (0..5).map(Card::new).collect();
        let forecast = s.forecast(&cards, NOW, 4, 2);
        // Each new item: one introduction, one learning step, then a review
        // two days later.
        assert_eq!(
            totals(&forecast),
            [(2, 2, 0), (2, 2, 0), (1, 1, 2), (0, 0, 2)]
        );
        assert_eq!(totals(&s.forecast(&cards, NOW, 2, 0)), [(0, 0, 0); 2]);
    }

    #[test]
    fn expected_forgotten_is_the_shortfall_in_predicted_recall() {
        let s = Scheduler::default();
        let on_time = review_card(&s, 8, 0);
        let overdue = review_card(&s, 8, -200 * DAY);
        let recall = |card: &Card| s.retrievability(card, NOW).unwrap();
        let forecast = s.forecast([&on_time, &overdue], NOW, 1, 0);
        let expected = (1.0 - recall(&on_time)) + (1.0 - recall(&overdue));
        assert!((forecast[0].expected_forgotten - expected).abs() < 1e-12);
        // Due at the 90% target, so about one in ten; far more when overdue.
        assert!((1.0 - recall(&on_time) - 0.1).abs() < 0.01);
        assert!(recall(&overdue) < recall(&on_time) - 0.2);
    }

    #[test]
    fn days_follow_the_learners_day_boundary() {
        let boundary = DayBoundary {
            utc_offset_secs: -18_000,
            rollover_hour: 4,
        };
        let config = Config {
            day_boundary: Some(boundary),
            ..Config::default()
        };
        let s = Scheduler::new(config).unwrap();
        let start = boundary.start_of_day(NOW);
        assert!(start < NOW);
        let before_rollover = review_card(&s, 8, start + DAY - 1 - NOW);
        let at_rollover = review_card(&s, 8, start + DAY - NOW);
        let forecast = s.forecast([&before_rollover, &at_rollover], NOW, 2, 0);
        assert_eq!((forecast[0].start, forecast[1].start), (start, start + DAY));
        assert_eq!(totals(&forecast), [(0, 0, 1), (0, 0, 1)]);
    }

    #[test]
    fn empty_inputs_and_far_timestamps_are_safe() {
        let s = Scheduler::default();
        assert!(s.forecast(&[] as &[Card], NOW, 0, 5).is_empty());
        assert_eq!(
            totals(&s.forecast(&[] as &[Card], NOW, 2, 5)),
            [(0, 0, 0); 2]
        );
        let far = Card::new(i64::MAX);
        assert_eq!(totals(&s.forecast([&far], i64::MAX - 10, 3, 1))[0].0, 1);
    }
}
