//! Pantry op-model fixtures (#189, FR-016, SC-007), checked against the
//! reference model in `common/ops_model.rs` in every delivery order.

#[path = "common/ops_model.rs"]
mod ops_model;

use ops_model::{check, fixtures};
use serde_json::{Value, json};

/// Every pantry field (`deleted` included), in name order.
const PANTRY_FIELDS: [&str; 7] = ["deleted", "expiry", "name", "par", "present", "qty", "unit"];

#[test]
fn every_pantry_fixture_merges_to_its_expected_state_in_every_delivery_order() {
    let all = fixtures("pantry-ops");
    let names: Vec<&str> = all.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        all.len(),
        15,
        "the fixture set in contracts/pantry-ops-fixtures.md: {names:?}"
    );
    for (name, f) in &all {
        let batches = f["batches"].as_array().unwrap();
        for b in batches {
            for op in b["ops"].as_array().unwrap() {
                assert_eq!(op["entity"], "pantry_item", "{name}");
                assert_eq!(op["scope"], "household", "{name}");
                assert_eq!(op["schema"], 1, "{name}");
                assert!(op.get("owner").is_none(), "{name}");
            }
        }
        let runs = check(name, batches, &PANTRY_FIELDS, &f["expect"], &|_| true);
        println!("{name}: {runs} delivery orders");
    }
}

// The model itself, on toy entities (T008).

fn toy_put(stream: &str, seq: u64, frontier: Value, id: &str, w: u64, set: Value) -> Value {
    json!({
        "stream": stream, "seq": seq, "frontier": frontier,
        "ops": [{"eid": "e", "entity": "toy", "hlc": {"c": 0, "w": w}, "id": id,
                 "op": "put", "schema": 1, "scope": "household", "set": set}]
    })
}

#[test]
fn the_model_keeps_the_last_write_of_one_stream_without_conflicts() {
    let batches = [
        toy_put("a", 1, json!({}), "a1", 10, json!({"x": 1})),
        toy_put("a", 2, json!({}), "a2", 5, json!({"x": 2})),
    ];
    // Happened-before wins over a lower HLC.
    let expect = json!({"e": {"fields": {"x": 2}, "conflicts": []}});
    assert_eq!(
        check("toy-seq", &batches, &["x"], &expect, &|_| true),
        2 + 2 * 2
    );
}

#[test]
fn the_model_records_concurrent_losers_and_honours_frontiers() {
    let batches = [
        toy_put("a", 1, json!({}), "a1", 10, json!({"x": 1})),
        toy_put("b", 1, json!({}), "b1", 11, json!({"x": 2})),
        toy_put("b", 2, json!({"a": 1}), "b2", 12, json!({"y": 3})),
    ];
    let expect = json!({"e": {"fields": {"x": 2, "y": 3},
                              "conflicts": [{"field": "x", "op": "a1"}]}});
    assert_eq!(
        check("toy-concurrent", &batches, &["x", "y"], &expect, &|_| true),
        6 * 4
    );

    // A write that saw the other is not a conflict.
    let batches = [
        toy_put("a", 1, json!({}), "a1", 10, json!({"x": 1})),
        toy_put("b", 1, json!({"a": 1}), "b1", 11, json!({"x": 2})),
    ];
    let expect = json!({"e": {"fields": {"x": 2}, "conflicts": []}});
    check("toy-saw", &batches, &["x"], &expect, &|_| true);
}
