# reps (Rust)

A drop-in spaced repetition engine. It decides when something should next be
practised; it stores no content and does no I/O, so it fits behind a flashcard
app, a course or a quiz feature.

- **Model:** FSRS-6. Each item has a difficulty and a stability; the engine
  predicts the probability of recall at any moment.
- **Policy:** the next review falls due when predicted recall decays to a
  target you choose (default 90%), globally or per item.
- **Replaceable:** the model sits behind the `MemoryModel` trait, separate
  from scheduling policy. Replay and calibration work with any model;
  fitting is specific to FSRS-6.
- **Personalised:** the `fit` feature fits the model's parameters to a
  learner's own review history.
- **No dependencies** by default. The `serde` feature derives
  `Serialize`/`Deserialize` on every persisted type; `fit` adds none.

## Use

```rust
use reps::{Card, Rating, Scheduler};

let scheduler = Scheduler::default();
let now = 1_700_000_000; // Unix seconds

let card = Card::new(now);                       // keep one per item, per learner
let reviewed = scheduler.review(&card, Rating::Good, now);

save(reviewed.card);                             // replaces the old card
append(reviewed.log);                            // history, for fitting and replay
```

| Need | API |
| --- | --- |
| Record a review | `Scheduler::review` |
| Grade from correctness, hints and response time, and keep them in the log | `Scheduler::review_response` |
| A stricter or looser target for one item | `Card::with_retention` |
| Make items fall due at the start of the learner's day | `Config::day_boundary` |
| Spread out items that would fall due on the same day | `Config::fuzz_intervals` |
| Show next intervals on answer buttons | `Scheduler::preview` |
| Probability of recall now, or at a future date such as an exam | `Scheduler::retrievability` |
| What to study, in order, including after a long absence | `Scheduler::due_queue` |
| Cap new items and reviews per day | `Scheduler::session` with `DailyLimits` |
| Show how many reviews the coming days hold | `Scheduler::forecast` |
| Show what a retention target costs and delivers | `Scheduler::compare_retention` |
| Flag items the learner keeps forgetting | `Card::is_leech`, `Reviewed::leech_alert` |
| Postpone, bring forward or reset an item | `Card::due_at`, `Card::reset` |
| Apply a changed policy to existing items | `Scheduler::reschedule` |
| Rebuild cards after changing parameters or policy | `Scheduler::replay` |
| Fit the model to a learner's history (`fit` feature) | `fit::fit` |
| Check predictions against outcomes | `calibration::{log_loss, brier_score, curve}` |
| Score a different model on recorded history | `calibration::predictions` |
| Pass/fail items such as quiz answers | `Rating::from_recall` |

`cargo run --example flashcards` shows these together.

## Behaviour worth knowing

- Timestamps are Unix seconds. Reviews use the time that actually passed, so
  early and overdue reviews update memory correctly.
- New and forgotten items go through short same-session steps (1 and 10
  minutes by default, configurable or removable) before long intervals.
- Long intervals are whole days, at least one, capped by
  `maximum_interval_days`. For a very weak memory or a very high target, the
  one-day floor means predicted recall at the due time can be below the
  target; the same-session steps are there to strengthen such items first.
- Without a day boundary, a long interval runs from the moment of the
  review, so an item reviewed at 9pm falls due at 9pm. See "The learner's
  day" below.
- A card's own retention target, if set, is stored on the card, so previews
  and replays use it too. Every log records the target it was scheduled for.
- Calibration counts only reviews a day or more after the previous one.
- `Fsrs::default()` uses population parameters. Personalise with the `fit`
  feature, below, or pass parameters from any FSRS-6 optimizer to
  `Fsrs::new`.

## The learner's day

Most apps want an item to be due "on Thursday", not at the time of day it
was last reviewed. Set a day boundary and long intervals fall due at the
start of the learner's day:

```rust
use reps::{Config, DayBoundary, Scheduler};

let config = Config {
    day_boundary: Some(DayBoundary {
        utc_offset_secs: -5 * 3600, // the learner's local time minus UTC
        rollover_hour: 4,           // their day starts at 4am
    }),
    ..Config::default()
};
let scheduler = Scheduler::new(config)?;

// Everything due before the learner's day ends:
let end_of_today = scheduler.config().day_boundary.unwrap().end_of_day(now);
let due_today = cards.iter().filter(|card| card.due < end_of_today);
```

