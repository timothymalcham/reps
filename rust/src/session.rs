//! Daily limits: how much of what is due goes into today's study queue.

use crate::card::{Card, Phase, ReviewLog};
use crate::model::MemoryModel;
use crate::scheduler::{QueueOrder, QueuePosition, Scheduler};

/// How much a learner studies in one day.
///
/// Limits apply to never-reviewed items and to long-interval reviews. Items
/// in learning or relearning steps are never held back: they were started
/// today or forgotten today, and their short steps are time-sensitive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct DailyLimits {
    /// Never-reviewed items introduced per day. `u32::MAX` for no limit.
    pub new_items: u32,
    /// Long-interval reviews per day. `u32::MAX` for no limit.
    pub reviews: u32,
    /// Whether new items also count towards the review limit. When they do,
    /// a backlog of reviews that fills the day leaves no room for new items,
    /// so new material pauses until the learner has caught up.
    pub new_items_count_as_reviews: bool,
    /// Where new items go among the day's reviews.
    pub new_item_placement: NewItemPlacement,
}

impl Default for DailyLimits {
    /// 20 new items and 200 reviews a day, new items counting as reviews and
    /// studied after them.
    fn default() -> Self {
        Self {
            new_items: 20,
            reviews: 200,
            new_items_count_as_reviews: true,
            new_item_placement: NewItemPlacement::default(),
        }
    }
}

/// Where [`Scheduler::session`] puts new items among long-interval reviews.
/// Items in learning or relearning steps always come first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum NewItemPlacement {
    /// After every review, so a session cut short costs new material rather
    /// than retention.
    #[default]
    AfterReviews,
    /// Spaced evenly through the reviews.
    Spread,
    /// Before any review.
    BeforeReviews,
}

/// What the learner has already studied today, which counts against the
/// day's limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Studied {
    /// Never-reviewed items introduced today.
    pub new_items: u32,
    /// Long-interval reviews done today.
    pub reviews: u32,
}

impl Studied {
    /// Counts today's study from review logs, where the day started at
    /// `start_of_day` (see [`DayBoundary::start_of_day`]). Logs from before
    /// then are ignored, as are reviews of items in learning or relearning
    /// steps, so any superset of today's logs will do.
    ///
    /// [`DayBoundary::start_of_day`]: crate::DayBoundary::start_of_day
    pub fn since<'a>(logs: impl IntoIterator<Item = &'a ReviewLog>, start_of_day: i64) -> Self {
        let mut studied = Self::default();
        for log in logs {
            if log.reviewed_at < start_of_day {
                continue;
            }
            match log.phase {
                Phase::New => studied.new_items = studied.new_items.saturating_add(1),
                Phase::Review => studied.reviews = studied.reviews.saturating_add(1),
                Phase::Learning | Phase::Relearning => {}
            }
        }
        studied
    }
}

/// What to study now, within the day's limits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session<T> {
    /// The items to study, in order.
    pub queue: Vec<T>,
    /// How many of the queue are in learning or relearning steps.
    pub steps: usize,
    /// How many of the queue are long-interval reviews.
    pub reviews: usize,
    /// How many of the queue are new items.
    pub new_items: usize,
    /// Due reviews left out because of the limits.
    pub reviews_held_back: usize,
    /// New items left out because of the limits.
    pub new_items_held_back: usize,
}

impl<M: MemoryModel> Scheduler<M> {
    /// The due items among `items` that fit within today's limits, in the
    /// order they should be studied.
    ///
    /// Ordering follows [`due_queue`](Self::due_queue): items in learning or
    /// relearning steps first, then long-interval reviews in the given
    /// `order`, with new items placed as `limits` says. When reviews exceed
    /// what is left of the limit, the first in that order are kept, so the
    /// default order keeps the items closest to being forgotten. New items
    /// are taken in the order supplied.
    ///
    /// `studied` is what the learner has already done today. The engine
    /// keeps no state between calls, so build it with [`Studied::since`] or
    /// keep your own counts.
    pub fn session<'a, T>(
        &self,
        items: impl IntoIterator<Item = (T, &'a Card)>,
        now: i64,
        order: QueueOrder,
        limits: &DailyLimits,
        studied: Studied,
    ) -> Session<T> {
        let (mut steps, mut reviews, mut new_items) = (Vec::new(), Vec::new(), Vec::new());
        for (position, item) in self.sorted_due(items, now, order) {
            match position {
                QueuePosition::Step { .. } => steps.push(item),
                QueuePosition::Review { .. } => reviews.push(item),
                QueuePosition::New => new_items.push(item),
            }
        }

        let review_room = limits.reviews.saturating_sub(studied.reviews);
        let review_room = match limits.new_items_count_as_reviews {
            true => review_room.saturating_sub(studied.new_items),
            false => review_room,
        } as usize;
        let reviews_held_back = reviews.len().saturating_sub(review_room);
        reviews.truncate(review_room);

        let new_room = limits.new_items.saturating_sub(studied.new_items) as usize;
        let new_room = match limits.new_items_count_as_reviews {
            true => new_room.min(review_room - reviews.len()),
            false => new_room,
        };
        let new_items_held_back = new_items.len().saturating_sub(new_room);
        new_items.truncate(new_room);

        let counts = (steps.len(), reviews.len(), new_items.len());
        let mut queue = steps;
        queue.extend(place(reviews, new_items, limits.new_item_placement));
        Session {
            queue,
            steps: counts.0,
            reviews: counts.1,
            new_items: counts.2,
            reviews_held_back,
            new_items_held_back,
        }
    }
}

