# Conformance vectors

Every language implementation of the engine must pass these. They are plain
JSON, so a port needs only a JSON parser and its own scheduler.

| File | Source | Covers |
| --- | --- | --- |
| `scheduler-reference.json` | Python `fsrs` 6.3.4 | The FSRS-6 model and step logic, checked against an independent implementation |
| `scheduler-canonical.json` | The Rust implementation in `rust/` | Behaviour the reference does not have: exact elapsed time, per-item retention targets, day boundaries, interval fuzz, manual operations, leeches, clock skew, non-default parameters |
| `session-canonical.json` | The Rust implementation in `rust/` | The study queue under daily limits: ordering, limits, and where new items go |
| `forecast-canonical.json` | The Rust implementation in `rust/` | The workload forecast: reviews per day over a horizon |
| `grading-canonical.json` | The Rust implementation in `rust/` | Turning a response (correct, hints, time taken) into a rating |
| `calibration-canonical.json` | The Rust implementation in `rust/` | Which reviews are scored, the model's predictions for them, and the log loss, Brier score and calibration curve |
| `retention-canonical.json` | The Rust implementation in `rust/` | The retention trade-off simulation: reviews, lapses and average recall for each candidate target |
| `storage-canonical.json` | Written by hand | The stored JSON shape of a card and a review log, and what must be refused on loading |

A failure against the reference file means the model is wrong. A failure
against the canonical file means the port differs from the Rust
implementation, which defines this engine's behaviour where it goes beyond
the reference.

Not covered: parameter fitting. An optimiser's result will not match across
languages to a tight tolerance, so each implementation tests its own.

## Scheduler files

`scheduler-reference.json` and `scheduler-canonical.json` share this format.

```json
{
  "format": 1,
  "source": "...",
  "scenarios": [
    {
      "name": "exact-elapsed-time",
      "description": "...",
      "config": {
        "desired_retention": 0.9,
        "learning_steps": [60, 600],
        "relearning_steps": [600],
        "maximum_interval_days": 36500
      },
      "parameters": null,
      "card": { "created_at": 0, "desired_retention": null },
      "reviews": [
        { "rating": "good", "at": 0, "expect": { "phase": "learning", "due": 600 } }
      ]
    }
  ]
}
```

- All times are whole seconds from an arbitrary origin; steps are in seconds.
- `parameters` is the 21 FSRS-6 parameters, or `null` for the defaults.
- `card.desired_retention` is the item's own target, or `null` to use the
  configured one.
- `config.day_boundary` is absent or `null` for none, or
  `{ "utc_offset_secs": -18000, "rollover_hour": 4 }`: the learner's local
  time minus UTC, and the local hour at which their day starts. With one
  set, a long interval of `n` days falls due at the start of the learner's
  day `n` days after the day of the review.
- `config.fuzz_intervals` is absent or `false` for none, or `true` to apply
  interval fuzz, specified below.
- `rating` is `again`, `hard`, `good` or `easy`.

## Running a scenario

1. Build a scheduler from `config` and `parameters`.
2. Create a new card at `card.created_at`, with its retention target if given.
3. Apply each review in order, at time `at`, to the card the previous review
   returned.
4. After each review, check every field present in `expect`. A file may list
   only some fields; the reference file lists the four the reference
   produces.

| Field | Meaning | Compared |
| --- | --- | --- |
| `phase` | `learning`, `review` or `relearning` after the review | exactly |
| `step` | Position in the learning or relearning steps; 0 in `review` | exactly |
| `stability`, `difficulty` | Memory state after the review | within tolerance |
| `due` | When the card is next due | exactly |
| `scheduled_secs` | `due` minus `at` | exactly |
| `lapses` | Times forgotten from the `review` phase so far | exactly |
| `elapsed_days` | Days since the previous review; `null` for the first | within tolerance |
| `retrievability` | Predicted recall just before the review; `null` for the first | within tolerance |

Tolerance is relative: `|expected - actual| <= 1e-9 * max(|expected|, 1)`.
Math libraries differ in the last digits of `exp` and `pow`, so exact
equality of floating-point values is not required.

One more rule, which needs no extra data: where a scenario's timestamps are
strictly increasing, replaying its reviews onto the new card must give the
final card, in whatever order the reviews are supplied.

## Leeches

A scenario with a `leech_threshold` also expects two booleans after each
review:

