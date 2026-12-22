//! Parameter fitting on simulated learners.
//!
//! The app schedules with the default model while the learner's memory
//! follows a different, known FSRS-6 parameter set. Fitting sees only the
//! resulting ratings and times.

#![cfg(feature = "fit")]

use reps::fit::{fit, Fit, Options, Outcome};
use reps::{calibration, Card, Config, Fsrs, MemoryModel, Phase, Rating, ReviewLog, Scheduler};

/// A learner who forgets faster than the population, on a steeper curve.
const FAST_FORGETTER: [f64; 21] = [
    0.08, 0.5, 1.0, 4.0, 7.0, 0.7, 2.5, 0.02, 1.4, 0.25, 1.1, 1.2, 0.08, 0.3, 1.9, 0.5, 2.2, 0.4,
    0.15, 0.1, 0.3,
];

/// SplitMix64.
struct Random(u64);

impl Random {
    /// Uniform in `[0, 1)`.
    fn unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }

    fn pick(&mut self, ratings: [(Rating, f64); 4]) -> Rating {
        let mut u = self.unit();
        for (rating, probability) in ratings {
            if u < probability {
                return rating;
            }
            u -= probability;
        }
        Rating::Good
    }
}

/// Review histories of `items` items, `reviews` reviews each, for a learner
/// whose memory follows `truth` and who studies when the default scheduler
/// says to, give or take.
fn simulate(truth: &Fsrs, items: usize, reviews: usize, seed: u64) -> Vec<Vec<ReviewLog>> {
    let scheduler = Scheduler::default();
    let mut random = Random(seed);
    (0..items)
        .map(|item| {
            let mut now = 1_700_000_000 + item as i64 * 3_600;
            let mut card = Card::new(now);
            let mut memory = None;
            (0..reviews)
                .map(|_| {
                    let elapsed = card.last_review.map(|last| (now - last) as f64 / 86_400.0);
                    let rating = match (memory, elapsed) {
                        (Some(memory), Some(elapsed)) => {
                            if random.unit() < truth.retrievability(&memory, elapsed) {
                                random.pick([
                                    (Rating::Again, 0.0),
                                    (Rating::Hard, 0.15),
                                    (Rating::Good, 0.7),
                                    (Rating::Easy, 0.15),
                                ])
                            } else {
                                Rating::Again
                            }
                        }
                        _ => random.pick([
                            (Rating::Again, 0.2),
                            (Rating::Hard, 0.15),
                            (Rating::Good, 0.55),
                            (Rating::Easy, 0.1),
                        ]),
                    };
                    memory = Some(match (memory, elapsed) {
                        (Some(memory), Some(elapsed)) => truth.next_state(&memory, elapsed, rating),
                        _ => truth.initial_state(rating),
                    });
                    let reviewed = scheduler.review(&card, rating, now);
                    card = reviewed.card;
                    // Short steps are done within minutes; long intervals
                    // slip by up to a few days.
                    let late = match card.phase {
                        Phase::Review => (random.unit().powi(3) * 3.0 * 86_400.0) as i64,
                        _ => (random.unit() * 120.0) as i64,
                    };
                    now = card.due + late;
                    reviewed.log
                })
                .collect()
        })
        .collect()
}

/// Log loss of `model`'s predictions over `histories`, measured the way an
/// app would: replay through a scheduler and score the logs.
fn log_loss(model: &Fsrs, histories: &[Vec<ReviewLog>]) -> f64 {
    let scheduler = Scheduler::with_model(model, Config::default()).unwrap();
    let predictions = histories.iter().flat_map(|history| {
        let mut card = Card::new(history[0].reviewed_at);
        history
            .iter()
            .filter_map(|log| {
                let reviewed = scheduler.review(&card, log.rating, log.reviewed_at);
                card = reviewed.card;
                reviewed.log.prediction()
            })
            .collect::<Vec<_>>()
    });
    calibration::log_loss(predictions).unwrap()
}

/// Largest absolute difference between a parameter and its default.
fn distance_from_defaults(fitted: &Fit) -> f64 {
    fitted
        .model
        .parameters()
        .iter()
        .zip(Fsrs::DEFAULT_PARAMETERS)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f64::max)
}

