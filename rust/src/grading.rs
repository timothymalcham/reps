//! Deriving a [`Rating`] from what the learner observably did.
//!
//! Self-ratings are noisy: a learner who recognises an answer once it is
//! shown tends to report it as easy. Where the app can check the answer
//! itself, grade from correctness, hints and response time instead.

use crate::Rating;

/// What happened during one retrieval attempt.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Response {
    /// Whether the answer was correct.
    pub correct: bool,
    /// Hints revealed before answering.
    pub hints_used: u32,
    /// Seconds from seeing the prompt to answering, if measured.
    pub response_secs: Option<f64>,
}

/// Response-time thresholds for grading. Calibrate them per prompt type:
/// latency depends on the device and on answer length as well as on memory.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct GradingPolicy {
    /// Correct answers at least this fast rate [`Rating::Easy`].
    pub fast_secs: Option<f64>,
    /// Correct answers at least this slow rate [`Rating::Hard`].
    pub slow_secs: Option<f64>,
}

impl GradingPolicy {
    /// Grades a response: wrong is `Again`; correct with a hint or slowly is
    /// `Hard`; correct and fast is `Easy`; otherwise `Good`.
    pub fn grade(&self, response: &Response) -> Rating {
        if !response.correct {
            return Rating::Again;
        }
        let time = response.response_secs;
        let slow = matches!((time, self.slow_secs), (Some(t), Some(limit)) if t >= limit);
        let fast = matches!((time, self.fast_secs), (Some(t), Some(limit)) if t <= limit);
        if response.hints_used > 0 || slow {
            Rating::Hard
        } else if fast {
            Rating::Easy
        } else {
            Rating::Good
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grades_from_correctness_hints_and_latency() {
        let policy = GradingPolicy {
            fast_secs: Some(2.0),
            slow_secs: Some(10.0),
        };
        let r = |correct, hints_used, secs| Response {
            correct,
            hints_used,
            response_secs: secs,
        };
        assert_eq!(policy.grade(&r(false, 0, Some(1.0))), Rating::Again);
        assert_eq!(policy.grade(&r(true, 1, Some(1.0))), Rating::Hard);
        assert_eq!(policy.grade(&r(true, 0, Some(12.0))), Rating::Hard);
        assert_eq!(policy.grade(&r(true, 0, Some(1.5))), Rating::Easy);
        assert_eq!(policy.grade(&r(true, 0, Some(5.0))), Rating::Good);
        assert_eq!(policy.grade(&r(true, 0, None)), Rating::Good);
        assert_eq!(
            GradingPolicy::default().grade(&r(true, 0, Some(0.1))),
            Rating::Good
        );
    }
}
