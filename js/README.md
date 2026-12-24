# reps for JavaScript and TypeScript

A spaced repetition engine to drop into flashcard and learning apps. It
decides when something should next be practised; your app keeps the content
and the storage.

This package is the [Rust engine](../rust) compiled to WebAssembly, with a
typed API over it. It is the same code, not a port, so it schedules exactly
as the Rust crate does, and it runs anywhere WebAssembly does: Node, Deno,
Bun, browsers and edge workers. It has no dependencies.

> Not yet published. The package name is a placeholder until one is chosen.

## Use

```ts
import { init, newCard, Scheduler, unixSeconds } from "reps-engine";

await init(); // once, before anything else

const scheduler = new Scheduler(); // FSRS-6 defaults, 90% target retention
const now = unixSeconds();

// Keep one card next to each of your own records.
const card = newCard(now);

// When the learner practises it, record the outcome.
const reviewed = scheduler.review(card, "good", now);

// Persist reviewed.card; append reviewed.log to the item's history.
console.log(reviewed.card.due);
console.log(scheduler.retrievability(reviewed.card, now));
```

Everything after `init()` is synchronous. Nothing is mutated: every
operation returns a new card.

## The shape of the data

Cards, logs and options are plain objects, so they go straight into
`JSON.stringify`, IndexedDB or a database column. Their field names are
`snake_case`, unlike the functions, and that is deliberate: it is the
engine's stored format, shared by every implementation. A card saved by a
Rust backend loads in a JavaScript client, and the other way round.

```ts
const stored = JSON.stringify(reviewed.card);
// {"desired_retention":null,"due":1700000600,"lapses":0,"last_review":...}

const card = loadCard(JSON.parse(stored));
```

`loadCard` and `loadReviewLog` check what they are given. They throw for a
version newer than this build knows and for a card in a state the scheduler
never produces, so corrupt data fails when it is read, not later. A card
handed to the scheduler without loading it first gets the same checks.

**Times are whole Unix seconds**, not the milliseconds `Date.now()` gives.
`unixSeconds()` converts; a fractional time is refused.

## What is in the package

| | |
| --- | --- |
| `new Scheduler(options)` | Policy and model parameters. Options are any part of the config: `desired_retention`, `learning_steps`, `relearning_steps`, `maximum_interval_days`, `day_boundary`, `fuzz_intervals`, and `parameters`. |
| `scheduler.review(card, rating, now)` | Record a review: `again`, `hard`, `good` or `easy`. |
| `scheduler.reviewResponse(card, response, now, policy)` | Record a review graded from correctness, hints and response time. |
| `scheduler.preview(card, now)` | What each rating would do, for labelling answer buttons. |
| `scheduler.retrievability(card, at)` | Predicted probability of recall. |
| `scheduler.dueQueue(items, cardOf, now, order)` | The due items in study order. |
| `scheduler.session(items, cardOf, now, { limits, studied, order })` | The same within daily limits, with new items paced. |
| `scheduler.forecast(cards, now, days, newItemsPerDay)` | Reviews per day over the coming days. |
| `scheduler.compareRetention(targets, simulation)` | What each retention target costs in reviews and delivers in recall. |
| `scheduler.replay(card, history)`, `scheduler.reschedule(card)` | Bring existing items onto new parameters or a new policy. |
| `newCard`, `setDue`, `setRetention`, `resetCard`, `isDue` | Creating and adjusting cards. |
| `isLeech`, `leechAlert` | Spotting items that keep being forgotten. |
| `startOfDay`, `endOfDay`, `studiedSince` | The learner's day, and what they have done in it. |
| `grade` | A rating from a response, without reviewing. |
| `fit(histories, options)` | Fit the model's parameters to a learner's review logs. |
| `predictions`, `logLoss`, `brierScore`, `calibrationCurve` | Measure how well the model predicts. |

Queues take your own items and a function that finds each one's card, and
give your items back:

```ts
const session = scheduler.session(notes, (note) => note.card, now, {
  limits: { new_items: 10, reviews: 100 },
  studied: studiedSince(todaysLogs, startOfDay(boundary, now)),
});
for (const note of session.queue) {
  // show the note
}
```

The [Rust README](../rust/README.md) explains each feature in depth: the
learner's day, daily limits, the forecast, choosing a retention target,
leeches, manual operations, interval fuzz and fitting. The behaviour is
identical; only the spelling differs.

## Errors

A request the engine refuses throws a `RepsError` with the reason: a
retention target outside 0 to 1, a misspelt option, a fractional time, a
card that fails its checks. So does using the package before `init()` has
finished.

## Loading the engine

`init()` compiles the WebAssembly module built into the package. In Node,
Deno, Bun and browsers there is nothing more to do.

Some hosts do not allow compiling WebAssembly at run time. Cloudflare
Workers is one. There, import the module the way the host provides and
hand it over:

```ts
import module from "reps-engine/reps.wasm";
import { init } from "reps-engine";

await init(module);
```

`fit` is the one slow operation: seconds on a large history. In a browser,
call it from a worker.

## Developing

The package is built from two places: the wrapper crate in
[`../wasm`](../wasm), which puts the engine behind a JSON interface, and
the TypeScript in `src/`.

```text
npm install
npm run build     # needs Rust with the wasm32-unknown-unknown target
npm run typecheck
npm test
```

The tests run every file in [`../vectors`](../vectors) through the package.

On a machine that cannot link WebAssembly, the tests can run against the
same engine built natively. Only the few lines that pass bytes to
WebAssembly then go unexercised; CI covers them.

```text
(cd ../wasm && cargo build --release --example call)
REPS_NATIVE_ENGINE=../wasm/target/release/examples/call npm test
```

## Licence

Licensed under either of [Apache License, Version 2.0](../LICENSE-APACHE)
or [MIT license](../LICENSE-MIT), at your option.