/// Merges new items into the reviews, keeping each list's own order.
fn place<T>(reviews: Vec<T>, new_items: Vec<T>, placement: NewItemPlacement) -> Vec<T> {
    let (review_count, new_count) = (reviews.len(), new_items.len());
    let mut reviews = reviews.into_iter();
    let mut merged = Vec::with_capacity(review_count + new_count);
    for (index, new_item) in new_items.into_iter().enumerate() {
        // How many reviews come before this new item.
        let reviews_before = match placement {
            NewItemPlacement::AfterReviews => review_count,
            NewItemPlacement::Spread => (index + 1) * review_count / (new_count + 1),
            NewItemPlacement::BeforeReviews => 0,
        };
        let placed = merged.len() - index;
        merged.extend(reviews.by_ref().take(reviews_before - placed));
        merged.push(new_item);
    }
    merged.extend(reviews);
    merged
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card::{Rating, SECS_PER_DAY};

    const DAY: i64 = SECS_PER_DAY;
    const NOW: i64 = 400 * DAY;

    /// A deck of `reviews` due reviews, `new` new items and `steps` items in
    /// learning steps. Review `r0` is the most overdue and `r1`, `r2`… less
    /// so; ids say what each item is.
    fn deck(
        scheduler: &Scheduler,
        steps: usize,
        reviews: usize,
        new: usize,
    ) -> Vec<(String, Card)> {
        let mut deck = Vec::new();
        for i in 0..new {
            deck.push((format!("n{i}"), Card::new(i as i64)));
        }
        for i in 0..reviews {
            let learned_at = (10 + i as i64) * DAY;
            let card = scheduler
                .review(&Card::new(0), Rating::Easy, learned_at)
                .card;
            deck.push((format!("r{i}"), card));
        }
        for i in 0..steps {
            let started = NOW - 3_600 + i as i64;
            let card = scheduler.review(&Card::new(0), Rating::Good, started).card;
            assert_eq!(card.phase, Phase::Learning);
            deck.push((format!("s{i}"), card));
        }
        deck
    }

    fn session<'a>(
        deck: &'a [(String, Card)],
        limits: &DailyLimits,
        studied: Studied,
    ) -> Session<&'a str> {
        let items = deck.iter().map(|(id, card)| (id.as_str(), card));
        Scheduler::default().session(items, NOW, QueueOrder::default(), limits, studied)
    }

    fn limits(new_items: u32, reviews: u32) -> DailyLimits {
        DailyLimits {
            new_items,
            reviews,
            new_items_count_as_reviews: false,
            new_item_placement: NewItemPlacement::AfterReviews,
        }
    }

    #[test]
    fn without_limits_a_session_is_the_due_queue() {
        let scheduler = Scheduler::default();
        let deck = deck(&scheduler, 2, 5, 3);
        let items = || deck.iter().map(|(id, card)| (id.as_str(), card));
        let unlimited = session(&deck, &limits(u32::MAX, u32::MAX), Studied::default());
        assert_eq!(
            unlimited.queue,
            scheduler.due_queue(items(), NOW, QueueOrder::default())
        );
        assert_eq!(
            (unlimited.steps, unlimited.reviews, unlimited.new_items),
            (2, 5, 3)
        );
        assert_eq!(
            (unlimited.reviews_held_back, unlimited.new_items_held_back),
            (0, 0)
        );
    }

    #[test]
    fn limits_keep_the_riskiest_reviews_and_the_first_new_items() {
        let deck = deck(&Scheduler::default(), 0, 5, 4);
        let limited = session(&deck, &limits(2, 3), Studied::default());
        assert_eq!(limited.queue, ["r0", "r1", "r2", "n0", "n1"]);
        assert_eq!((limited.reviews, limited.new_items), (3, 2));
        assert_eq!(
            (limited.reviews_held_back, limited.new_items_held_back),
            (2, 2)
        );
    }

    #[test]
    fn steps_are_never_held_back() {
        let deck = deck(&Scheduler::default(), 3, 2, 2);
        let limited = session(&deck, &limits(0, 0), Studied::default());
        assert_eq!(limited.queue, ["s0", "s1", "s2"]);
        assert_eq!(
            (limited.steps, limited.reviews, limited.new_items),
            (3, 0, 0)
        );
    }

    #[test]
    fn what_was_studied_today_counts_against_the_limits() {
        let deck = deck(&Scheduler::default(), 0, 5, 5);
        let studied = Studied {
            new_items: 3,
            reviews: 8,
        };
        let limited = session(&deck, &limits(4, 10), studied);
        assert_eq!(limited.queue, ["r0", "r1", "n0"]);
        // Studying more than the limit leaves nothing, not a negative count.
        let over = Studied {
            new_items: 9,
            reviews: 99,
        };
        assert!(session(&deck, &limits(4, 10), over).queue.is_empty());
    }

    #[test]
    fn new_items_counting_as_reviews_pause_behind_a_backlog() {
        let deck = deck(&Scheduler::default(), 0, 6, 4);
        let counted = |new_items, reviews, studied| {
            let limits = DailyLimits {
                new_items_count_as_reviews: true,
                ..limits(new_items, reviews)
            };
            session(&deck, &limits, studied)
        };
        // The backlog fills the day: no new items.
        let backlog = counted(4, 5, Studied::default());
        assert_eq!((backlog.reviews, backlog.new_items), (5, 0));
        assert_eq!(
            (backlog.reviews_held_back, backlog.new_items_held_back),
            (1, 4)
        );
        // Room for all six reviews and two of the new items.
        let room = counted(4, 8, Studied::default());
        assert_eq!((room.reviews, room.new_items), (6, 2));
        // New items already introduced today used up review room too.
        let later = counted(
            4,
            8,
            Studied {
                new_items: 2,
                reviews: 3,
            },
        );
        assert_eq!((later.reviews, later.new_items), (3, 0));
    }

    #[test]
    fn new_items_are_placed_where_asked() {
        let deck = deck(&Scheduler::default(), 1, 6, 2);
        let placed = |new_item_placement| {
            let limits = DailyLimits {
                new_item_placement,
                ..limits(u32::MAX, u32::MAX)
            };
            session(&deck, &limits, Studied::default()).queue
        };
        assert_eq!(
            placed(NewItemPlacement::AfterReviews),
            ["s0", "r0", "r1", "r2", "r3", "r4", "r5", "n0", "n1"]
        );
        assert_eq!(
            placed(NewItemPlacement::Spread),
            ["s0", "r0", "r1", "n0", "r2", "r3", "n1", "r4", "r5"]
        );
        assert_eq!(
            placed(NewItemPlacement::BeforeReviews),
            ["s0", "n0", "n1", "r0", "r1", "r2", "r3", "r4", "r5"]
        );
    }

    #[test]
    fn spreading_handles_more_new_items_than_reviews() {
        let ids = |reviews: usize, new: usize| {
            let reviews = (0..reviews).map(|i| format!("r{i}")).collect();
            let new_items = (0..new).map(|i| format!("n{i}")).collect();
            place(reviews, new_items, NewItemPlacement::Spread).join(" ")
        };
        assert_eq!(ids(2, 5), "n0 n1 r0 n2 n3 n4 r1");
        assert_eq!(ids(0, 2), "n0 n1");
        assert_eq!(ids(3, 0), "r0 r1 r2");
        assert_eq!(ids(4, 1), "r0 r1 n0 r2 r3");
    }

    #[test]
    fn studied_counts_todays_introductions_and_reviews_from_logs() {
        let scheduler = Scheduler::default();
        let start_of_day = NOW - 3_600;
        let mut logs = Vec::new();
        // Yesterday: one introduction, which must not count.
        let old = scheduler.review(&Card::new(0), Rating::Easy, start_of_day - 1);
        logs.push(old.log);
        // Today: a review of that item, and a new item taken through a step.
        logs.push(
            scheduler
                .review(&old.card, Rating::Good, start_of_day + 20 * DAY)
                .log,
        );
        let introduced = scheduler.review(&Card::new(0), Rating::Good, start_of_day);
        logs.push(introduced.log);
        logs.push(
            scheduler
                .review(&introduced.card, Rating::Good, start_of_day + 600)
                .log,
        );

        assert_eq!(
            Studied::since(&logs, start_of_day),
            Studied {
                new_items: 1,
                reviews: 1
            }
        );
        assert_eq!(
            Studied::since(&logs, start_of_day + 30 * DAY),
            Studied::default()
        );
    }
}