- An interval of `n` days falls due at the start of the day `n` days after
  the day of the review, which is never later than `n × 24` hours.
- Reviews after midnight but before the rollover hour belong to the previous
  day. Pick an hour when the learner is asleep: a one-day interval set at
  3:30am with a 4am rollover is due 30 minutes later.
- Learning and relearning steps stay exact, and memory is still updated from
  the time that actually passed.
- There is no time-zone database. Pass the learner's current UTC offset and
  rebuild the scheduler when it changes; across a daylight-saving change,
  due times already stored sit an hour off the new boundary.

## Daily limits

`due_queue` returns everything that is due. `session` returns what fits in
today's limits:

```rust
use reps::{DailyLimits, QueueOrder, Studied};

let limits = DailyLimits::default(); // 20 new items, 200 reviews a day
let start_of_day = boundary.start_of_day(now);
let studied = Studied::since(&todays_logs, start_of_day);

let session = scheduler.session(cards, now, QueueOrder::default(), &limits, studied);
for id in session.queue { /* study */ }
println!("{} more reviews waiting", session.reviews_held_back);
```

- Items in learning or relearning steps are always included: they were
  started or forgotten today and their steps are time-sensitive.
- When reviews exceed the limit, the first in the chosen order are kept. The
  default order keeps the items closest to being forgotten.
- New items are taken in the order you supply, so that order is your
  curriculum.
- By default new items also count towards the review limit, so a backlog
  that fills the day pauses new material until the learner catches up. Set
  `new_items_count_as_reviews: false` to keep the two separate.
- `new_item_placement` puts new items after the reviews (the default),
  before them, or spread evenly through them.

The engine keeps no state between calls, so it has to be told what was
already studied today. `Studied::since` counts that from review logs; any
set of logs that includes today's will do.

## Workload forecast

`forecast` projects the study load for each of the coming days, for a
"reviews due this week" chart or to show what a new-items setting will cost:

```rust
// The next 30 days, introducing 10 new items a day.
for day in scheduler.forecast(&cards, now, 30, 10) {
    println!(
        "{}: {} new, {} reviews, about {:.0} forgotten",
        day.start, day.new_items, day.reviews, day.expected_forgotten
    );
}
```

It plays every item forward under the current policy, assuming each review
happens when it falls due and is rated Good, so an item with short intervals
is counted each time it comes round. Everything already due counts today.
Days follow the day boundary if one is set, and are otherwise 24-hour
windows from `now`.

Two things it leaves out, both deliberately:

- **Forgetting.** Forgotten items return sooner and add relearning steps.
  The review counts are therefore a floor; `expected_forgotten` says how
  many lapses the model predicts each day.
- **Daily limits.** The forecast shows what falls due, which is what a limit
  has to be judged against.

## Choosing a retention target

`compare_retention` estimates what each candidate target costs in reviews
and delivers in recall, per item, over a horizon:

```rust
use reps::{Retention, Simulation};

let targets: Vec<Retention> = [0.8, 0.85, 0.9, 0.95]
    .into_iter()
    .map(|p| Retention::new(p).unwrap())
    .collect();
for outcome in scheduler.compare_retention(&targets, &Simulation::default()) {
    println!(
        "{:.0}%: {:.1} reviews, {:.1} lapses, {:.1}% recalled on a typical day",
        outcome.retention.get() * 100.0,
        outcome.reviews,
        outcome.lapses,
        outcome.average_recall * 100.0
    );
}
```

With the default parameters, a 300-item run over a year gives roughly:

| Target | Reviews per item | Lapses | Average recall |
| --- | --- | --- | --- |
| 80% | 8.2 | 1.1 | 90% |
| 85% | 8.8 | 0.9 | 93% |
| 90% | 10.0 | 0.7 | 95% |
| 95% | 14.9 | 0.7 | 97% |
| 97% | 17.7 | 0.5 | 98% |

