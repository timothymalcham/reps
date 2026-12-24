// The package's own surface: what the vectors do not reach.

import assert from "node:assert/strict";
import { test } from "node:test";

import {
  defaultParameters,
  endOfDay,
  fit,
  isDue,
  newCard,
  RepsError,
  Scheduler,
  SECS_PER_DAY,
  startOfDay,
  studiedSince,
  unixSeconds,
} from "../src/index.ts";
import type { Card, Observation, ReviewLog } from "../src/index.ts";
import "./setup.ts";

const NOW = 1_700_000_000;

test("a first review schedules the card and logs it", () => {
  const scheduler = new Scheduler();
  const card = newCard(NOW);
  assert.equal(card.phase, "new");
  assert.ok(isDue(card, NOW));

  const { card: next, log } = scheduler.review(card, "good", NOW);
  assert.equal(next.phase, "learning");
  assert.ok(next.due > NOW);
  assert.ok(!isDue(next, NOW));
  assert.equal(log.rating, "good");
  assert.equal(log.phase, "new");
  assert.ok((scheduler.retrievability(next, NOW) as number) > 0.99);
  assert.equal(scheduler.retrievability(card, NOW), null);
  // The card given in is not changed.
  assert.equal(card.phase, "new");
});

test("a scheduler fills in defaults and refuses bad options", () => {
  const scheduler = new Scheduler({ desired_retention: 0.85, fuzz_intervals: true });
  assert.equal(scheduler.config.desired_retention, 0.85);
  assert.equal(scheduler.config.fuzz_intervals, true);
  assert.equal(scheduler.config.maximum_interval_days, 36_500);
  assert.deepEqual(scheduler.parameters, defaultParameters());

  assert.throws(() => new Scheduler({ desired_retention: 1.5 }), RepsError);
  assert.throws(() => new Scheduler({ parameters: [1, 2, 3] }), RepsError);
  // A misspelt option is an error, not a silent default.
  assert.throws(() => new Scheduler({ desiredRetention: 0.8 } as object), /unknown field/);
});

test("times must be whole seconds", () => {
  assert.throws(() => newCard(NOW + 0.5), RepsError);
  assert.equal(unixSeconds(new Date(1_700_000_000_999)), NOW);
  assert.ok(Number.isInteger(unixSeconds()));
});

test("preview shows what each rating would do", () => {
  const scheduler = new Scheduler();
  const card = newCard(NOW);
  const preview = scheduler.preview(card, NOW);
  assert.deepEqual(preview.easy, scheduler.review(card, "easy", NOW));
  assert.ok(preview.again.card.due < preview.easy.card.due);
});

test("a review graded from a response keeps the response", () => {
  const scheduler = new Scheduler();
  const response = { correct: true, hints_used: 0, response_secs: 1.2 };
  const reviewed = scheduler.reviewResponse(newCard(NOW), response, NOW, { fast_secs: 2 });
  assert.equal(reviewed.log.rating, "easy");
  assert.deepEqual(reviewed.log.response, response);
});

test("a queue gives back the caller's own items", () => {
  const scheduler = new Scheduler();
  const items = [
    { name: "later", card: newCard(NOW + 500) },
    { name: "first", card: newCard(NOW) },
    { name: "second", card: newCard(NOW) },
  ];
  const cardOf = (item: { card: Card }) => item.card;

  const queue = scheduler.dueQueue(items, cardOf, NOW);
  assert.deepEqual(queue, [items[1], items[2]]);

  const session = scheduler.session(items, cardOf, NOW, { limits: { new_items: 1 } });
  assert.deepEqual(session.queue, [items[1]]);
  assert.equal(session.new_items_held_back, 1);

  const unlimited = scheduler.session(new Set(items), cardOf, NOW + 500, {
    limits: { new_items: null, reviews: null },
  });
  assert.equal(unlimited.queue.length, 3);
});

test("today's counts come from the logs since the day began", () => {
  const scheduler = new Scheduler();
  const boundary = { utc_offset_secs: 0, rollover_hour: 4 };
  const start = startOfDay(boundary, NOW);
  assert.ok(start <= NOW && NOW < endOfDay(boundary, NOW));
  assert.equal(endOfDay(boundary, NOW) - start, SECS_PER_DAY);

  const logs: ReviewLog[] = [
    scheduler.review(newCard(NOW), "good", start - 1).log,
    scheduler.review(newCard(NOW), "good", NOW).log,
  ];
  assert.deepEqual(studiedSince(logs, start), { new_items: 1, reviews: 0 });
});

/** Plays an item forward, reviewing it whenever it falls due. */
function history(scheduler: Scheduler, ratings: Observation["rating"][]): ReviewLog[] {
  let card = newCard(0);
  return ratings.map((rating) => {
    const reviewed = scheduler.review(card, rating, card.due);
    card = reviewed.card;
    return reviewed.log;
  });
}

test("fitted parameters make a scheduler", () => {
  const scheduler = new Scheduler();
  assert.equal(fit([]).outcome, "too_few_reviews");

  const patterns: Observation["rating"][][] = [
    ["good", "good", "good", "good", "good", "good"],
    ["good", "good", "again", "good", "good", "good", "hard"],
    ["hard", "good", "good", "easy", "again", "good", "good"],
  ];
  const histories = Array.from({ length: 60 }, (_, i) =>
    history(scheduler, patterns[i % patterns.length] as Observation["rating"][]),
  );
  const fitted = fit(histories, { min_reviews: 50 });
  assert.equal(fitted.outcome, "fitted");
  assert.equal(fitted.parameters.length, 21);
  assert.ok((fitted.loss as number) <= (fitted.default_loss as number));

  const personal = new Scheduler({ parameters: fitted.parameters });
  assert.deepEqual(personal.parameters, fitted.parameters);
  assert.ok(personal.review(newCard(NOW), "good", NOW).card.due > NOW);
});

test("a large deck crosses to the engine and back", () => {
  // Big enough that the engine's memory has to grow while the call runs.
  const scheduler = new Scheduler();
  const reviewed = scheduler.review(newCard(0), "good", 0).card;
  const deck = Array.from({ length: 20_000 }, (_, i) => ({ id: `item ${i} ✓`, card: reviewed }));
  const queue = scheduler.dueQueue(deck, (item) => item.card, reviewed.due);
  assert.equal(queue.length, deck.length);
  assert.equal(queue[0], deck[0]);
  assert.equal(scheduler.forecast([reviewed], 0, 3).length, 3);
});
