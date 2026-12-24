/**
 * A drop-in spaced repetition engine.
 *
 * `reps-engine` decides when something should next be practised. It stores
 * no content and does no I/O: keep a {@link Card} next to each of your own
 * records, call {@link Scheduler.review} when the learner practises it, and
 * persist the card you get back.
 *
 * ```ts
 * import { init, newCard, Scheduler, unixSeconds } from "reps-engine";
 *
 * await init();
 * const scheduler = new Scheduler();
 * const now = unixSeconds();
 *
 * const card = newCard(now);
 * const reviewed = scheduler.review(card, "good", now);
 * // Persist reviewed.card; append reviewed.log to the item's history.
 * ```
 *
 * @module
 */

import { request } from "./engine.ts";
import type {
  CalibrationBin,
  Card,
  Config,
  DailyLimits,
  DayBoundary,
  Fit,
  FitOptions,
  ForecastDay,
  GradingPolicy,
  Observation,
  Prediction,
  Preview,
  QueueOrder,
  Rating,
  RetentionOutcome,
  Reviewed,
  ReviewLog,
  ReviewResponse,
  SchedulerOptions,
  Session,
  Simulation,
  Studied,
} from "./types.ts";

export { init, RepsError } from "./engine.ts";
export type * from "./types.ts";

/** Seconds in a day. */
export const SECS_PER_DAY = 86_400;

/**
 * A time as the engine takes it: whole Unix seconds. With no argument, now.
 */
export function unixSeconds(date: Date | number = Date.now()): number {
  return Math.floor(Number(date) / 1000);
}

/** Only a history's ratings and times cross to the engine. */
function observations(history: Iterable<Observation>): Observation[] {
  return Array.from(history, ({ rating, reviewed_at }) => ({ rating, reviewed_at }));
}

/**
 * A never-reviewed item, due at `now`. Give `desiredRetention` for an item
 * that should be remembered better or worse than the scheduler's target.
 */
export function newCard(now: number, desiredRetention?: number): Card {
  return request("card_new", { now, desired_retention: desiredRetention });
}

/**
 * Checks a card read from storage and returns it in its current form.
 * Throws a `RepsError` for a version this build does not know, or a card
 * in a state the scheduler never produces, so corrupt data fails here and
 * not later.
 */
export function loadCard(stored: unknown): Card {
  return request("card_load", { card: stored });
}

/** Checks a review log read from storage; see {@link loadCard}. */
export function loadReviewLog(stored: unknown): ReviewLog {
  return request("log_load", { log: stored });
}

/** The card, due at `due`. Nothing else changes. */
export function setDue(card: Card, due: number): Card {
  return request("card_set_due", { card, due });
}

/**
 * The card with its own retention target, or with `null` using the
 * scheduler's. Its due time does not change until its next review or a
 * {@link Scheduler.reschedule}.
 */
export function setRetention(card: Card, desiredRetention: number | null): Card {
  return request("card_set_retention", { card, desired_retention: desiredRetention });
}

/** The card as a new one due at `now`, keeping only its own retention target. */
export function resetCard(card: Card, now: number): Card {
  return request("card_reset", { card, now });
}

/** Whether the item is due at `now`. */
export function isDue(card: Card, now: number): boolean {
  return card.due <= now;
}

/**
 * Whether the item is a leech: forgotten at a long-interval review at least
 * `threshold` times. Leeches usually need rewriting, splitting or a
 * mnemonic rather than more reviews. Anki's default threshold is 8; 0 turns
 * the check off.
 */
export function isLeech(card: Card, threshold: number): boolean {
  return threshold > 0 && card.lapses >= threshold;
}

/**
 * Whether this review is the moment to tell the learner about a leech: the
 * lapse that reaches `threshold`, and every half-threshold after it.
 */
export function leechAlert(reviewed: Reviewed, threshold: number): boolean {
  return request("leech_alert", { ...reviewed, threshold });
}

/**
 * Counts today's study from review logs, where the day started at
 * `startOfDay`. Earlier logs are ignored, so any superset of today's will do.
 */
export function studiedSince(logs: Iterable<ReviewLog>, startOfDay: number): Studied {
  return request("studied_since", { logs: Array.from(logs), start_of_day: startOfDay });
}

/** The start of the learner's day containing `at`. */
export function startOfDay(boundary: DayBoundary, at: number): number {
  return request("start_of_day", { day_boundary: boundary, at });
}

/** The end of the learner's day containing `at`: the start of the next. */
export function endOfDay(boundary: DayBoundary, at: number): number {
  return request("end_of_day", { day_boundary: boundary, at });
}

/**
 * Grades what the learner did: wrong is `again`; correct with a hint or
 * slowly is `hard`; correct and fast is `easy`; otherwise `good`.
 */
export function grade(response: ReviewResponse, policy: GradingPolicy = {}): Rating {
  return request("grade", { response, policy });
}

/** The default FSRS-6 parameters. */
export function defaultParameters(): number[] {
  return request<{ default_parameters: number[] }>("info").default_parameters;
}

/** The version written into every stored card and review log. */
export function storageVersion(): number {
  return request<{ storage_version: number }>("info").storage_version;
}

/**
 * What a model with these parameters predicts for one item's history: a
 * prediction for every review a day or more after the previous one, oldest
 * first. Use it to score parameters other than the ones the logs were
 * recorded under, for example newly fitted ones on held-out items.
 */
export function predictions(
  history: Iterable<Observation>,
  parameters?: readonly number[] | null,
): Prediction[] {
  return request("predictions", { history: observations(history), parameters });
}

