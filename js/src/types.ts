// The engine's data. Field names are the ones the engine stores, so a card
// or a log written by any implementation of the engine can be read by any
// other. All times are whole Unix seconds; durations are in seconds unless
// the name says days.

/** A self-reported or inferred review outcome, worst to best. */
export type Rating = "again" | "hard" | "good" | "easy";

/** Where an item is in its life cycle. */
export type Phase = "new" | "learning" | "review" | "relearning";

/** What the memory model tracks for one item. */
export interface MemoryState {
  /** Days for predicted recall to fall to 90%. */
  stability: number;
  /** How hard the item is to strengthen, from 1 (easiest) to 10 (hardest). */
  difficulty: number;
}

/**
 * Everything the engine needs to persist about one item for one learner.
 * It holds no content and no identity: store it next to your own record.
 * Treat it as opaque and immutable; every operation returns a new one.
 */
export interface Card {
  /** Version of this stored form. */
  version: number;
  phase: Phase;
  /** Position in the learning or relearning steps. */
  step: number;
  /** `null` until the first review. */
  memory: MemoryState | null;
  /** When the item is next due. */
  due: number;
  /** When the item was last reviewed, or `null` if never. */
  last_review: number | null;
  /** Reviews so far. */
  reps: number;
  /** Times forgotten at a long-interval review. */
  lapses: number;
  /** The item's own retention target, or `null` to use the scheduler's. */
  desired_retention: number | null;
}

/** What the learner observably did in one retrieval attempt. */
export interface ReviewResponse {
  correct: boolean;
  /** Hints revealed before answering. */
  hints_used: number;
  /** Seconds from seeing the prompt to answering, if measured. */
  response_secs: number | null;
}

/**
 * Response-time thresholds for grading a {@link ReviewResponse}. Calibrate
 * them per prompt type.
 */
export interface GradingPolicy {
  /** Correct answers at least this fast rate `easy`. */
  fast_secs?: number | null;
  /** Correct answers at least this slow rate `hard`. */
  slow_secs?: number | null;
}

/**
 * A record of one review. Persist these: they are the raw data for fitting
 * model parameters, measuring calibration, and replaying.
 */
export interface ReviewLog {
  /** Version of this stored form. */
  version: number;
  rating: Rating;
  reviewed_at: number;
  /** Days since the previous review; `null` for the first. */
  elapsed_days: number | null;
  /** Predicted recall just before this review; `null` for the first. */
  retrievability: number | null;
  /** The item's phase before this review. */
  phase: Phase;
  /** Seconds from this review to the new due time. */
  scheduled_secs: number;
  /** The retention target this review was scheduled under. */
  desired_retention: number;
  /** What the learner did, when the review was graded from a response. */
  response: ReviewResponse | null;
}

/** One review in a history: a {@link ReviewLog}, or just these two fields. */
export interface Observation {
  rating: Rating;
  reviewed_at: number;
}

/** A card after a review, and the log of that review. */
export interface Reviewed {
  card: Card;
  log: ReviewLog;
}

/** The outcome of each rating. */
export type Preview = Record<Rating, Reviewed>;

/** When the learner's day starts. The engine has no time-zone database. */
export interface DayBoundary {
  /** The learner's local time minus UTC, in seconds: `-18000` for UTC−5. */
  utc_offset_secs: number;
  /** Local hour at which a new day starts, 0 to 23. */
  rollover_hour: number;
}

/** Scheduling policy. */
export interface Config {
  /** Target probability of recall when a review falls due; 0.9 by default. */
  desired_retention: number;
  /** Delays, in seconds, before each learning step of a new item. */
  learning_steps: number[];
  /** Delays, in seconds, before each relearning step of a forgotten item. */
  relearning_steps: number[];
  /** Longest interval the scheduler will set, in days. */
  maximum_interval_days: number;
  /** With one set, long intervals fall due at the start of the learner's day. */
  day_boundary: DayBoundary | null;
  /** Moves long intervals by a few days so items do not all fall due together. */
  fuzz_intervals: boolean;
}

/** Any part of a {@link Config}, and the model's parameters. */
export interface SchedulerOptions extends Partial<Config> {
  /** The 21 FSRS-6 parameters, for example from `fit`. Defaults if left out. */
  parameters?: readonly number[] | null;
}

/** How long-interval reviews are ordered in a queue. */
export type QueueOrder = "lowest_retrievability" | "due_time";

/** Where new items go among the day's reviews. */
export type NewItemPlacement = "after_reviews" | "spread" | "before_reviews";

/** How much a learner studies in one day. `null` means no limit. */
export interface DailyLimits {
  /** Never-reviewed items introduced per day; 20 by default. */
  new_items?: number | null;
  /** Long-interval reviews per day; 200 by default. */
  reviews?: number | null;
  /** Whether new items also count towards the review limit; true by default. */
  new_items_count_as_reviews?: boolean;
  /** `after_reviews` by default. */
  new_item_placement?: NewItemPlacement;
}

/** What the learner has already studied today. */
export interface Studied {
  new_items: number;
  reviews: number;
}

/** What to study now, within the day's limits. */
export interface Session<T> {
  /** The items to study, in order. */
  queue: T[];
  /** How many of them are in learning or relearning steps. */
  steps: number;
  /** How many are long-interval reviews. */
  reviews: number;
  /** How many are new. */
  new_items: number;
  /** Due reviews left out by the limits. */
  reviews_held_back: number;
  /** Due new items left out by the limits. */
  new_items_held_back: number;
}

/** The study load projected for one day. */
export interface ForecastDay {
  /** When the day starts. */
  start: number;
  new_items: number;
  steps: number;
  reviews: number;
  /** How many of the day's reviews the model expects to be forgotten. */
  expected_forgotten: number;
}

/** What one retention target is expected to cost and deliver, per item. */
export interface RetentionOutcome {
  retention: number;
  /** Mean reviews per item over the horizon. */
  reviews: number;
  /** Mean times an item was forgotten. */
  lapses: number;
  /** Mean probability of recall across the horizon. */
  average_recall: number;
}

/** How `compareRetention` simulates a learner. */
export interface Simulation {
  /** How far ahead to look, in days; 365 by default. */
  horizon_days?: number;
  /** How many items to simulate; 2000 by default. */
  items?: number;
}

/** A predicted probability of recall, and whether the item was recalled. */
export type Prediction = [predicted: number, recalled: boolean];

/** One band of predicted probabilities in a calibration curve. */
export interface CalibrationBin {
  /** Mean predicted recall of the reviews in this band. */
  predicted: number;
  /** Fraction of them actually recalled. */
  observed: number;
  count: number;
}

/** Settings for `fit`. */
export interface FitOptions {
  /** Fewest scored reviews to fit from; 100 by default. */
  min_reviews?: number;
  /** Strength of the pull towards the default parameters; 1 by default. */
  prior_weight?: number;
}

/** The result of `fit`. */
export interface Fit {
  /** The fitted parameters, or the defaults if there were too few reviews. */
  parameters: number[];
  outcome: "fitted" | "too_few_reviews";
  /** Scored reviews: those a day or more after the item's previous review. */
  reviews: number;
  /** Mean log loss of the default parameters on the scored reviews. */
  default_loss: number | null;
  /** Mean log loss of the fitted parameters on the same reviews. */
  loss: number | null;
}
