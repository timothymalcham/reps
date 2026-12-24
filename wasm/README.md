# The engine as a WebAssembly module

This crate puts the [Rust engine](../rust) behind one function, a JSON
request in and a JSON response out, and compiles it to a WebAssembly module
with no imports. It is what a language binds to when it would rather load
the engine than port it. The [JavaScript package](../js) is the first such
binding, and the place to look for a worked example.

```text
cargo build --lib --release --target wasm32-unknown-unknown
```

## Making a call

The module exports its `memory` and three functions:

1. `reps_alloc(len)` returns a pointer to `len` bytes. Write the request
   there as UTF-8 JSON.
2. `reps_call(pointer, len)` answers it and returns the response's length.
3. `reps_response()` returns a pointer to the response, UTF-8 JSON, valid
   until the next call.

The module frees the request and owns the response, so a binding never
frees anything. Look the memory's buffer up again after `reps_call`: the
memory may have grown.

To try requests without WebAssembly:

```text
echo '{"op":"card_new","now":0}' | cargo run --example call
```

## Requests and responses

A request is an object with an `op` and that operation's fields. The
response is `{"ok": result}`, or `{"error": "why"}` if the request was
refused. Nothing is kept between calls.

Cards and review logs are in the stored form
[`vectors/README.md`](../vectors/README.md) specifies, and are checked on
the way in. Times are whole Unix seconds.

Operations that schedule take an optional `scheduler`:

```json
{ "config": { "desired_retention": 0.9, "learning_steps": [60, 600],
              "relearning_steps": [600], "maximum_interval_days": 36500,
              "day_boundary": null, "fuzz_intervals": false },
  "parameters": null }
```

Anything left out takes its default, and `parameters` is the 21 FSRS-6
parameters or `null` for the defaults. A field that is not known is
refused, so a misspelling cannot pass as a default.

| `op` | Fields | Result |
| --- | --- | --- |
| `info` | | `{ version, storage_version, default_parameters }` |
| `scheduler` | `scheduler` | `{ config, parameters }` with defaults filled in |
| `card_new` | `now`, `desired_retention`? | card |
| `card_load` | `card` | the card in its current stored form |
| `card_set_due` | `card`, `due` | card |
| `card_set_retention` | `card`, `desired_retention` (or `null`) | card |
| `card_reset` | `card`, `now` | card |
| `log_load` | `log` | the log in its current stored form |
| `review` | `scheduler`?, `card`, `rating`, `now` | `{ card, log }` |
| `review_response` | `scheduler`?, `card`, `response`, `policy`?, `now` | `{ card, log }` |
| `preview` | `scheduler`?, `card`, `now` | `{ again, hard, good, easy }`, each `{ card, log }` |
| `retrievability` | `scheduler`?, `card`, `at` | number, or `null` for a new card |
| `replay` | `scheduler`?, `card`, `history` | card |
| `reschedule` | `scheduler`?, `card` | card |
| `leech_alert` | `card`, `log`, `threshold` | boolean |
| `due_queue` | `scheduler`?, `cards`, `now`, `order`? | positions in `cards`, in study order |
| `session` | `scheduler`?, `cards`, `now`, `order`?, `limits`?, `studied`? | `{ queue, steps, reviews, new_items, reviews_held_back, new_items_held_back }`, `queue` being positions in `cards` |
| `forecast` | `scheduler`?, `cards`, `now`, `days`, `new_items_per_day`? | one `{ start, new_items, steps, reviews, expected_forgotten }` per day |
| `compare_retention` | `scheduler`?, `targets`, `horizon_days`?, `items`? | one `{ retention, reviews, lapses, average_recall }` per target |
| `studied_since` | `logs`, `start_of_day` | `{ new_items, reviews }` |
| `start_of_day`, `end_of_day` | `day_boundary`, `at` | time |
| `grade` | `response`, `policy`? | rating |
| `predictions` | `history`, `parameters`? | `[[predicted, recalled], ...]` |
| `log_loss`, `brier_score` | `predictions` | number, or `null` for none |
| `calibration_curve` | `predictions`, `bins` | one `{ predicted, observed, count }` per band |
| `fit` | `histories`, `options`? | `{ parameters, outcome, reviews, default_loss, loss }` |

- A `history` is a list of `{ "rating", "reviewed_at" }`; review logs
  qualify as they are.
- `order` is `lowest_retrievability` (the default) or `due_time`.
- `limits` is `{ new_items, reviews, new_items_count_as_reviews,
  new_item_placement }`. A limit left out takes its default; `null` means
  no limit. The placement is `after_reviews`, `spread` or `before_reviews`.
- `fit`'s `options` are `{ min_reviews, prior_weight }` and its `outcome`
  is `fitted` or `too_few_reviews`.

## Tests

`cargo test` checks the interface natively, including the three exported
functions. The conformance vectors run through it from the JavaScript
package's tests, inside a real WebAssembly instance.