/** Mean negative log-likelihood; lower is better. `null` with no predictions. */
export function logLoss(predictions: Iterable<Prediction>): number | null {
  return request("log_loss", { predictions: Array.from(predictions) });
}

/** Mean squared error of the predictions; lower is better. */
export function brierScore(predictions: Iterable<Prediction>): number | null {
  return request("brier_score", { predictions: Array.from(predictions) });
}

/**
 * Predictions grouped into `bins` equal-width bands, lowest first, empty
 * bands left out. For a well calibrated model `predicted` and `observed`
 * agree in every band.
 */
export function calibrationCurve(
  predictions: Iterable<Prediction>,
  bins: number,
): CalibrationBin[] {
  return request("calibration_curve", { predictions: Array.from(predictions), bins });
}

/**
 * Fits FSRS-6 parameters to one learner's reviews: one history per item,
 * as review logs or `{ rating, reviewed_at }` pairs in any order. Pass the
 * result's `parameters` to a new {@link Scheduler}. This takes a while on a
 * large history; run it off the main thread in a browser.
 */
export function fit(histories: Iterable<Iterable<Observation>>, options: FitOptions = {}): Fit {
  return request("fit", { histories: Array.from(histories, observations), options });
}

/**
 * Schedules reviews under one policy and one set of model parameters. It
 * keeps no state about items or learners, so one scheduler serves any
 * number of both.
 */
export class Scheduler {
  /** The policy in force, with defaults filled in. */
  readonly config: Readonly<Config>;
  /** The 21 FSRS-6 parameters in force. */
  readonly parameters: readonly number[];
  readonly #scheduler: { config: Config; parameters: number[] };

  /** Throws a `RepsError` if the options are not valid. */
  constructor(options: SchedulerOptions = {}) {
    const { parameters, ...config } = options;
    this.#scheduler = request("scheduler", { scheduler: { config, parameters } });
    this.config = this.#scheduler.config;
    this.parameters = this.#scheduler.parameters;
  }

  #request<T>(op: string, args: object): T {
    return request(op, { ...args, scheduler: this.#scheduler });
  }

  /** Predicted probability of recalling the item at `at`; `null` if never reviewed. */
  retrievability(card: Card, at: number): number | null {
    return this.#request("retrievability", { card, at });
  }

  /** Records a review at `now`. Persist the card; keep the log. */
  review(card: Card, rating: Rating, now: number): Reviewed {
    return this.#request("review", { card, rating, now });
  }

  /**
   * Like {@link review}, graded from what the learner observably did. The
   * response is kept in the log.
   */
  reviewResponse(
    card: Card,
    response: ReviewResponse,
    now: number,
    policy: GradingPolicy = {},
  ): Reviewed {
    return this.#request("review_response", { card, response, policy, now });
  }

  /** The outcome of each rating, without committing to any. */
  preview(card: Card, now: number): Preview {
    return this.#request("preview", { card, now });
  }

  /**
   * Rebuilds an item's state by applying its review history to `card` as it
   * was before those reviews: normally a {@link newCard}. Use this after
   * changing parameters or policy so existing items pick up the new
   * schedule. The history may be in any order.
   */
  replay(card: Card, history: Iterable<Observation>): Card {
    return this.#request("replay", { card, history: observations(history) });
  }

  /**
   * Recomputes when a card in the review phase is due, from its memory and
   * last review, under the current policy and target. Other cards are
   * returned as they are.
   */
  reschedule(card: Card): Card {
    return this.#request("reschedule", { card });
  }

  /**
   * The due items among `items`, in the order they should be studied:
   * learning and relearning steps first, then reviews in the given order,
   * then new items. `cardOf` gives the card kept with an item.
   */
  dueQueue<T>(
    items: Iterable<T>,
    cardOf: (item: T) => Card,
    now: number,
    order: QueueOrder = "lowest_retrievability",
  ): T[] {
    const all = Array.from(items);
    const queue = this.#request<number[]>("due_queue", { cards: all.map(cardOf), now, order });
    return queue.map((position) => all[position] as T);
  }

  /**
   * The due items that fit within today's limits, in study order. `studied`
   * is what the learner has already done today: build it with
   * {@link studiedSince}, or keep your own counts.
   */
  session<T>(
    items: Iterable<T>,
    cardOf: (item: T) => Card,
    now: number,
    options: { order?: QueueOrder; limits?: DailyLimits; studied?: Studied } = {},
  ): Session<T> {
    const all = Array.from(items);
    const session = this.#request<Session<number>>("session", {
      cards: all.map(cardOf),
      now,
      ...options,
    });
    return { ...session, queue: session.queue.map((position) => all[position] as T) };
  }

  /**
   * Projects the study load for each of the next `days` days, the first
   * being today, assuming every review happens when due and is rated
   * `good`. New items are introduced `newItemsPerDay` a day.
   */
  forecast(cards: Iterable<Card>, now: number, days: number, newItemsPerDay = 0): ForecastDay[] {
    return this.#request("forecast", {
      cards: Array.from(cards),
      now,
      days,
      new_items_per_day: newItemsPerDay,
    });
  }

  /**
   * Estimates, for each retention target, how many reviews an item needs
   * over a horizon and how well it is remembered in return. The simulation
   * is seeded: the same inputs give the same result.
   */
  compareRetention(targets: Iterable<number>, simulation: Simulation = {}): RetentionOutcome[] {
    return this.#request("compare_retention", { targets: Array.from(targets), ...simulation });
  }
}
