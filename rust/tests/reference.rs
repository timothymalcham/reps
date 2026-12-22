//! Checks the engine against vectors produced by the Python FSRS reference
//! implementation (`fsrs` 6.3.4, fuzzing disabled).
//!
//! Each step is `(rating, reviewed_at, stability, difficulty, due, phase)`
//! with times in seconds from an arbitrary origin. Reviews in the long
//! interval phase fall a whole number of days after the previous review,
//! because the reference truncates elapsed time to whole days where this
//! crate uses the exact elapsed time.

use reps::{Card, Config, Phase, Rating, Retention, Scheduler};

type Step = (u8, i64, f64, f64, i64, Phase);

fn check(scheduler: &Scheduler, steps: &[Step]) {
    let mut card = Card::new(0);
    for (i, &(rating, at, stability, difficulty, due, phase)) in steps.iter().enumerate() {
        let rating = Rating::ALL[usize::from(rating) - 1];
        card = scheduler.review(&card, rating, at).card;
        let memory = card.memory.unwrap();
        let close = |a: f64, b: f64| (a - b).abs() <= 1e-9 * b.abs().max(1.0);
        assert!(
            close(memory.stability, stability),
            "step {i}: stability {} != {stability}",
            memory.stability
        );
        assert!(
            close(memory.difficulty, difficulty),
            "step {i}: difficulty {} != {difficulty}",
            memory.difficulty
        );
        assert_eq!((card.due, card.phase), (due, phase), "step {i}");
    }
}

#[test]
fn default_config() {
    check(&Scheduler::default(), DEFAULT);
}

#[test]
fn no_steps_lower_retention_capped_interval() {
    let config = Config {
        desired_retention: Retention::new(0.85).unwrap(),
        learning_steps: vec![],
        relearning_steps: vec![],
        maximum_interval_days: 180,
    };
    check(&Scheduler::new(config).unwrap(), NO_STEPS);
}

#[test]
fn same_day_reviews() {
    let config = Config {
        desired_retention: Retention::new(0.95).unwrap(),
        ..Config::default()
    };
    check(&Scheduler::new(config).unwrap(), SAME_DAY);
}

#[test]
fn three_learning_steps_two_relearning_steps() {
    let config = Config {
        learning_steps: vec![60, 300, 3600],
        relearning_steps: vec![120, 1200],
        ..Config::default()
    };
    check(&Scheduler::new(config).unwrap(), THREE_STEPS);
}

#[rustfmt::skip]
#[allow(clippy::excessive_precision)]
mod vectors {
    use super::{Phase, Step};

    pub const DEFAULT: &[Step] = &[
        (3, 0, 2.3065, 2.118103970459016, 600, Phase::Learning),
        (3, 600, 2.3065, 2.111214235785395, 173400, Phase::Review),
        (3, 173400, 10.971048263078135, 2.1043313908464483, 1123800, Phase::Review),
        (3, 1123800, 46.316858440073425, 2.0974554287524403, 5098200, Phase::Review),
        (2, 5098200, 116.48998898113136, 4.739151024325689, 15120600, Phase::Review),
        (4, 15120600, 448.6004029866601, 2.966448821514439, 53914200, Phase::Review),
        (1, 53914200, 6.517072673000126, 7.67334792507665, 53914800, Phase::Relearning),
        (1, 53914800, 2.045340161773879, 9.220473653503642, 53915400, Phase::Relearning),
        (3, 53915400, 2.0502382281263505, 9.206481549146977, 54088200, Phase::Review),
        (3, 54088200, 3.7770287319243843, 9.192503436894668, 54433800, Phase::Review),
        (3, 88648200, 21.67539200483945, 9.178539302754611, 90549000, Phase::Review),
        (4, 88821000, 24.732521688298956, 8.889273787100532, 90981000, Phase::Review),
        (1, 90981000, 2.0655564530276473, 9.620140216055031, 90981600, Phase::Relearning),
        (2, 90981600, 2.0655564530276473, 9.733059743248235, 90982500, Phase::Relearning),
        (3, 90982500, 2.069163380013641, 9.718555052801825, 91155300, Phase::Review),
    ];
    pub const NO_STEPS: &[Step] = &[
        (1, 0, 0.212, 6.4133, 86400, Phase::Review),
        (2, 86400, 1.219217274379578, 7.604209769076838, 259200, Phase::Review),
        (3, 345600, 5.051299363917064, 7.5918339286046, 1209600, Phase::Review),
        (4, 518400, 11.460355556004654, 6.772365417380022, 2419200, Phase::Review),
        (1, 3974400, 1.7397537920223278, 8.924326829904814, 4233600, Phase::Review),
        (3, 4060800, 2.9054425609808217, 8.910630872371748, 4579200, Phase::Review),
        (3, 12700800, 16.075473876960604, 8.896948610796214, 15379200, Phase::Review),
        (4, 15379200, 49.17778461904523, 8.513588608015883, 23500800, Phase::Review),
        (4, 23500800, 148.02652214334393, 8.002127556882495, 39052800, Phase::Review),
        (4, 39052800, 371.2813552480956, 7.319760056545313, 54604800, Phase::Review),
    ];
    pub const SAME_DAY: &[Step] = &[
        (4, 0, 8.2956, 1.0, 259200, Phase::Review),
        (3, 3600, 8.2956, 1.0, 262800, Phase::Review),
        (1, 10800, 2.5625081682260777, 7.0269895692968385, 11400, Phase::Relearning),
        (2, 11100, 2.5625081682260777, 8.011605503110008, 12000, Phase::Relearning),
        (3, 12000, 2.5625081682260777, 7.998822266903736, 98400, Phase::Review),
        (4, 444000, 12.860047131260414, 7.315350292682166, 876000, Phase::Review),
        (2, 444060, 12.860047131260414, 8.203032788902897, 876060, Phase::Review),
    ];
    pub const THREE_STEPS: &[Step] = &[
        (2, 0, 1.2931, 5.112170705601056, 180, Phase::Learning),
        (2, 180, 1.2931, 6.7404595108297, 360, Phase::Learning),
        (3, 360, 1.3358997622047517, 6.728947420615708, 660, Phase::Learning),
        (1, 660, 0.4653455794121078, 8.91005562961076, 720, Phase::Learning),
        (3, 720, 0.5141893917269943, 8.896373943277986, 1020, Phase::Learning),
        (3, 1020, 0.5644407567228666, 8.882705938631545, 4620, Phase::Learning),
        (3, 4620, 0.6158132524249088, 8.869051601989751, 91020, Phase::Review),
        (3, 91020, 1.6783173139017662, 8.8554109196846, 263820, Phase::Review),
        (1, 263820, 0.4617663285128619, 9.609009721802911, 263940, Phase::Relearning),
        (2, 263940, 0.4617663285128619, 9.725670802482645, 264600, Phase::Relearning),
        (3, 264600, 0.5104937512700394, 9.711173500976999, 265800, Phase::Relearning),
        (3, 265800, 0.5606499837625994, 9.69669069677286, 352200, Phase::Review),
        (3, 352200, 1.197821185674596, 9.682222375372925, 438600, Phase::Review),
    ];
}

use vectors::*;