fn fit_anything(prior_weight: f64) -> Options {
    Options {
        min_reviews: 1,
        prior_weight,
    }
}

#[test]
fn fitting_lowers_held_out_log_loss() {
    let truth = Fsrs::new(FAST_FORGETTER).unwrap();
    let train = simulate(&truth, 300, 12, 1);
    let held_out = simulate(&truth, 1000, 12, 2);

    let fitted = fit(&train, &Options::default());
    assert_eq!(fitted.outcome, Outcome::Fitted);
    assert!(fitted.reviews > 2000, "{}", fitted.reviews);
    assert!(fitted.loss.unwrap() < fitted.default_loss.unwrap());

    let default_loss = log_loss(&Fsrs::default(), &held_out);
    let true_loss = log_loss(&truth, &held_out);
    let fitted_loss = log_loss(&fitted.model, &held_out);
    // The true model is the best any fit could do. Ask for most of the gap.
    assert!(true_loss < default_loss);
    assert!(
        fitted_loss < default_loss - 0.75 * (default_loss - true_loss),
        "default {default_loss}, fitted {fitted_loss}, truth {true_loss}"
    );
}

#[test]
fn reported_losses_are_the_calibration_log_loss() {
    let train = simulate(&Fsrs::new(FAST_FORGETTER).unwrap(), 40, 12, 3);
    let fitted = fit(&train, &Options::default());
    assert_eq!(fitted.outcome, Outcome::Fitted);

    let counted = train
        .iter()
        .flatten()
        .filter(|log| log.prediction().is_some())
        .count();
    assert_eq!(fitted.reviews, counted);
    let close = |a: f64, b: f64| (a - b).abs() < 1e-12;
    assert!(close(
        fitted.default_loss.unwrap(),
        log_loss(&Fsrs::default(), &train)
    ));
    assert!(close(fitted.loss.unwrap(), log_loss(&fitted.model, &train)));
}

#[test]
fn too_few_reviews_return_the_defaults() {
    let truth = Fsrs::new(FAST_FORGETTER).unwrap();
    let train = simulate(&truth, 8, 12, 4);
    let fitted = fit(&train, &Options::default());
    assert!(fitted.reviews > 0 && fitted.reviews < Options::DEFAULT_MIN_REVIEWS);
    assert_eq!(fitted.outcome, Outcome::TooFewReviews);
    assert_eq!(fitted.model, Fsrs::default());
    assert_eq!(fitted.loss, fitted.default_loss);

    let nothing = fit(Vec::<Vec<ReviewLog>>::new(), &fit_anything(1.0));
    assert_eq!(nothing.outcome, Outcome::TooFewReviews);
    assert_eq!((nothing.reviews, nothing.loss), (0, None));
    assert_eq!(nothing.model, Fsrs::default());

    // First reviews and same-day reviews alone give nothing to score.
    let same_day = [
        vec![(Rating::Good, 0), (Rating::Good, 600)],
        vec![(Rating::Again, 5)],
    ];
    assert_eq!(fit(&same_day, &fit_anything(1.0)).reviews, 0);
}

#[test]
fn the_prior_keeps_small_fits_near_the_defaults() {
    let truth = Fsrs::new(FAST_FORGETTER).unwrap();
    let held_out = simulate(&truth, 1000, 12, 2);
    let default_loss = log_loss(&Fsrs::default(), &held_out);

    for seed in 10..15 {
        let train = simulate(&truth, 4, 12, seed);
        let regularised = fit(&train, &fit_anything(1.0));
        let unregularised = fit(&train, &fit_anything(0.0));
        assert_eq!(regularised.outcome, Outcome::Fitted);
        assert!(regularised.reviews < 50);

        // Left to the data, a few dozen reviews send parameters far away
        // and make predictions worse. The prior prevents both.
        let near = distance_from_defaults(&regularised);
        let far = distance_from_defaults(&unregularised);
        assert!(
            near < 1.0 && far > 4.0 * near,
            "seed {seed}: {near} vs {far}"
        );
        assert!(
            log_loss(&regularised.model, &held_out) < default_loss + 0.01,
            "seed {seed}"
        );
        assert!(
            log_loss(&unregularised.model, &held_out) > default_loss + 0.02,
            "seed {seed}"
        );
    }

    // More data moves the fit further.
    let small = fit(simulate(&truth, 4, 12, 10), &fit_anything(1.0));
    let large = fit(simulate(&truth, 1000, 12, 10), &fit_anything(1.0));
    assert!(distance_from_defaults(&large) > 2.0 * distance_from_defaults(&small));
}

