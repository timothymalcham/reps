//! A drop-in spaced repetition engine.
//!
//! `reps` decides *when* something should next be practised. It stores no
//! content and does no I/O: you keep a [`Card`] next to each of your own
//! records (a flashcard, a concept, a quiz question), call [`Scheduler::review`]
//! when the learner practises it, and persist the [`Card`] you get back.
//!
//! The default memory model is FSRS-6 ([`Fsrs`]). It tracks a difficulty and
//! a stability per item, predicts the probability of recall at any moment,
//! and schedules the next review for when that probability falls to a target
//! you choose. The model sits behind the [`MemoryModel`] trait, so it can be
//! replaced without touching scheduling policy.
//!
//! ```
//! use reps::{Card, Rating, Scheduler};
//!
//! let scheduler = Scheduler::default();
//! let now = 1_700_000_000; // Unix seconds
//!
//! let card = Card::new(now);
//! let reviewed = scheduler.review(&card, Rating::Good, now);
//!
//! // Persist `reviewed.card`; append `reviewed.log` to the item's history.
//! assert!(reviewed.card.due > now);
//! assert!(scheduler.retrievability(&reviewed.card, now).unwrap() > 0.99);
//! ```
//!
//! Enable the `serde` feature to serialize every persisted type, and the
//! `fit` feature to fit the model's parameters to a learner's review
//! history (the `fit` module).

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod calibration;
mod card;
mod day;
#[cfg(feature = "fit")]
pub mod fit;
mod forecast;
mod fsrs;
mod fuzz;
pub mod grading;
mod history;
mod model;
mod scheduler;
mod session;
#[cfg(feature = "serde")]
mod storage;
mod tradeoff;

pub use card::{Card, Phase, Rating, Retention, RetentionError, ReviewLog, SECS_PER_DAY};
pub use day::DayBoundary;
pub use forecast::ForecastDay;
pub use fsrs::{Fsrs, ParameterError, PARAMETER_COUNT};
pub use history::Observation;
pub use model::{MemoryModel, MemoryState};
pub use scheduler::{Config, ConfigError, Preview, QueueOrder, Reviewed, Scheduler};
pub use session::{DailyLimits, NewItemPlacement, Session, Studied};
#[cfg(feature = "serde")]
pub use storage::STORAGE_VERSION;
pub use tradeoff::{RetentionOutcome, Simulation};
