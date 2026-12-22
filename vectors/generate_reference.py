"""Writes scheduler-reference.json from the Python FSRS reference implementation.

    pip install fsrs==6.3.4
    python generate_reference.py

Reviews in the long-interval phase fall a whole number of days after the
previous review. The reference truncates elapsed time to whole days and this
engine uses exact elapsed time, so those are the reviews both agree on.
"""

import json
from datetime import datetime, timedelta, timezone
from pathlib import Path

from fsrs import Card, Rating, Scheduler

ORIGIN = datetime(2026, 1, 1, tzinfo=timezone.utc)
DAY = 86_400
RATINGS = {"again": Rating.Again, "hard": Rating.Hard, "good": Rating.Good, "easy": Rating.Easy}
DEFAULT_CONFIG = {
    "desired_retention": 0.9,
    "learning_steps": [60, 600],
    "relearning_steps": [600],
    "maximum_interval_days": 36_500,
}

# Each review is (rating, gap): seconds after the previous review, or "due"
# to review at the moment the card falls due.
SCENARIOS = [
    {
        "name": "default-config",
        "description": "Learning steps, growing intervals, a lapse and relearning, a long overdue review and an early one.",
        "config": {},
        "reviews": [
            ("good", 0), ("good", "due"), ("good", "due"), ("good", "due"), ("hard", "due"),
            ("easy", "due"), ("again", "due"), ("again", "due"), ("good", "due"), ("good", "due"),
            ("good", 400 * DAY), ("easy", 2 * DAY), ("again", "due"), ("hard", "due"), ("good", "due"),
        ],
    },
    {
        "name": "no-steps-lower-retention-capped-interval",
        "description": "No learning or relearning steps, an 85% target and a 180-day cap.",
        "config": {"desired_retention": 0.85, "learning_steps": [], "relearning_steps": [], "maximum_interval_days": 180},
        "reviews": [
            ("again", 0), ("hard", 1 * DAY), ("good", 3 * DAY), ("easy", 2 * DAY), ("again", 40 * DAY),
            ("good", 1 * DAY), ("good", 100 * DAY), ("easy", "due"), ("easy", "due"), ("easy", "due"),
        ],
    },
    {
        "name": "same-day-reviews",
        "description": "Reviews minutes and hours apart in the long-interval phase, at a 95% target.",
        "config": {"desired_retention": 0.95},
        "reviews": [("easy", 0), ("good", 3600), ("again", 7200), ("hard", 300), ("good", "due"), ("easy", 5 * DAY), ("hard", 60)],
    },
    {
        "name": "three-learning-steps-two-relearning-steps",
        "description": "Longer step lists: Hard repeats a step, Again restarts them.",
        "config": {"learning_steps": [60, 300, 3600], "relearning_steps": [120, 1200]},
        "reviews": [
            ("hard", 0), ("hard", "due"), ("good", "due"), ("again", "due"), ("good", "due"), ("good", "due"),
            ("good", "due"), ("good", "due"), ("again", "due"), ("hard", "due"), ("good", "due"), ("good", "due"),
            ("good", "due"),
        ],
    },
]


def run(scenario):
    config = {**DEFAULT_CONFIG, **scenario["config"]}
    scheduler = Scheduler(
        desired_retention=config["desired_retention"],
        learning_steps=tuple(timedelta(seconds=s) for s in config["learning_steps"]),
        relearning_steps=tuple(timedelta(seconds=s) for s in config["relearning_steps"]),
        maximum_interval=config["maximum_interval_days"],
        enable_fuzzing=False,
    )
    card, at, reviews = Card(), 0, []
    for rating, gap in scenario["reviews"]:
        at = int((card.due - ORIGIN).total_seconds()) if gap == "due" else at + gap
        card, _ = scheduler.review_card(card, RATINGS[rating], ORIGIN + timedelta(seconds=at))
        reviews.append({
            "rating": rating,
            "at": at,
            "expect": {
                "phase": card.state.name.lower(),
                "stability": card.stability,
                "difficulty": card.difficulty,
                "due": int((card.due - ORIGIN).total_seconds()),
            },
        })
    return {
        "name": scenario["name"],
        "description": scenario["description"],
        "config": config,
        "parameters": None,
        "card": {"created_at": 0, "desired_retention": None},
        "reviews": reviews,
    }


document = {
    "format": 1,
    "source": "Python fsrs 6.3.4, fuzzing disabled",
    "scenarios": [run(scenario) for scenario in SCENARIOS],
}
path = Path(__file__).with_name("scheduler-reference.json")
path.write_text(json.dumps(document, indent=2) + "\n")
print(f"wrote {path}")