There is no single best row. Recall per review is always highest at the
lowest target, so read it at the margin: going from 85% to 90% costs about
one more review per item a year, and from 90% to 95% about five. The answer
moves with the model's parameters, so run it again after fitting them.

It is a seeded simulation of a learner who forgets exactly as the model
predicts: repeatable, the same in every language implementation, and only
as good as the model. It counts reviews, not the time they take.

## Storing cards and logs

With the `serde` feature, `Card` and `ReviewLog` serialise to a plain,
language-neutral shape that carries a version number:

```json
{ "version": 1, "phase": "review", "step": 0,
  "memory": { "stability": 38.9, "difficulty": 1.0 },
  "due": 1704060800, "last_review": 1700691200,
  "reps": 7, "lapses": 2, "desired_retention": null }
```

- **The version** (`reps::STORAGE_VERSION`) is what lets a later release
  change the stored shape and still read what this one wrote. Data with no
  version is read as version 1; a newer version than the build knows is
  refused with an error rather than misread.
- **Loading checks the card.** A card in a state the scheduler never
  produces, such as a reviewed card with no memory or a stability of zero,
  is refused, so corrupt data fails when loaded rather than scheduling
  strangely later.
- **The shape is shared.** It is specified in the vectors, so another
  language implementation reads and writes the same JSON.

Settings types such as `Config` and `DailyLimits` serialise too, without a
version: they are yours to recreate, not history that must be preserved.

## Leeches

Some items never stick, and reviewing them again costs time without fixing
anything. They usually need rewriting, splitting up or a mnemonic.

```rust
const LEECH_THRESHOLD: u32 = 8; // Anki's default

let reviewed = scheduler.review(&card, rating, now);
if reviewed.leech_alert(LEECH_THRESHOLD) {
    // Tell the learner, tag the item, or suspend it.
}
let leeches = cards.iter().filter(|card| card.is_leech(LEECH_THRESHOLD));
```

- **`Card::is_leech`** is true once an item has been forgotten at a
  long-interval review that many times, and stays true.
- **`Reviewed::leech_alert`** is true only on the review that makes an item
  a leech, and again every half-threshold after that (the 8th lapse, then
  the 12th, the 16th), so a leech the learner keeps is raised again without
  nagging at every failure.

Failing a learning or relearning step is not a lapse, and `Card::reset`
clears the count. What to do with a leech is the app's decision; the engine
only flags it.

## Manual operations

Things a learner or an app does to an item outside a review:

```rust
let postponed = card.due_at(card.due + 7 * SECS_PER_DAY); // or any date
let forgotten = card.reset(now);                          // new again
let updated = scheduler.reschedule(&card);                // new policy, same memory
```

- **`Card::due_at`** moves the due time and nothing else. The next review
  still updates memory from the time that actually passed, so a postponed
  item is treated as the late review it is.
- **`Card::reset`** makes the item new again, keeping only its own retention
  target. Leave reviews logged before the reset out of `replay`.
- **`Scheduler::reschedule`** recomputes a long-interval item's due time
  from its memory and last review under the current policy. A change to the
  retention target, the parameters, the maximum interval or the day
  boundary otherwise only reaches each item at its next review; run this
  over existing items to apply it now. Items that have already decayed
  below a raised target come out due immediately.

Two operations need no support from the engine. To **suspend** an item,
leave it out of what you pass to `session`, `due_queue` and `forecast`. To
**undo** a review, keep the card you had before it: `review` returns a new
card and never changes the old one.

## Interval fuzz

Items learned in one sitting tend to come back in one sitting, again and
again. Set `fuzz_intervals: true` in the `Config` and each long interval is
moved by a small amount: a day either way for short intervals, about 5% for
long ones (30 days becomes 27 to 33). Intervals under three days and
learning steps are not touched.

The amount is not random. It is worked out from the card's state before the
review and the rating, which means:

- `preview` shows exactly the interval `review` will set;
- `replay` rebuilds the same due times;
- every language implementation picks the same day.

Two items with identical histories to the second get the same amount. That
only happens for items first reviewed in the same second, such as a scripted
import that also records reviews.

