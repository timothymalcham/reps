//! Interval fuzz: a small, deterministic spread on long intervals, so items
//! reviewed together do not all fall due on the same day.
//!
//! Everything here is integer arithmetic, so every language implementation
//! picks the same day. `vectors/README.md` specifies it for porters.

use crate::card::Card;

/// The inclusive range of days an interval of `days` may be moved to, given
/// the longest interval allowed. Intervals under three days are left alone.
///
/// The spread is one day, plus 15% of the part of the interval between 2.5
/// and 7 days, 10% of the part between 7 and 20, and 5% of the rest: the
/// ranges Anki uses.
pub(crate) fn range(days: i64, maximum_days: i64) -> (i64, i64) {
    if days < 3 {
        return (days, days);
    }
    // Worked in 200ths of a day, the common denominator of the rates.
    let spread = 200
        + 15 * (2 * days - 5).clamp(0, 9)
        + 20 * (days - 7).clamp(0, 13)
        + 10 * (days - 20).max(0);
    // Adding 100 before dividing rounds to the nearest day.
    let longest = ((200 * days + spread + 100) / 200).min(maximum_days);
    let shortest = ((200 * days - spread + 100) / 200).max(2).min(longest);
    (shortest, longest)
}

/// Picks the day within the fuzz range for this review of this card.
///
/// `salt` is the rating's grade for a review and [`RESCHEDULE`] for a
/// reschedule. The choice depends only on the card as it was before and the
/// salt, so a preview shows the interval the review will set, and
/// replaying a history gives the same due times.
pub(crate) fn apply(days: i64, maximum_days: i64, card: &Card, salt: u64, now: i64) -> i64 {
    let (shortest, longest) = range(days, maximum_days);
    if shortest == longest {
        return shortest;
    }
    // A never-reviewed card has little to tell it apart from others created
    // with it, so the time of its first review stands in.
    let fields = [
        card.due as u64,
        card.last_review.unwrap_or(now) as u64,
        u64::from(card.reps),
        u64::from(card.lapses),
        salt,
    ];
    let hash = fields.iter().fold(0, |hash, field| mix(hash ^ field));
    shortest + (hash % (longest - shortest + 1) as u64) as i64
}

/// The salt for [`Scheduler::reschedule`](crate::Scheduler::reschedule),
/// which no rating's grade uses.
pub(crate) const RESCHEDULE: u64 = 0;

/// One step of the SplitMix64 generator.
pub(crate) fn mix(value: u64) -> u64 {
    let mut z = value.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card::Rating;

    const NO_CAP: i64 = 36_500;

    #[test]
    fn short_intervals_are_left_alone() {
        for days in [1, 2] {
            assert_eq!(range(days, NO_CAP), (days, days));
        }
    }

    #[test]
    fn the_range_matches_the_published_spread() {
        // days, shortest, longest: round(days ± spread) worked by hand.
        let expected = [
            (3, 2, 4),       // spread 1.075
            (4, 3, 5),       // 1.225
            (7, 5, 9),       // 1.675
            (10, 8, 12),     // 1.975
            (20, 17, 23),    // 2.975
            (30, 27, 33),    // 3.475
            (100, 93, 107),  // 6.975
            (365, 345, 385), // 20.225
        ];
        for (days, shortest, longest) in expected {
            assert_eq!(range(days, NO_CAP), (shortest, longest), "{days} days");
        }
    }

    #[test]
    fn the_range_respects_the_maximum_interval() {
        assert_eq!(range(100, 100), (93, 100));
        assert_eq!(range(100, 104), (93, 104));
        assert_eq!(range(3, 3), (2, 3));
        let (shortest, longest) = range(i64::from(u32::MAX), i64::from(u32::MAX));
        assert!(shortest < longest && longest == i64::from(u32::MAX));
    }

    #[test]
    fn the_mixer_is_splitmix64() {
        // First outputs of SplitMix64 seeded with 0, from the reference
        // implementation: each is one step from the running state.
        assert_eq!(mix(0), 0xE220_A839_7B1D_CDAF);
        assert_eq!(mix(0x9E37_79B9_7F4A_7C15), 0x6E78_9E6A_A1B9_65F4);
    }

    #[test]
    fn the_pick_is_deterministic_stays_in_range_and_covers_it() {
        let (shortest, longest) = range(30, NO_CAP);
        let mut seen = std::collections::BTreeSet::new();
        for due in 0..500 {
            let card = Card::new(due);
            let picked = apply(30, NO_CAP, &card, Rating::Good as u64, 1_000);
            assert_eq!(picked, apply(30, NO_CAP, &card, Rating::Good as u64, 1_000));
            assert!((shortest..=longest).contains(&picked));
            seen.insert(picked);
        }
        assert_eq!(seen.len() as i64, longest - shortest + 1);
    }
}
