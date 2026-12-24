//! The `reps` engine behind one function: a JSON request in, a JSON
//! response out.
//!
//! This is the seam other languages bind to. Compiled to WebAssembly it
//! needs no imports and exports three functions (see [`abi`]); a binding
//! writes a request into the module's memory, calls it, and reads the
//! response back. Cards and review logs cross in their stored JSON form,
//! the one `vectors/storage-canonical.json` fixes, so what one language
//! saves another can load.
//!
//! `README.md` lists the operations. [`call`] is the whole interface.

use reps::calibration;
use reps::fit::{self, Outcome};
use reps::grading::{GradingPolicy, Response};
use reps::{
    Card, Config, DailyLimits, DayBoundary, Fsrs, NewItemPlacement, Observation, QueueOrder,
    Rating, Retention, ReviewLog, Reviewed, Scheduler, Simulation, Studied, STORAGE_VERSION,
};
use serde::{Deserialize, Deserializer};
use serde_json::{json, Value};

pub mod abi;

/// Answers one request. The response is `{"ok": ...}` with the result, or
/// `{"error": "..."}` saying why the request was refused. It never panics
/// on a malformed request.
pub fn call(request: &str) -> String {
    let response = match serde_json::from_str::<Request>(request) {
        Ok(request) => match request.answer() {
            Ok(result) => json!({ "ok": result }),
            Err(message) => json!({ "error": message }),
        },
        Err(error) => json!({ "error": error.to_string() }),
    };
    response.to_string()
}

/// Which model and policy a request runs under. Anything left out takes
/// its default.
#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct SchedulerSpec {
    config: ConfigSpec,
    parameters: Option<Vec<f64>>,
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct ConfigSpec {
    desired_retention: Option<Retention>,
    learning_steps: Option<Vec<i64>>,
    relearning_steps: Option<Vec<i64>>,
    maximum_interval_days: Option<u32>,
    day_boundary: Option<DayBoundary>,
    fuzz_intervals: Option<bool>,
}

impl SchedulerSpec {
    fn build(self) -> Result<Scheduler, String> {
        let defaults = Config::default();
        let spec = self.config;
        let config = Config {
            desired_retention: spec.desired_retention.unwrap_or(defaults.desired_retention),
            learning_steps: spec.learning_steps.unwrap_or(defaults.learning_steps),
            relearning_steps: spec.relearning_steps.unwrap_or(defaults.relearning_steps),
            maximum_interval_days: spec
                .maximum_interval_days
                .unwrap_or(defaults.maximum_interval_days),
            day_boundary: spec.day_boundary,
            fuzz_intervals: spec.fuzz_intervals.unwrap_or(defaults.fuzz_intervals),
        };
        Scheduler::with_model(model(self.parameters)?, config).map_err(|e| e.to_string())
    }
}

/// The model for the given parameters, or the default model for none.
fn model(parameters: Option<Vec<f64>>) -> Result<Fsrs, String> {
    let Some(parameters) = parameters else {
        return Ok(Fsrs::default());
    };
    let count = parameters.len();
    let parameters = parameters
        .try_into()
        .map_err(|_| format!("expected {} parameters, got {count}", reps::PARAMETER_COUNT))?;
    Fsrs::new(parameters).map_err(|e| e.to_string())
}

/// One review in a history: a review log, or just its rating and time.
#[derive(Deserialize)]
struct Seen {
    rating: Rating,
    reviewed_at: i64,
}

fn observations(history: Vec<Seen>) -> impl Iterator<Item = Observation> {
    history.into_iter().map(|seen| Observation {
        rating: seen.rating,
        reviewed_at: seen.reviewed_at,
    })
}

#[derive(Deserialize, Default, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum Order {
    #[default]
    LowestRetrievability,
    DueTime,
}

