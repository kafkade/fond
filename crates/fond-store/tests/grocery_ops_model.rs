//! Grocery op-model fixtures (#190, FR-017, SC-008), checked against the
//! reference model in `common/ops_model.rs` in every delivery order.

#[path = "common/ops_model.rs"]
mod ops_model;

use std::collections::BTreeMap;

use ops_model::{check, fixtures};
use serde_json::Value;

/// Every field of a kind (`deleted` included), in name order.
fn fields(entity: &str) -> &'static [&'static str] {
    match entity {
        "grocery_list" => &["deleted", "name"],
        "grocery_item" => &[
            "aisle", "checked", "deleted", "list", "name", "qty", "recipe", "unit",
        ],
        "pantry_item" => &["deleted", "expiry", "name", "par", "present", "qty", "unit"],
        other => panic!("unexpected entity {other}"),
    }
}

#[test]
fn every_grocery_fixture_merges_to_its_expected_state_in_every_delivery_order() {
    let all = fixtures("grocery-ops");
    let names: Vec<&str> = all.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        all.len(),
        15,
        "the fixture set in contracts/grocery-ops-fixtures.md: {names:?}"
    );
    for (name, f) in &all {
        let batches = f["batches"].as_array().unwrap();
        let mut kinds: BTreeMap<&str, &str> = BTreeMap::new();
        for op in batches.iter().flat_map(|b| b["ops"].as_array().unwrap()) {
            let entity = op["entity"].as_str().unwrap();
            assert_eq!(op["scope"], "household", "{name}");
            assert_eq!(op["schema"], 1, "{name}");
            assert!(op.get("owner").is_none(), "{name}");
            let known = kinds.insert(op["eid"].as_str().unwrap(), entity);
            assert!(known.is_none_or(|k| k == entity), "{name}");
        }
        let expect = f["expect"].as_object().unwrap();
        assert_eq!(expect.len(), kinds.len(), "{name}: every entity is checked");
        // Each kind has its own fields, and causal delivery needs whole
        // batches, so check one kind at a time over the same deliveries.
        for kind in ["grocery_list", "grocery_item", "pantry_item"] {
            let mine: serde_json::Map<String, Value> = expect
                .iter()
                .filter(|(eid, _)| kinds[eid.as_str()] == kind)
                .map(|(eid, state)| (eid.clone(), state.clone()))
                .collect();
            if mine.is_empty() {
                continue;
            }
            let only = |eid: &str| kinds[eid] == kind;
            let runs = check(name, batches, fields(kind), &Value::Object(mine), &only);
            println!("{name} {kind}: {runs} delivery orders");
        }
    }
}
