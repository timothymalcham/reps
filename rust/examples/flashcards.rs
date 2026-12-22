//! A simulated flashcard deck: study sessions, a missed month, a backlog.
//!
//! Run with `cargo run --example flashcards`.

use reps::grading::{GradingPolicy, Response};
use reps::{calibration, Card, QueueOrder, Rating, Retention, Scheduler, SECS_PER_DAY};

struct Flashcard {
    front: &'static str,
    card: Card,
}

fn main() {
    let scheduler = Scheduler::default();
    let start = 1_700_000_000;
    let mut deck: Vec<Flashcard> = ["bonjour", "merci", "fromage", "chien"]
        .into_iter()
        .map(|front| Flashcard {
            front,
            card: Card::new(start),
        })
        .collect();
    // One item matters more than the rest, so it gets a stricter target.
    let strict = Retention::new(0.95).expect("0.95 is a probability");
    deck[1].card = deck[1].card.with_retention(strict);
    let mut logs = Vec::new();

    // Session 1: grade from what the learner did rather than a self-rating.
    let policy = GradingPolicy {
        fast_secs: Some(2.0),
        slow_secs: Some(12.0),
    };
    let responses = [(true, 1.4), (true, 6.0), (false, 9.0), (true, 15.0)];
    for (item, (correct, secs)) in deck.iter_mut().zip(responses) {
        let response = Response {
            correct,
            hints_used: 0,
            response_secs: Some(secs),
        };
        let reviewed = scheduler.review_response(&item.card, &response, &policy, start);
        println!(
            "{:8} {:?}: next review in {}",
            item.front,
            reviewed.log.rating,
            human(reviewed.log.scheduled_secs)
        );
        item.card = reviewed.card;
        logs.push(reviewed.log);
    }

    // Keep studying whatever is due, a day at a time, for two weeks.
    for day in 0..14 {
        let now = start + day * SECS_PER_DAY + 3_600;
        let queue = scheduler.due_queue(
            deck.iter().map(|f| &f.card).enumerate(),
            now,
            QueueOrder::default(),
        );
        for index in queue {
            let reviewed = scheduler.review(&deck[index].card, Rating::Good, now);
            deck[index].card = reviewed.card;
            logs.push(reviewed.log);
        }
    }

    // The learner disappears for two months. Study the riskiest items first.
    let now = start + 75 * SECS_PER_DAY;
    println!("\nAfter a long absence:");
    let queue = scheduler.due_queue(
        deck.iter().map(|f| &f.card).enumerate(),
        now,
        QueueOrder::default(),
    );
    for index in queue {
        let item = &deck[index];
        let recall = scheduler.retrievability(&item.card, now).unwrap_or(0.0);
        let preview = scheduler.preview(&item.card, now);
        println!(
            "{:8} recall {:>3.0}%   again {:>4}  good {:>4}  easy {:>4}",
            item.front,
            recall * 100.0,
            human(preview.again.log.scheduled_secs),
            human(preview.good.log.scheduled_secs),
            human(preview.easy.log.scheduled_secs),
        );
    }

    let predictions = || logs.iter().filter_map(|log| log.prediction());
    println!(
        "\n{} reviews logged, {} a day or more apart, log loss {:.3}",
        logs.len(),
        predictions().count(),
        calibration::log_loss(predictions()).unwrap_or(f64::NAN)
    );
    for bin in calibration::curve(predictions(), 10) {
        println!(
            "predicted {:>3.0}%  recalled {:>3.0}%  ({} reviews)",
            bin.predicted * 100.0,
            bin.observed * 100.0,
            bin.count
        );
    }
}

fn human(secs: i64) -> String {
    match secs {
        s if s < 3_600 => format!("{}m", s / 60),
        s if s < SECS_PER_DAY => format!("{}h", s / 3_600),
        s => format!("{}d", s / SECS_PER_DAY),
    }
}
