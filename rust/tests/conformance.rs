//! Runs the shared conformance vectors in `../vectors`, which every language
//! implementation of this engine must pass. `vectors/README.md` describes
//! the format.
//!
//! `scheduler-reference.json` comes from the Python FSRS reference and is
//! never written from here. `scheduler-canonical.json` covers behaviour the
//! reference does not have; after a deliberate behaviour change, regenerate
//! its expectations with
//!
//! ```text
//! REPS_BLESS_VECTORS=1 cargo test --test conformance
//! ```
//!
//! and review the diff.

use std::path::PathBuf;

use reps::{Card, Config, DayBoundary, Fsrs, Phase, Rating, Retention, Reviewed, Scheduler};
use serde_json::{json, Map, Value};

/// Relative tolerance for stability, difficulty, elapsed days and
/// retrievability. Everything else is compared exactly.
const TOLERANCE: f64 = 1e-9;

fn path(file: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../vectors")
        .join(file)
}

fn load(file: &str) -> Value {
    let text = std::fs::read_to_string(path(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
    let document: Value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{file}: {e}"));
    assert_eq!(document["format"], 1, "{file}: unknown format");
    document
}

fn integers(value: &Value) -> Vec<i64> {
    let values = value.as_array().expect("an array of integers");
    values.iter().map(|v| v.as_i64().unwrap()).collect()
}

fn retention(value: &Value) -> Retention {
    Retention::new(value.as_f64().unwrap()).unwrap()
}

fn scheduler(scenario: &Value) -> Scheduler {
    let config = &scenario["config"];
    let config = Config {
        desired_retention: retention(&config["desired_retention"]),
        learning_steps: integers(&config["learning_steps"]),
        relearning_steps: integers(&config["relearning_steps"]),
        maximum_interval_days: config["maximum_interval_days"].as_u64().unwrap() as u32,
        // Absent or null means no day boundary.
        day_boundary: config
            .get("day_boundary")
            .and_then(Value::as_object)
            .map(|boundary| DayBoundary {
                utc_offset_secs: boundary["utc_offset_secs"].as_i64().unwrap() as i32,
                rollover_hour: boundary["rollover_hour"].as_u64().unwrap() as u8,
            }),
        fuzz_intervals: config.get("fuzz_intervals") == Some(&Value::Bool(true)),
    };
    let model = match scenario["parameters"].as_array() {
        Some(parameters) => {
            let parameters: Vec<f64> = parameters.iter().map(|v| v.as_f64().unwrap()).collect();
            Fsrs::new(parameters.try_into().expect("21 parameters")).unwrap()
        }
        None => Fsrs::default(),
    };
    Scheduler::with_model(model, config).unwrap()
}

fn new_card(scenario: &Value) -> Card {
    let card = Card::new(scenario["card"]["created_at"].as_i64().unwrap());
    match &scenario["card"]["desired_retention"] {
        Value::Null => card,
        target => card.with_retention(retention(target)),
    }
}

fn rating(review: &Value) -> Rating {
    match review["rating"].as_str().unwrap() {
        "again" => Rating::Again,
        "hard" => Rating::Hard,
        "good" => Rating::Good,
        "easy" => Rating::Easy,
        other => panic!("unknown rating {other}"),
    }
}

fn phase(phase: Phase) -> &'static str {
    match phase {
        Phase::New => "new",
        Phase::Learning => "learning",
        Phase::Review => "review",
        Phase::Relearning => "relearning",
    }
}

/// Everything a review produces, in the vector format.
fn outcome(reviewed: &Reviewed) -> Map<String, Value> {
    let memory = reviewed.card.memory.expect("a reviewed card has memory");
    let outcome = json!({
        "phase": phase(reviewed.card.phase),
        "step": reviewed.card.step,
        "stability": memory.stability,
        "difficulty": memory.difficulty,
        "due": reviewed.card.due,
        "scheduled_secs": reviewed.log.scheduled_secs,
        "lapses": reviewed.card.lapses,
        "elapsed_days": reviewed.log.elapsed_days,
        "retrievability": reviewed.log.retrievability,
    });
    match outcome {
        Value::Object(map) => map,
        _ => unreachable!("json! built an object"),
    }
}

fn matches(expected: &Value, actual: &Value) -> bool {
    match (expected.as_f64(), actual.as_f64()) {
        (Some(e), Some(a)) if expected.is_f64() || actual.is_f64() => {
            (e - a).abs() <= TOLERANCE * e.abs().max(1.0)
        }
        _ => expected == actual,
    }
}

/// Runs every scenario in `file`. With `bless`, rewrites the expectations
/// instead of checking them.
fn run(file: &str, bless: bool) {
    let mut document = load(file);
    for scenario in document["scenarios"].as_array_mut().unwrap() {
        let name = scenario["name"].as_str().unwrap().to_owned();
        let scheduler = scheduler(scenario);
        let new = new_card(scenario);
        let mut card = new;
        let mut history = Vec::new();

        let reviews = scenario["reviews"].as_array_mut().unwrap();
        assert!(!reviews.is_empty(), "{name}: no reviews");
        for (i, review) in reviews.iter_mut().enumerate() {
            let (rating, at) = (rating(review), review["at"].as_i64().unwrap());
            let reviewed = scheduler.review(&card, rating, at);
            let actual = outcome(&reviewed);
            if bless {
                review["expect"] = Value::Object(actual);
            } else {
                let expect = review["expect"].as_object().unwrap_or_else(|| {
                    panic!("{name}, review {i}: no expectations; regenerate the file")
                });
                assert!(!expect.is_empty(), "{name}, review {i}: empty expectations");
                for (field, expected) in expect {
                    let actual = actual
                        .get(field)
                        .unwrap_or_else(|| panic!("{name}, review {i}: unknown field {field}"));
                    assert!(
                        matches(expected, actual),
                        "{name}, review {i}, {field}: expected {expected}, got {actual}"
                    );
                }
            }
            card = reviewed.card;
            history.push((rating, at));
        }

        // Replaying a history gives the same card, whatever order it is
        // supplied in, provided its timestamps are strictly increasing.
        if history.windows(2).all(|pair| pair[0].1 < pair[1].1) {
            assert_eq!(scheduler.replay(new, &history), card, "{name}: replay");
            history.reverse();
            assert_eq!(
                scheduler.replay(new, &history),
                card,
                "{name}: replay, reversed"
            );
        }
    }
    if bless {
        let text = serde_json::to_string_pretty(&document).unwrap() + "\n";
        std::fs::write(path(file), text).unwrap();
    }
}

#[test]
fn reference_vectors() {
    run("scheduler-reference.json", false);
}

#[test]
fn canonical_vectors() {
    let bless = std::env::var_os("REPS_BLESS_VECTORS").is_some();
    run("scheduler-canonical.json", bless);
}