- `leech`: the threshold is above 0 and `lapses` is at least the threshold.
- `leech_alert`: this review was a lapse (`again` on a card in the `review`
  phase), the card is now a leech, and
  `(lapses - threshold) mod ceil(threshold / 2)` is 0. That is the lapse
  that reaches the threshold, and every half-threshold after it.

## Manual operations

An entry in `reviews` with an `operation` instead of a `rating` changes the
card without a review. Its `expect` holds only card fields: `phase`, `step`,
`stability`, `difficulty` (both `null` for a new card), `due` and `lapses`.
The replay rule does not apply to scenarios with operations.

| Entry | Effect |
| --- | --- |
| `{ "operation": "set_due", "due": 5184000 }` | The card is due at `due`. Nothing else changes. |
| `{ "operation": "reset", "at": 518400 }` | The card becomes a new card due at `at`, keeping only its own retention target. |
| `{ "operation": "set_retention", "desired_retention": 0.8 }` | Sets the card's own target, or clears it with `null`. The due time does not change. |
| `{ "operation": "reschedule" }` | Recomputes `due` from the card's memory and last review, as below. |

A reschedule changes only cards in the `review` phase. It computes the long
interval exactly as a review at the time of the last review would, from the
card's current memory and target: round the model's interval to whole days,
clamp to 1 and `maximum_interval_days`, apply fuzz if on (with the two
substitutions given under "Interval fuzz"), and count the days from the
start of the learner's day containing the last review if there is a day
boundary. The new `due` is the last review time plus that interval.

## Interval fuzz

With `fuzz_intervals` on, a long interval is moved by a few days so that
items reviewed together do not all fall due together. The day is chosen by a
hash, not a random number generator, so every implementation picks the same
one. All of it is integer arithmetic.

Start from `days`, the interval after rounding and clamping to 1 and
`maximum_interval_days`, and before any day boundary is applied.

1. If `days < 3`, the interval is unchanged.
2. Otherwise find the range, in 200ths of a day (`/` is integer division):

   ```text
   spread   = 200 + 15 * clamp(2 * days - 5, 0, 9)
                  + 20 * clamp(days - 7, 0, 13)
                  + 10 * max(days - 20, 0)
   longest  = min((200 * days + spread + 100) / 200, maximum_interval_days)
   shortest = min(max((200 * days - spread + 100) / 200, 2), longest)
   ```

