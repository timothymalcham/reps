#![cfg(feature = "serde")]

use reps::grading::{GradingPolicy, Response};
use reps::{Card, Config, Retention, Scheduler};

#[test]
fn persisted_types_round_trip_through_json() {
    let scheduler = Scheduler::default();
    let card = Card::new(0).with_retention(Retention::new(0.95).unwrap());
    let response = Response {
        correct: true,
        hints_used: 0,
        response_secs: Some(3.5),
    };
    let reviewed = scheduler.review_response(&card, &response, &GradingPolicy::default(), 0);

    let card: Card = serde_json::from_str(&serde_json::to_string(&reviewed.card).unwrap()).unwrap();
    assert_eq!(card, reviewed.card);

    let log = serde_json::to_string(&reviewed.log).unwrap();
    assert_eq!(
        serde_json::from_str::<reps::ReviewLog>(&log).unwrap(),
        reviewed.log
    );

    let config = serde_json::to_string(scheduler.config()).unwrap();
    assert_eq!(
        serde_json::from_str::<Config>(&config).unwrap(),
        *scheduler.config()
    );
}

#[test]
fn an_out_of_range_retention_target_is_rejected_on_load() {
    assert!(serde_json::from_str::<Retention>("0.9").is_ok());
    assert!(serde_json::from_str::<Retention>("1.5").is_err());
}
