// Runs the shared conformance vectors in ../../vectors through the
// package, as every implementation of the engine must. vectors/README.md
// describes the formats.

import assert from "node:assert/strict";
import { test } from "node:test";

import {
  brierScore,
  calibrationCurve,
  grade,
  isLeech,
  leechAlert,
  loadCard,
  loadReviewLog,
  logLoss,
  newCard,
  predictions,
  resetCard,
  Scheduler,
  setDue,
  setRetention,
  storageVersion,
} from "../src/index.ts";
import type { Card, Observation, Prediction, Reviewed } from "../src/index.ts";
import { assertMatches, matches, vectors } from "./setup.ts";

type Json = any;

function scheduler(scenario: Json): Scheduler {
  return new Scheduler({ ...scenario.config, parameters: scenario.parameters });
}

/** The card fields a manual operation can change, in the vector format. */
function cardState(card: Card) {
  return {
    phase: card.phase,
    step: card.step,
    stability: card.memory?.stability ?? null,
    difficulty: card.memory?.difficulty ?? null,
    due: card.due,
    lapses: card.lapses,
  };
}

/** Everything a review produces, in the vector format. */
function outcome({ card, log }: Reviewed) {
  return {
    ...cardState(card),
    scheduled_secs: log.scheduled_secs,
    elapsed_days: log.elapsed_days,
    retrievability: log.retrievability,
  };
}

function operate(scheduler: Scheduler, card: Card, operation: Json): Card {
  switch (operation.operation) {
    case "set_due":
      return setDue(card, operation.due);
    case "reset":
      return resetCard(card, operation.at);
    case "set_retention":
      return setRetention(card, operation.desired_retention);
    case "reschedule":
      return scheduler.reschedule(card);
    default:
      throw new Error(`unknown operation ${operation.operation}`);
  }
}

function runScheduler(file: string): void {
  for (const scenario of vectors(file).scenarios) {
    const engine = scheduler(scenario);
    const fresh = newCard(scenario.card.created_at, scenario.card.desired_retention ?? undefined);
    let card = fresh;
    const history: Observation[] = [];
    let manual = false;

    assert.ok(scenario.reviews.length > 0, `${scenario.name}: no reviews`);
    scenario.reviews.forEach((review: Json, i: number) => {
      const context = `${scenario.name}, review ${i}`;
      let actual: Record<string, unknown>;
      if (review.operation) {
        manual = true;
        card = operate(engine, card, review);
        actual = cardState(card);
      } else {
        const reviewed = engine.review(card, review.rating, review.at);
        history.push({ rating: review.rating, reviewed_at: review.at });
        actual = outcome(reviewed);
        if (scenario.leech_threshold !== undefined) {
          actual.leech = isLeech(reviewed.card, scenario.leech_threshold);
          actual.leech_alert = leechAlert(reviewed, scenario.leech_threshold);
        }
        card = reviewed.card;
      }
      const expect = Object.entries(review.expect);
      assert.ok(expect.length > 0, `${context}: no expectations`);
      for (const [field, expected] of expect) {
        assert.ok(field in actual, `${context}: unknown field ${field}`);
        assert.ok(
          matches(expected, actual[field]),
          `${context}, ${field}: expected ${expected}, got ${actual[field]}`,
        );
      }
    });

    // Replaying a history gives the same card, whatever order it is
    // supplied in, provided its timestamps are strictly increasing and
    // nothing but reviews happened to the card.
    const increasing = history.every(
      (seen, i) => i === 0 || (history[i - 1] as Observation).reviewed_at < seen.reviewed_at,
    );
    if (!manual && increasing) {
      assert.deepEqual(engine.replay(fresh, history), card, `${scenario.name}: replay`);
      assert.deepEqual(
        engine.replay(fresh, [...history].reverse()),
        card,
        `${scenario.name}: replay, reversed`,
      );
    }
  }
}

test("reference vectors", () => runScheduler("scheduler-reference.json"));

test("canonical vectors", () => runScheduler("scheduler-canonical.json"));

interface DeckCard {
  id: string;
  card: Card;
}

/** A card in the session and forecast files' format, with its id. */
function deckCard(card: Json): DeckCard {
  const memory =
    card.stability === null ? null : { stability: card.stability, difficulty: card.difficulty };
  return {
    id: card.id,
    card: loadCard({
      phase: card.phase,
      step: card.step,
      memory,
      due: card.due,
      last_review: card.last_review,
      reps: 0,
      lapses: 0,
    }),
  };
}

test("session vectors", () => {
  const document = vectors("session-canonical.json");
  const deck: DeckCard[] = document.cards.map(deckCard);
  const engine = new Scheduler();
  for (const scenario of document.scenarios) {
    const session = engine.session(deck, (item) => item.card, document.now, {
      order: scenario.order,
      limits: scenario.limits,
      studied: scenario.studied,
    });
    const queue = session.queue.map((item) => item.id);
    assert.deepEqual({ ...session, queue }, scenario.expect, scenario.name);
  }
});

test("forecast vectors", () => {
  const document = vectors("forecast-canonical.json");
  const cards = document.cards.map((card: Json) => deckCard(card).card);
  for (const scenario of document.scenarios) {
    const forecast = scheduler(scenario).forecast(
      cards,
      document.now,
      scenario.days,
      scenario.new_items_per_day,
    );
    assertMatches(scenario.expect, forecast, scenario.name);
  }
});

test("grading vectors", () => {
  vectors("grading-canonical.json").cases.forEach((item: Json, i: number) => {
    assert.equal(grade(item.response, item.policy), item.expect, `case ${i}`);
  });
});

test("calibration vectors", () => {
  for (const scenario of vectors("calibration-canonical.json").scenarios) {
    const actual: Record<string, unknown> = {};
    let predicted: Prediction[] = scenario.predictions;
    if (scenario.histories) {
      predicted = scenario.histories.flatMap((history: Json[]) =>
        predictions(
          history.map((review) => ({ rating: review.rating, reviewed_at: review.at })),
          scenario.parameters,
        ),
      );
      actual.predictions = predicted;
    }
    actual.log_loss = logLoss(predicted);
    actual.brier_score = brierScore(predicted);
    actual.curve = calibrationCurve(predicted, scenario.bins);
    assertMatches(scenario.expect, actual, scenario.name);
  }
});

test("retention vectors", () => {
  for (const scenario of vectors("retention-canonical.json").scenarios) {
    const outcomes = scheduler(scenario).compareRetention(scenario.targets, {
      horizon_days: scenario.horizon_days,
      items: scenario.items,
    });
    assertMatches(scenario.expect, outcomes, scenario.name);
  }
});

test("storage vectors", () => {
  const document = vectors("storage-canonical.json");
  assert.equal(storageVersion(), document.storage_version);
  const load = (kind: string, stored: unknown) => {
    if (kind === "card") return loadCard(stored);
    if (kind === "review_log") return loadReviewLog(stored);
    throw new Error(`unknown type ${kind}`);
  };
  for (const item of document.valid) {
    assertMatches(item.canonical, load(item.type, item.stored), item.name);
    // The canonical form reads back as itself.
    assertMatches(item.canonical, load(item.type, item.canonical), item.name);
  }
  for (const item of document.invalid) {
    assert.throws(() => load(item.type, item.stored), { name: "RepsError" }, item.name);
  }
});
