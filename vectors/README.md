# Conformance vectors

Every language implementation of the engine must pass these. They are plain
JSON, so a port needs only a JSON parser and its own scheduler.

| File | Source | Covers |
| --- | --- | --- |
| `scheduler-reference.json` | Python `fsrs` 6.3.4 | The FSRS-6 model and step logic, checked against an independent implementation |
| `scheduler-canonical.json` | The Rust implementation in `rust/` | Behaviour the reference does not have: exact elapsed time, per-item retention targets, day boundaries, clock skew, non-default parameters |

A failure against the reference file means the model is wrong. A failure
against the canonical file means the port differs from the Rust
implementation, which defines this engine's behaviour where it goes beyond
the reference.

Not covered yet: the due queue, grading, calibration metrics and parameter
fitting.

## Format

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

## Changing the vectors

- **Reference file:** edit the scenarios in `generate_reference.py` and run
  it (`pip install fsrs==6.3.4`). Never edit the JSON by hand or regenerate
  it from this engine: its value is that it comes from elsewhere.
- **Canonical file:** add a scenario with `rating` and `at` for each review
  and no `expect`, then run
  `REPS_BLESS_VECTORS=1 cargo test --test conformance` in `rust/` to fill in
  the expectations. Do the same after a deliberate behaviour change, and
  review the diff: every changed number is a change every port must follow.
