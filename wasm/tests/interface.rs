//! The JSON interface, called natively. The conformance vectors run through
//! this interface too, from the JavaScript package's tests.

use serde_json::{json, Value};

/// Sends a request and returns what is under `ok`.
fn ok(request: Value) -> Value {
    let response: Value = serde_json::from_str(&reps_wasm::call(&request.to_string())).unwrap();
    assert!(
        response.get("error").is_none(),
        "{request} was refused: {response}"
    );
    response["ok"].clone()
}

/// Sends a request that must be refused and returns the reason.
fn refused(request: Value) -> String {
    let response: Value = serde_json::from_str(&reps_wasm::call(&request.to_string())).unwrap();
    assert!(response.get("ok").is_none(), "{request} was accepted");
    response["error"].as_str().unwrap().to_owned()
}

#[test]
fn reviews_a_card_like_the_crate_does() {
    use reps::{Card, Rating, Scheduler};

    let now = 1_700_000_000;
    let card = ok(json!({ "op": "card_new", "now": now }));
    assert_eq!(card, serde_json::to_value(Card::new(now)).unwrap());

    let reviewed = ok(json!({ "op": "review", "card": card, "rating": "good", "now": now }));
    let expected = Scheduler::default().review(&Card::new(now), Rating::Good, now);
    assert_eq!(
        reviewed["card"],
        serde_json::to_value(expected.card).unwrap()
    );
    assert_eq!(reviewed["log"], serde_json::to_value(expected.log).unwrap());
}

#[test]
fn a_card_survives_many_trips_through_json_unchanged() {
    use reps::{Card, Rating, Scheduler};

    let scheduler = Scheduler::default();
    let mut native = Card::new(0);
    let mut through_json = ok(json!({ "op": "card_new", "now": 0 }));
    for rating in [Rating::Good, Rating::Good, Rating::Hard, Rating::Again] {
        let at = native.due + 3_600;
        native = scheduler.review(&native, rating, at).card;
        let request = json!({ "op": "review", "card": through_json, "rating": rating, "now": at });
        through_json = ok(request)["card"].clone();
    }
    assert_eq!(through_json, serde_json::to_value(native).unwrap());
}

#[test]
fn scheduler_options_default_and_are_checked() {
    let resolved = ok(json!({ "op": "scheduler" }));
    assert_eq!(resolved["config"]["desired_retention"], 0.9);
    assert_eq!(resolved["parameters"].as_array().unwrap().len(), 21);

    let custom = json!({ "config": { "desired_retention": 0.8, "fuzz_intervals": true } });
    let resolved = ok(json!({ "op": "scheduler", "scheduler": custom }));
    assert_eq!(resolved["config"]["desired_retention"], 0.8);
    assert_eq!(resolved["config"]["fuzz_intervals"], true);
    assert_eq!(resolved["config"]["maximum_interval_days"], 36_500);

    let misspelt = json!({ "config": { "desiredRetention": 0.8 } });
    assert!(refused(json!({ "op": "scheduler", "scheduler": misspelt })).contains("unknown field"));
    let out_of_range = json!({ "config": { "desired_retention": 1.5 } });
    refused(json!({ "op": "scheduler", "scheduler": out_of_range }));
    let too_few = json!({ "parameters": [1.0, 2.0] });
    assert!(refused(json!({ "op": "scheduler", "scheduler": too_few })).contains("21"));
}

#[test]
fn queue_and_session_answer_with_positions() {
    let new = ok(json!({ "op": "card_new", "now": 0 }));
    let later = ok(json!({ "op": "card_new", "now": 500 }));
    let cards = json!([later, new, new]);

    let queue = ok(json!({ "op": "due_queue", "cards": cards, "now": 100 }));
    assert_eq!(queue, json!([1, 2]));

    let limits = json!({ "new_items": 1 });
    let session = ok(json!({ "op": "session", "cards": cards, "now": 100, "limits": limits }));
    assert_eq!(session["queue"], json!([1]));
    assert_eq!(session["new_items_held_back"], 1);

    // `null` lifts a limit; leaving it out keeps the default of 20.
    let many: Vec<Value> = (0..30).map(|_| new.clone()).collect();
    let session = ok(json!({ "op": "session", "cards": many, "now": 100 }));
    assert_eq!(session["new_items"], 20);
    let unlimited = json!({ "new_items": null, "reviews": null });
    let request = json!({ "op": "session", "cards": many, "now": 100, "limits": unlimited });
    assert_eq!(ok(request)["new_items"], 30);
}

#[test]
fn the_smaller_operations_answer() {
    let info = ok(json!({ "op": "info" }));
    assert_eq!(info["storage_version"], reps::STORAGE_VERSION);
    assert_eq!(info["default_parameters"].as_array().unwrap().len(), 21);

    let boundary = json!({ "utc_offset_secs": 0, "rollover_hour": 4 });
    let start = ok(json!({ "op": "start_of_day", "day_boundary": boundary, "at": 86_400 }));
    assert_eq!(start, 4 * 3_600);

    let response = json!({ "correct": true, "hints_used": 1, "response_secs": null });
    assert_eq!(ok(json!({ "op": "grade", "response": response })), "hard");

    let predictions = json!([[0.9, true], [0.6, false]]);
    assert!(ok(json!({ "op": "log_loss", "predictions": predictions })).is_f64());
    let curve = ok(json!({ "op": "calibration_curve", "predictions": predictions, "bins": 10 }));
    assert_eq!(curve.as_array().unwrap().len(), 2);

    let fitted = ok(json!({ "op": "fit", "histories": [] }));
    assert_eq!(fitted["outcome"], "too_few_reviews");
    assert_eq!(fitted["loss"], Value::Null);

    let outcomes = ok(json!({
        "op": "compare_retention", "targets": [0.8, 0.9], "horizon_days": 30, "items": 20,
    }));
    assert!(outcomes[0]["reviews"].as_f64() < outcomes[1]["reviews"].as_f64());
}

#[test]
fn bad_requests_are_refused_not_fatal() {
    assert!(refused(json!({ "op": "no_such_thing" })).contains("unknown variant"));
    refused(json!({ "op": "card_new", "now": 1.5 }));
    refused(json!({ "op": "card_load", "card": { "version": 99 } }));
    let response: Value = serde_json::from_str(&reps_wasm::call("not json")).unwrap();
    assert!(response["error"].is_string());
}

#[test]
fn the_exported_functions_carry_a_call() {
    use reps_wasm::abi::{reps_alloc, reps_call, reps_response};

    for request in [r#"{"op":"card_new","now":7}"#, ""] {
        let pointer = reps_alloc(request.len());
        // SAFETY: `pointer` is a fresh allocation of `request.len()` bytes,
        // given to `reps_call` once, and the response is read before the
        // next call.
        let response = unsafe {
            std::ptr::copy_nonoverlapping(request.as_ptr(), pointer, request.len());
            let len = reps_call(pointer, request.len());
            std::slice::from_raw_parts(reps_response(), len).to_vec()
        };
        assert_eq!(
            String::from_utf8(response).unwrap(),
            reps_wasm::call(request)
        );
    }
}