3. Hash five values from the card as it was before the review, each as an
   unsigned 64-bit integer (two's complement for negative times), in this
   order: `due`; the time of the last review, or the time of this review if
   there was none; the number of reviews so far; `lapses`; and the rating as
   1 (`again`) to 4 (`easy`). For a reschedule (see "Manual operations"),
   use the time of the last review in place of `due`, and 0 in place of the
   rating.

   ```text
   hash = 0
   for each value: hash = mix(hash XOR value)

   mix(x):                       # SplitMix64; all arithmetic wraps at 64 bits
     z = x + 0x9E3779B97F4A7C15
     z = (z XOR (z >> 30)) * 0xBF58476D1CE4E5B9
     z = (z XOR (z >> 27)) * 0x94D049BB133111EB
     return z XOR (z >> 31)
   ```

   Check: `mix(0)` is `0xE220A8397B1DCDAF`.

4. The interval is `shortest + hash mod (longest - shortest + 1)` days.

The time of the review itself is not hashed except for a first review, so a
preview shows the interval the review will set, however long the learner
takes to answer.

## Session file

`session-canonical.json` holds one deck and many scenarios, each asking for
today's study queue from that deck at time `now` under different limits.
Every scenario uses the default configuration and parameters.

```json
{
  "format": 1,
  "now": 34560000,
  "cards": [
    { "id": "review-0", "phase": "review", "step": 0, "stability": 20.0,
      "difficulty": 5.0, "due": 33696000, "last_review": 31968000 }
  ],
  "scenarios": [
    {
      "name": "limits-keep-the-riskiest-reviews",
      "order": "lowest_retrievability",
      "limits": { "new_items": 2, "reviews": 4,
                  "new_items_count_as_reviews": false,
                  "new_item_placement": "after_reviews" },
      "studied": { "new_items": 0, "reviews": 0 },
      "expect": { "queue": ["relearning-0", "learning-0", "review-6"],
                  "steps": 2, "reviews": 4, "new_items": 2,
                  "reviews_held_back": 3, "new_items_held_back": 2 }
    }
  ]
}
```

A card with `phase` `new` has `null` stability, difficulty and last review.
A limit of `null` means no limit. Everything in `expect` is compared exactly.

To build the queue:

1. Keep the cards with `due <= now`, and split them by phase: steps
   (`learning` and `relearning`), reviews, and new items.
2. Sort the steps by `due`. Sort the reviews by `order`: for
   `lowest_retrievability`, ascending predicted recall at `now`; for
   `due_time`, ascending `due`. Both sorts are stable, and new items keep
   the order they were supplied in.
3. Work out the room left today:

   ```text
   review_room = reviews limit - studied.reviews
   if new_items_count_as_reviews: review_room -= studied.new_items
   keep the first review_room reviews

   new_room = new_items limit - studied.new_items
   if new_items_count_as_reviews: new_room = min(new_room, review_room - reviews kept)
   keep the first new_room new items
   ```

   Nothing goes below zero. Steps are never limited.
4. The queue is the steps, then the reviews and new items merged by
   `new_item_placement`: `after_reviews`, `before_reviews`, or `spread`,
   where new item `i` (counting from 0) of `n` goes after the first
   `(i + 1) * reviews / (n + 1)` reviews, by integer division.

## Forecast file

`forecast-canonical.json` holds one deck, in the session file's card format,
and scenarios that each forecast the study load from `now`. A scenario gives
a `config` as in the scheduler files (default parameters), the number of
`days`, and `new_items_per_day`. `expect` is one entry per day:

```json
{ "start": 34610000, "new_items": 2, "steps": 4, "reviews": 4,
  "expected_forgotten": 0.6271 }
```

Counts and `start` are compared exactly, `expected_forgotten` within
tolerance.

To build the forecast:

1. Day 0 starts at the start of the learner's day containing `now` if the
   config has a day boundary, and at `now` otherwise. Day `d` starts
   `d * 86400` seconds later. A time belongs to the day whose 24 hours
   contain it; times past the last day are outside the forecast.
2. Take each card in turn. Its first review is at `max(due, now)`. For a
   `new` card it is also no earlier than the start of day
   `k / new_items_per_day` (integer division), where `k` counts the new
   cards before it; with `new_items_per_day` of 0, new cards are skipped.
3. While the review time is inside the forecast: add one to that day's
   `new_items`, `steps` or `reviews` according to the card's phase (`steps`
   for `learning` and `relearning`); for a `review` card also add one minus
   its predicted recall at that time to `expected_forgotten`; then review
   the card there with `good`, and move to its new due time.

## Grading file

`grading-canonical.json` is a list of `cases`, each a `policy`, a `response`
and the rating to `expect`:

```json
{ "policy": { "fast_secs": 2.0, "slow_secs": 10.0 },
  "response": { "correct": true, "hints_used": 0, "response_secs": 1.5 },
  "expect": "easy" }
```

Either threshold and `response_secs` may be `null`. The rules, in order:

1. Not correct: `again`.
2. Any hints used, or a time at or above `slow_secs`: `hard`.
3. A time at or below `fast_secs`: `easy`.
4. Otherwise `good`.

A threshold that is `null`, or a `null` time, never matches.

## Calibration file

Each scenario in `calibration-canonical.json` gives either `histories` to
predict from, or `predictions` directly, and a number of `bins`. `expect`
holds `log_loss`, `brier_score` and `curve`, and for `histories` also the
`predictions`. Floats are compared within tolerance, counts exactly.

**Predictions.** A history is a list of `{ "rating", "at" }`, one item's
reviews, and `parameters` is the model's as in the scheduler files. For
each history: sort by `at` (stably), then walk it, tracking the memory
state with the model alone (no steps, no scheduler). The first review sets
the initial state. For each later review, elapsed days is the time since
the previous review, never negative. If that is at least one day, the
review is scored: emit `[predicted recall before the review, recalled]`,
where recalled means any rating but `again`. Then update the state, whether
or not the review was scored. The predictions of several histories are
concatenated in the order given.

**Metrics.** Drop any prediction that is not a number, and clamp the rest
to 0..1.

- `log_loss`: clamp `p` to `[1e-9, 1 - 1e-9]`; the loss is `-ln(p)` if
  recalled and `-ln(1 - p)` if not; take the mean.
- `brier_score`: the mean of `(p - outcome)^2`, with outcome 1 or 0.
- `curve`: a prediction falls in band `min(floor(p * bins), bins - 1)`.
  For each band with at least one prediction, in order: `predicted` is the
  mean prediction, `observed` the fraction recalled, `count` the number.
  With zero bins the curve is empty.

