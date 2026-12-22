//! The learner's day: where one study day ends and the next begins.

use crate::card::SECS_PER_DAY;

const SECS_PER_HOUR: i64 = 3_600;

/// When the learner's day starts.
///
/// With a boundary configured, a long interval of `n` days falls due at the
/// start of the learner's day `n` days after the day of the review, rather
/// than exactly `n × 24` hours later. An item reviewed at 9pm with a 3-day
/// interval is then due from the start of the third day, so a morning
/// session picks it up along with everything else due that day.
///
/// Reviews made after midnight but before the rollover hour belong to the
/// previous day. Pick an hour when the learner is asleep: a one-day interval
/// set shortly before the rollover falls due shortly after it.
///
/// The engine has no time-zone database. `utc_offset_secs` is the learner's
/// current offset from UTC; across a daylight-saving change the boundary
/// moves by an hour for due times already stored, which a night-time
/// rollover makes harmless. Rebuild the scheduler when the offset changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct DayBoundary {
    /// The learner's local time minus UTC, in seconds: `-18_000` for UTC−5.
    /// Must be within a day either way.
    pub utc_offset_secs: i32,
    /// Local hour at which a new day starts, 0 to 23. Zero is midnight.
    pub rollover_hour: u8,
}

impl DayBoundary {
    /// The start of the learner's day containing `at`.
    pub fn start_of_day(&self, at: i64) -> i64 {
        let shift = i64::from(self.utc_offset_secs) - i64::from(self.rollover_hour) * SECS_PER_HOUR;
        let into_day = at.saturating_add(shift).rem_euclid(SECS_PER_DAY);
        at.saturating_sub(into_day)
    }

    /// The end of the learner's day containing `at`, which is the start of
    /// the next. Items with `due` before this are due today.
    pub fn end_of_day(&self, at: i64) -> i64 {
        self.start_of_day(at).saturating_add(SECS_PER_DAY)
    }

    pub(crate) fn is_valid(&self) -> bool {
        self.rollover_hour < 24 && i64::from(self.utc_offset_secs).abs() < SECS_PER_DAY
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = SECS_PER_HOUR;
    const DAY: i64 = SECS_PER_DAY;

    #[test]
    fn utc_midnight_days_are_whole_multiples_of_a_day() {
        let utc = DayBoundary {
            utc_offset_secs: 0,
            rollover_hour: 0,
        };
        assert_eq!(utc.start_of_day(0), 0);
        assert_eq!(utc.start_of_day(DAY - 1), 0);
        assert_eq!(utc.start_of_day(DAY), DAY);
        assert_eq!(utc.start_of_day(-1), -DAY);
        assert_eq!(utc.end_of_day(5 * DAY + 17), 6 * DAY);
    }

    #[test]
    fn the_day_starts_at_the_rollover_hour_in_local_time() {
        // UTC-5, days start at 4am local, which is 9am UTC.
        let boundary = DayBoundary {
            utc_offset_secs: -5 * HOUR as i32,
            rollover_hour: 4,
        };
        let nine_utc = 10 * DAY + 9 * HOUR;
        assert_eq!(boundary.start_of_day(nine_utc), nine_utc);
        assert_eq!(boundary.start_of_day(nine_utc + 23 * HOUR + 3599), nine_utc);
        // 3:59am local still belongs to the previous day.
        assert_eq!(boundary.start_of_day(nine_utc - 60), nine_utc - DAY);
        assert_eq!(boundary.end_of_day(nine_utc - 60), nine_utc);

        // UTC+9, days start at local midnight, which is 3pm UTC the day before.
        let tokyo = DayBoundary {
            utc_offset_secs: 9 * HOUR as i32,
            rollover_hour: 0,
        };
        assert_eq!(tokyo.start_of_day(10 * DAY), 9 * DAY + 15 * HOUR);
    }

    #[test]
    fn extreme_timestamps_do_not_overflow() {
        let boundary = DayBoundary {
            utc_offset_secs: 86_399,
            rollover_hour: 23,
        };
        for at in [i64::MIN, i64::MIN + 1, -1, 0, i64::MAX - 1, i64::MAX] {
            assert!(boundary.start_of_day(at) <= at);
            assert!(boundary.end_of_day(at) >= boundary.start_of_day(at));
        }
    }

    #[test]
    fn only_real_hours_and_offsets_are_valid() {
        let valid = |utc_offset_secs, rollover_hour| {
            DayBoundary {
                utc_offset_secs,
                rollover_hour,
            }
            .is_valid()
        };
        assert!(valid(0, 0) && valid(-43_200, 23) && valid(50_400, 4));
        assert!(!valid(0, 24) && !valid(86_400, 0) && !valid(-86_400, 0));
    }
}