#[test]
fn fitted_parameters_are_always_valid() {
    let extreme_low = Fsrs::new([
        0.001, 0.001, 0.001, 0.001, 1.0, 0.001, 0.001, 0.001, 0.0, 0.0, 0.001, 0.001, 0.001, 0.001,
        0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.1,
    ])
    .unwrap();
    let extreme_high = Fsrs::new([
        100.0, 100.0, 100.0, 100.0, 10.0, 4.0, 4.0, 0.75, 4.5, 0.8, 3.5, 5.0, 0.25, 0.9, 4.0, 1.0,
        6.0, 2.0, 2.0, 0.8, 0.8,
    ])
    .unwrap();
    let day = 86_400;
    let every = |rating: Rating, gap: i64| -> Vec<Vec<(Rating, i64)>> {
        (0..12)
            .map(|item| (0..10).map(|i| (rating, item + i * gap)).collect())
            .collect()
    };
    let mut datasets: Vec<Vec<Vec<(Rating, i64)>>> = vec![
        every(Rating::Again, day),
        every(Rating::Easy, day),
        every(Rating::Good, 3_650 * day),
        every(Rating::Hard, day - 1),
        // Unordered, repeated and extreme timestamps.
        vec![
            vec![
                (Rating::Good, i64::MAX),
                (Rating::Again, i64::MIN),
                (Rating::Good, 0),
            ],
            vec![
                (Rating::Easy, 5),
                (Rating::Easy, 5),
                (Rating::Again, 5 + day),
            ],
            vec![],
        ],
    ];
    for (truth, seed) in [
        (&extreme_low, 20),
        (&extreme_high, 21),
        (&Fsrs::default(), 22),
    ] {
        let logs = simulate(truth, 15, 10, seed);
        datasets.push(
            logs.iter()
                .map(|history| {
                    history
                        .iter()
                        .map(|log| (log.rating, log.reviewed_at))
                        .collect()
                })
                .collect(),
        );
    }

    for (i, dataset) in datasets.iter().enumerate() {
        for prior_weight in [0.0, 1.0, f64::NAN, f64::INFINITY] {
            let fitted = fit(dataset, &fit_anything(prior_weight));
            assert_eq!(
                Fsrs::new(*fitted.model.parameters()).as_ref(),
                Ok(&fitted.model),
                "dataset {i}, prior weight {prior_weight}"
            );
            if fitted.reviews > 0 {
                let (loss, default_loss) = (fitted.loss.unwrap(), fitted.default_loss.unwrap());
                assert!(loss.is_finite(), "dataset {i}, prior weight {prior_weight}");
                // Only an unregularised fit is certain not to score worse
                // on its own data.
                if prior_weight <= 0.0 {
                    assert!(loss <= default_loss, "dataset {i}");
                }
            }
        }
    }
}

#[test]
fn logs_and_pairs_in_any_order_fit_the_same() {
    let logs = simulate(&Fsrs::new(FAST_FORGETTER).unwrap(), 30, 12, 5);
    let reversed_pairs: Vec<Vec<(Rating, i64)>> = logs
        .iter()
        .map(|history| {
            history
                .iter()
                .rev()
                .map(|log| (log.rating, log.reviewed_at))
                .collect()
        })
        .collect();
    let from_logs = fit(&logs, &Options::default());
    assert_eq!(from_logs.outcome, Outcome::Fitted);
    assert_eq!(from_logs, fit(reversed_pairs, &Options::default()));
    assert_eq!(from_logs, fit(logs, &Options::default()));
}