With no predictions, `log_loss` and `brier_score` are `null`.

## Retention file

Each scenario in `retention-canonical.json` gives a `config` and
`parameters` as in the scheduler files, a list of `targets`, a
`horizon_days` and a number of `items`. `expect` has one entry per target:

```json
{ "retention": 0.9, "reviews": 9.95, "lapses": 0.74, "average_recall": 0.9534 }
```

All four are compared within tolerance.

For each target, simulate items `0` to `items - 1` and average over them.
For item `i`, with `mix` the function given under "Interval fuzz":

1. Create a new card at time 0 whose own retention target is the target
   being simulated. Review it at time 0 with `good`. That is one review.
2. Repeat, with `at` the card's due time:
   - For each whole day `k` from 1 to `horizon_days` not yet sampled, in
     order, while `k * 86400 <= at`: add the card's predicted recall at
     time `k * 86400` to the recall total.
   - If `at >= horizon_days * 86400`, the item is finished.
   - Choose the rating. For a card in the `review` phase, take its
     predicted recall `p` at `at` and the item's next draw `u`: `good` if
     `u < p`, otherwise `again`, which is one lapse. For a card in
     `learning` or `relearning`, `good`, with no draw.
   - Review the card at `at` with that rating. That is one review.
3. The item's `j`th draw, counting from 0, is
   `(mix(mix(i) XOR j) >> 11) / 2^53`.

`reviews` and `lapses` are the totals divided by `items`, and
`average_recall` is the recall total divided by `items * horizon_days`.
Every target uses the same draws.

## Storage file

`storage-canonical.json` fixes how a card and a review log are stored as
JSON, so data written by one implementation can be read by another and by
later versions. `storage_version` is the version current implementations
write.

A card:

```json
{ "version": 1, "phase": "review", "step": 0,
  "memory": { "stability": 38.905, "difficulty": 1.0 },
  "due": 1704060800, "last_review": 1700691200,
  "reps": 7, "lapses": 2, "desired_retention": null }
```

A review log:

```json
{ "version": 1, "rating": "again", "reviewed_at": 1700691200,
  "elapsed_days": 8.0, "retrievability": 0.9012, "phase": "review",
  "scheduled_secs": 600, "desired_retention": 0.85,
  "response": { "correct": false, "hints_used": 2, "response_secs": 14.5 } }
```

Each `valid` case has a `type` (`card` or `review_log`), a `stored` form to
load, and the `canonical` form it must be written back as. Each `invalid`
case has a `stored` form that loading must refuse.

Writing:

- Always write `version`, every field, and `null` for a missing value.
- `phase` is `new`, `learning`, `review` or `relearning`; `rating` is
  `again`, `hard`, `good` or `easy`. Times are whole seconds.

Reading:

- A missing `version` is version 1. Refuse any version other than those
  the implementation knows.
- `memory`, `last_review`, `desired_retention`, `elapsed_days`,
  `retrievability` and `response` may be absent, which means `null`. Every
  other field is required.
- Accept `phase` and `rating` names with a capital first letter, which
  early builds wrote. Ignore fields that are not known.
- Refuse a `new` card that has `memory` or `last_review`, and any other
  card that lacks either. Refuse a stability that is not a positive number
  and a retention target outside 0 to 1, exclusive.

When the stored shape changes, the version goes up, the new version's
cases are added here, and the old ones stay: every implementation must
keep reading what earlier versions wrote.

## Changing the vectors

- **Reference file:** edit the scenarios in `generate_reference.py` and run
  it (`pip install fsrs==6.3.4`). Never edit the JSON by hand or regenerate
  it from this engine: its value is that it comes from elsewhere.
- **Canonical files:** for the scheduler file, add a scenario with `rating`
  and `at` for each review and no `expect`, then run
  `REPS_BLESS_VECTORS=1 cargo test --test conformance` in `rust/` to fill in
  the expectations. `"at": "due"` reviews the card the moment it falls due,
  and is replaced by the time when the file is regenerated. Do the same
  after a deliberate behaviour change, and review the diff: every changed
  number is a change every port must follow. For the other canonical files,
  add a scenario or case without `expect` and run the same command.
- **Storage file:** edit it by hand. It is never regenerated, because it
  is a promise about data already stored.