impl From<Order> for QueueOrder {
    fn from(order: Order) -> Self {
        match order {
            Order::LowestRetrievability => QueueOrder::LowestRetrievability,
            Order::DueTime => QueueOrder::DueTime,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Placement {
    AfterReviews,
    Spread,
    BeforeReviews,
}

/// Daily limits as they cross the seam: a limit left out takes its default,
/// and `null` means no limit.
#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Limits {
    #[serde(deserialize_with = "present")]
    new_items: Option<Option<u32>>,
    #[serde(deserialize_with = "present")]
    reviews: Option<Option<u32>>,
    new_items_count_as_reviews: Option<bool>,
    new_item_placement: Option<Placement>,
}

/// Reads a field that is present, so that an explicit `null` can be told
/// from a field left out.
fn present<'de, T, D>(deserializer: D) -> Result<Option<T>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    T::deserialize(deserializer).map(Some)
}

impl From<Limits> for DailyLimits {
    fn from(limits: Limits) -> Self {
        let defaults = DailyLimits::default();
        let limit = |given: Option<Option<u32>>, default| match given {
            None => default,
            Some(None) => u32::MAX,
            Some(Some(limit)) => limit,
        };
        DailyLimits {
            new_items: limit(limits.new_items, defaults.new_items),
            reviews: limit(limits.reviews, defaults.reviews),
            new_items_count_as_reviews: limits
                .new_items_count_as_reviews
                .unwrap_or(defaults.new_items_count_as_reviews),
            new_item_placement: match limits.new_item_placement {
                None => defaults.new_item_placement,
                Some(Placement::AfterReviews) => NewItemPlacement::AfterReviews,
                Some(Placement::Spread) => NewItemPlacement::Spread,
                Some(Placement::BeforeReviews) => NewItemPlacement::BeforeReviews,
            },
        }
    }
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Counts {
    new_items: u32,
    reviews: u32,
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct FitOptions {
    min_reviews: Option<usize>,
    prior_weight: Option<f64>,
}

/// Every operation, named by its `op` field.
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Request {
    Info,
    CardNew {
        now: i64,
        #[serde(default)]
        desired_retention: Option<Retention>,
    },
    CardLoad {
        card: Card,
    },
    CardSetDue {
        card: Card,
        due: i64,
    },
    CardSetRetention {
        card: Card,
        desired_retention: Option<Retention>,
    },
    CardReset {
        card: Card,
        now: i64,
    },
    LogLoad {
        log: ReviewLog,
    },
    LeechAlert {
        card: Card,
        log: ReviewLog,
        threshold: u32,
    },
    Scheduler {
        #[serde(default)]
        scheduler: SchedulerSpec,
    },
    Review {
        #[serde(default)]
        scheduler: SchedulerSpec,
        card: Card,
        rating: Rating,
        now: i64,
    },
    ReviewResponse {
        #[serde(default)]
        scheduler: SchedulerSpec,
        card: Card,
        response: Response,
        #[serde(default)]
        policy: GradingPolicy,
        now: i64,
    },
    Preview {
        #[serde(default)]
        scheduler: SchedulerSpec,
        card: Card,
        now: i64,
    },
    Retrievability {
        #[serde(default)]
        scheduler: SchedulerSpec,
        card: Card,
        at: i64,
    },
    Replay {
        #[serde(default)]
        scheduler: SchedulerSpec,
        card: Card,
        history: Vec<Seen>,
    },
    Reschedule {
        #[serde(default)]
        scheduler: SchedulerSpec,
        card: Card,
    },
    DueQueue {
        #[serde(default)]
        scheduler: SchedulerSpec,
        cards: Vec<Card>,
        now: i64,
        #[serde(default)]
        order: Order,
    },
    Session {
        #[serde(default)]
        scheduler: SchedulerSpec,
        cards: Vec<Card>,
        now: i64,
        #[serde(default)]
        order: Order,
        #[serde(default)]
        limits: Limits,
        #[serde(default)]
        studied: Counts,
    },
    Forecast {
        #[serde(default)]
        scheduler: SchedulerSpec,
        cards: Vec<Card>,
        now: i64,
        days: u32,
        #[serde(default)]
        new_items_per_day: u32,
    },
    CompareRetention {
        #[serde(default)]
        scheduler: SchedulerSpec,
        targets: Vec<Retention>,
        #[serde(default)]
        horizon_days: Option<u32>,
        #[serde(default)]
        items: Option<u32>,
    },
    StudiedSince {
        logs: Vec<ReviewLog>,
        start_of_day: i64,
    },
    StartOfDay {
        day_boundary: DayBoundary,
        at: i64,
    },
    EndOfDay {
        day_boundary: DayBoundary,
        at: i64,
    },
    Grade {
        response: Response,
        #[serde(default)]
        policy: GradingPolicy,
    },
    Predictions {
        #[serde(default)]
        parameters: Option<Vec<f64>>,
        history: Vec<Seen>,
    },
    LogLoss {
        predictions: Vec<(f64, bool)>,
    },
    BrierScore {
        predictions: Vec<(f64, bool)>,
    },
    CalibrationCurve {
        predictions: Vec<(f64, bool)>,
        bins: usize,
    },
    Fit {
        histories: Vec<Vec<Seen>>,
        #[serde(default)]
        options: FitOptions,
    },
}

fn reviewed(reviewed: &Reviewed) -> Value {
    json!({ "card": reviewed.card, "log": reviewed.log })
}

impl Request {
    fn answer(self) -> Result<Value, String> {
        Ok(match self {
            Self::Info => json!({
                "version": env!("CARGO_PKG_VERSION"),
                "storage_version": STORAGE_VERSION,
                "default_parameters": Fsrs::DEFAULT_PARAMETERS,
            }),
            Self::CardNew {
                now,
                desired_retention,
            } => json!(Card {
                desired_retention,
                ..Card::new(now)
            }),
            Self::CardLoad { card } => json!(card),
            Self::CardSetDue { card, due } => json!(card.due_at(due)),
            Self::CardSetRetention {
                card,
                desired_retention,
            } => json!(Card {
                desired_retention,
                ..card
            }),
            Self::CardReset { card, now } => json!(card.reset(now)),
            Self::LogLoad { log } => json!(log),
            Self::LeechAlert {
                card,
                log,
                threshold,
            } => json!(Reviewed { card, log }.leech_alert(threshold)),
            Self::Scheduler { scheduler } => {
                let scheduler = scheduler.build()?;
                json!({
                    "config": scheduler.config(),
                    "parameters": scheduler.model().parameters(),
                })
            }
            Self::Review {
                scheduler,
                card,
                rating,
                now,
            } => reviewed(&scheduler.build()?.review(&card, rating, now)),
            Self::ReviewResponse {
                scheduler,
                card,
                response,
                policy,
                now,
            } => reviewed(
                &scheduler
                    .build()?
                    .review_response(&card, &response, &policy, now),
            ),
            Self::Preview {
                scheduler,
                card,
                now,
            } => {
                let preview = scheduler.build()?.preview(&card, now);
                json!({
                    "again": reviewed(&preview.again),
                    "hard": reviewed(&preview.hard),
                    "good": reviewed(&preview.good),
                    "easy": reviewed(&preview.easy),
                })
            }
            Self::Retrievability {
                scheduler,
                card,
                at,
            } => json!(scheduler.build()?.retrievability(&card, at)),
            Self::Replay {
                scheduler,
                card,
                history,
            } => json!(scheduler.build()?.replay(card, observations(history))),
            Self::Reschedule { scheduler, card } => json!(scheduler.build()?.reschedule(&card)),
            Self::DueQueue {
                scheduler,
                cards,
                now,
                order,
            } => {
                let items = cards.iter().enumerate();
                json!(scheduler.build()?.due_queue(items, now, order.into()))
            }
            Self::Session {
                scheduler,
                cards,
                now,
                order,
                limits,
                studied,
            } => {
                let studied = Studied {
                    new_items: studied.new_items,
                    reviews: studied.reviews,
                };
                let session = scheduler.build()?.session(
                    cards.iter().enumerate(),
                    now,
                    order.into(),
                    &limits.into(),
                    studied,
                );
                json!({
                    "queue": session.queue,
                    "steps": session.steps,
                    "reviews": session.reviews,
                    "new_items": session.new_items,
                    "reviews_held_back": session.reviews_held_back,
                    "new_items_held_back": session.new_items_held_back,
                })
            }
            Self::Forecast {
                scheduler,
                cards,
                now,
                days,
                new_items_per_day,
            } => json!(scheduler
                .build()?
                .forecast(&cards, now, days, new_items_per_day)),
            Self::CompareRetention {
                scheduler,
                targets,
                horizon_days,
                items,
            } => {
                let defaults = Simulation::default();
                let simulation = Simulation {
                    horizon_days: horizon_days.unwrap_or(defaults.horizon_days),
                    items: items.unwrap_or(defaults.items),
                };
                json!(scheduler.build()?.compare_retention(&targets, &simulation))
            }
            Self::StudiedSince { logs, start_of_day } => {
                let studied = Studied::since(&logs, start_of_day);
                json!({ "new_items": studied.new_items, "reviews": studied.reviews })
            }
            Self::StartOfDay { day_boundary, at } => json!(day_boundary.start_of_day(at)),
            Self::EndOfDay { day_boundary, at } => json!(day_boundary.end_of_day(at)),
            Self::Grade { response, policy } => json!(policy.grade(&response)),
            Self::Predictions {
                parameters,
                history,
            } => json!(calibration::predictions(
                &model(parameters)?,
                observations(history)
            )),
            Self::LogLoss { predictions } => json!(calibration::log_loss(predictions)),
            Self::BrierScore { predictions } => json!(calibration::brier_score(predictions)),
            Self::CalibrationCurve { predictions, bins } => {
                let curve = calibration::curve(predictions, bins);
                let bin = |bin: &calibration::Bin| {
                    json!({
                        "predicted": bin.predicted,
                        "observed": bin.observed,
                        "count": bin.count,
                    })
                };
                Value::Array(curve.iter().map(bin).collect())
            }
            Self::Fit { histories, options } => {
                let defaults = fit::Options::default();
                let options = fit::Options {
                    min_reviews: options.min_reviews.unwrap_or(defaults.min_reviews),
                    prior_weight: options.prior_weight.unwrap_or(defaults.prior_weight),
                };
                let fitted = fit::fit(histories.into_iter().map(observations), &options);
                json!({
                    "parameters": fitted.model.parameters(),
                    "outcome": match fitted.outcome {
                        Outcome::Fitted => "fitted",
                        Outcome::TooFewReviews => "too_few_reviews",
                    },
                    "reviews": fitted.reviews,
                    "default_loss": fitted.default_loss,
                    "loss": fitted.loss,
                })
            }
        })
    }
}
