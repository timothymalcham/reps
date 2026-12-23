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

use reps::{
    Card, Config, DailyLimits, DayBoundary, Fsrs, MemoryState, NewItemPlacement, Phase, QueueOrder,
    Rating, Retention, Reviewed, Scheduler, Studied,
};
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

/// The card fields a manual operation can change, in the vector format.
fn card_state(card: &Card) -> Map<String, Value> {
    let state = json!({
        "phase": phase(card.phase),
        "step": card.step,
        "stability": card.memory.map(|memory| memory.stability),
        "difficulty": card.memory.map(|memory| memory.difficulty),
        "due": card.due,
        "lapses": card.lapses,
    });
    match state {
        Value::Object(map) => map,
        _ => unreachable!("json! built an object"),
    }
}

/// Applies a manual operation to the card.
fn operate(scheduler: &Scheduler, card: Card, operation: &Value) -> Card {
    match operation["operation"].as_str().unwrap() {
        "set_due" => card.due_at(operation["due"].as_i64().unwrap()),
        "reset" => card.reset(operation["at"].as_i64().unwrap()),
        "set_retention" => Card {
            desired_retention: match &operation["desired_retention"] {
                Value::Null => None,
                target => Some(retention(target)),
            },
            ..card
        },
        "reschedule" => scheduler.reschedule(&card),
        other => panic!("unknown operation {other}"),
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
        let mut manual = false;

        let reviews = scenario["reviews"].as_array_mut().unwrap();
        assert!(!reviews.is_empty(), "{name}: no reviews");
        for (i, review) in reviews.iter_mut().enumerate() {
            // A step is a review, or a manual operation on the card.
            let (next, actual) = if review.get("operation").is_some() {
                manual = true;
                let next = operate(&scheduler, card, review);
                (next, card_state(&next))
            } else {
                let (rating, at) = (rating(review), review["at"].as_i64().unwrap());
                let reviewed = scheduler.review(&card, rating, at);
                history.push((rating, at));
                (reviewed.card, outcome(&reviewed))
            };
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
            card = next;
        }

        // Replaying a history gives the same card, whatever order it is
        // supplied in, provided its timestamps are strictly increasing and
        // nothing but reviews happened to the card.
        if !manual && history.windows(2).all(|pair| pair[0].1 < pair[1].1) {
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

fn limit(value: &Value) -> u32 {
    // `null` means no limit.
    value.as_u64().map_or(u32::MAX, |limit| limit as u32)
}

fn count(value: &Value) -> u32 {
    value.as_u64().expect("a count") as u32
}

fn session_card(card: &Value) -> Card {
    let memory = card["stability"].as_f64().map(|stability| MemoryState {
        stability,
        difficulty: card["difficulty"].as_f64().unwrap(),
    });
    Card {
        phase: match card["phase"].as_str().unwrap() {
            "new" => Phase::New,
            "learning" => Phase::Learning,
            "review" => Phase::Review,
            "relearning" => Phase::Relearning,
            other => panic!("unknown phase {other}"),
        },
        step: count(&card["step"]),
        memory,
        due: card["due"].as_i64().unwrap(),
        last_review: card["last_review"].as_i64(),
        ..Card::new(0)
    }
}

/// Runs the session vectors: one deck, many limits. With `bless`, rewrites
/// the expectations instead of checking them.
fn run_sessions(file: &str, bless: bool) {
    let mut document = load(file);
    let now = document["now"].as_i64().unwrap();
    let deck: Vec<(String, Card)> = document["cards"]
        .as_array()
        .unwrap()
        .iter()
        .map(|card| (card["id"].as_str().unwrap().to_owned(), session_card(card)))
        .collect();
    let scheduler = Scheduler::default();

    for scenario in document["scenarios"].as_array_mut().unwrap() {
        let name = scenario["name"].as_str().unwrap().to_owned();
        let limits = &scenario["limits"];
        let limits = DailyLimits {
            new_items: limit(&limits["new_items"]),
            reviews: limit(&limits["reviews"]),
            new_items_count_as_reviews: limits["new_items_count_as_reviews"].as_bool().unwrap(),
            new_item_placement: match limits["new_item_placement"].as_str().unwrap() {
                "after_reviews" => NewItemPlacement::AfterReviews,
                "spread" => NewItemPlacement::Spread,
                "before_reviews" => NewItemPlacement::BeforeReviews,
                other => panic!("unknown placement {other}"),
            },
        };
        let studied = Studied {
            new_items: count(&scenario["studied"]["new_items"]),
            reviews: count(&scenario["studied"]["reviews"]),
        };
        let order = match scenario["order"].as_str().unwrap() {
            "lowest_retrievability" => QueueOrder::LowestRetrievability,
            "due_time" => QueueOrder::DueTime,
            other => panic!("unknown order {other}"),
        };
        let items = deck.iter().map(|(id, card)| (id.as_str(), card));
        let session = scheduler.session(items, now, order, &limits, studied);
        let actual = json!({
            "queue": session.queue,
            "steps": session.steps,
            "reviews": session.reviews,
            "new_items": session.new_items,
            "reviews_held_back": session.reviews_held_back,
            "new_items_held_back": session.new_items_held_back,
        });
        if bless {
            scenario["expect"] = actual;
        } else {
            assert_eq!(scenario["expect"], actual, "{name}");
        }
    }
    if bless {
        let text = serde_json::to_string_pretty(&document).unwrap() + "\n";
        std::fs::write(path(file), text).unwrap();
    }
}

/// Runs the forecast vectors: one deck, many horizons and policies.
fn run_forecasts(file: &str, bless: bool) {
    let mut document = load(file);
    let now = document["now"].as_i64().unwrap();
    let cards: Vec<Card> = document["cards"]
        .as_array()
        .unwrap()
        .iter()
        .map(session_card)
        .collect();

    for scenario in document["scenarios"].as_array_mut().unwrap() {
        let name = scenario["name"].as_str().unwrap().to_owned();
        let (days, new_items) = (
            count(&scenario["days"]),
            count(&scenario["new_items_per_day"]),
        );
        let forecast = scheduler(scenario).forecast(&cards, now, days, new_items);
        let actual: Vec<Value> = forecast
            .iter()
            .map(|day| {
                json!({
                    "start": day.start,
                    "new_items": day.new_items,
                    "steps": day.steps,
                    "reviews": day.reviews,
                    "expected_forgotten": day.expected_forgotten,
                })
            })
            .collect();
        if bless {
            scenario["expect"] = Value::Array(actual);
            continue;
        }
        let expect = scenario["expect"].as_array().expect("expectations");
        assert_eq!(expect.len(), actual.len(), "{name}: number of days");
        for (day, (expected, actual)) in expect.iter().zip(&actual).enumerate() {
            for (field, expected) in expected.as_object().unwrap() {
                assert!(
                    matches(expected, &actual[field]),
                    "{name}, day {day}, {field}: expected {expected}, got {}",
                    actual[field]
                );
            }
        }
    }
    if bless {
        let text = serde_json::to_string_pretty(&document).unwrap() + "\n";
        std::fs::write(path(file), text).unwrap();
    }
}

fn bless() -> bool {
    std::env::var_os("REPS_BLESS_VECTORS").is_some()
}

#[test]
fn reference_vectors() {
    run("scheduler-reference.json", false);
}

#[test]
fn canonical_vectors() {
    run("scheduler-canonical.json", bless());
}

#[test]
fn session_vectors() {
    run_sessions("session-canonical.json", bless());
}

#[test]
fn forecast_vectors() {
    run_forecasts("forecast-canonical.json", bless());
}