## Fitting parameters to a learner

Enable the `fit` feature (`reps = { version = "0.1", features = ["fit"] }`).
It adds no dependencies.

```rust
use reps::fit::{fit, Options, Outcome};
use reps::{Card, Config, Scheduler};

// One learner's reviews, grouped by item: `ReviewLog`s as recorded, or
// `(Rating, reviewed_at)` pairs. Order within an item does not matter.
let histories: Vec<Vec<reps::ReviewLog>> = load_histories(learner);

let fitted = fit(&histories, &Options::default());
if fitted.outcome == Outcome::Fitted {
    let scheduler = Scheduler::with_model(fitted.model, Config::default())?;
    // Rebuild each item so it picks up the new schedule. Start from a new
    // card carrying the item's own retention target, if it has one.
    let card = scheduler.replay(Card::new(first_seen), &histories[0]);
}
```

- **What is minimised:** the log loss of predicted recall on every review
  that came a day or more after the item's previous review, the same reviews
  `calibration::log_loss` scores. First reviews and same-day reviews are not
  scored but still shape the memory state, so their parameters are fitted
  through later reviews.
- **Shrinkage:** each parameter is pulled towards its population default by
  a normal prior whose strength does not grow with the data. A learner with
  little data stays close to the defaults; one with thousands of reviews is
  fitted almost freely. `Options::prior_weight` scales the pull.
- **Too little data:** below `Options::min_reviews` scored reviews (default
  100) nothing is fitted. `fit` returns `Fsrs::default()` and
  `Outcome::TooFewReviews`; it never fails.
- **Guarantees:** fitted parameters are always within the bounds `Fsrs::new`
  checks, and never score worse than the defaults on the fitted objective.
  Fitting is deterministic and takes milliseconds per thousand reviews in a
  release build.
- `Fit::loss` is measured on the fitted reviews. To judge a fit honestly,
  hold some items out and compare `calibration::log_loss` over
  `calibration::predictions(&model, history)` for the fitted and default
  models.

Refit as history grows; a learner's parameters drift slowly, so on the order
of every few hundred new reviews is plenty. The method follows the optimizer
in the Python `fsrs` package, with a prior added (the reference has none and
needs 512 reviews); the `reps::fit` module documentation lists every
difference.

## Running experiments

Prediction accuracy is not proof of better learning. To compare policies on
your own learners, assign retention targets at random per item or per learner
with `Card::with_retention`, then compare outcomes by the target recorded in
each `ReviewLog`.

## Correctness

`tests/conformance.rs` runs the shared vectors in [`../vectors`](https://github.com/timothymalcham/reps/tree/main/vectors),
which every language implementation must pass:

- **Reference vectors** come from the Python reference implementation
  (`fsrs` 6.3.4): four review histories, checked for stability, difficulty,
  due time and phase after every review.
- **Canonical vectors** cover what the reference does not have, such as
  per-item retention targets and exact elapsed time: the reference truncates
  elapsed time to whole days, and this crate deliberately does not.
- **Session vectors** cover the study queue under daily limits.
- **Forecast vectors** cover the workload forecast.
- **Grading and calibration vectors** cover turning a response into a
  rating, which reviews are scored, and the calibration metrics.
- **Retention vectors** cover the retention trade-off simulation.
- **Storage vectors** fix the stored JSON shape of cards and review logs.

The crate has no required dependencies and does no I/O, so it also builds
for WebAssembly. CI builds it for `wasm32-unknown-unknown` and runs the unit
tests and every vector inside a WebAssembly runtime. The
[JavaScript package](../js) is this crate compiled that way.

## Not included

- An uncertainty estimate on the memory state; FSRS does not produce one.
- A deadline-aware policy. Apps can raise an item's target before a deadline
  using `Scheduler::retrievability` at the deadline date.
- Learner confidence ratings; store them next to the log if you collect them.
- Interleaving and prerequisite ordering, which belong to the app's
  sequencing layer.
- Habit tracking. The model predicts whether something learned can still be
  recalled, which is not what makes a habit stick.

## Licence

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT), at your option.
