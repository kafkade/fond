//! Meal plan op-model fixtures (#191, FR-019, SC-009), checked against the
//! reference model in `common/ops_model.rs` in every delivery order.

#[path = "common/ops_model.rs"]
mod ops_model;

use std::collections::BTreeMap;

use ops_model::{check, fixtures};
use serde_json::Value;

/// Every field of a kind (`deleted` included), in name order.
fn fields(entity: &str) -> &'static [&'static str] {
    match entity {
        "meal_plan" => &["deleted", "name", "start"],
        "meal_entry" => &["date", "deleted", "meal", "plan", "recipe"],
        "grocery_list" => &["deleted", "name"],
        "grocery_item" => &[
            "aisle", "checked", "deleted", "list", "name", "qty", "recipe", "unit",
        ],
        other => panic!("unexpected entity {other}"),
    }
}

#[test]
fn every_plan_fixture_merges_to_its_expected_state_in_every_delivery_order() {
    let all = fixtures("plan-ops");
    let names: Vec<&str> = all.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        all.len(),
        13,
        "the fixture set in contracts/plan-ops-fixtures.md: {names:?}"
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
            // Moves carry the whole slot, so a merge can't mix two of them.
            if entity == "meal_entry" && op["op"] == "put" {
                let set = op["set"].as_object().unwrap();
                assert_eq!(set.contains_key("date"), set.contains_key("meal"), "{name}");
            }
        }
        // Recipe revisions have their own rules; only their dependents are
        // checked here.
        let expect = f["expect"].as_object().unwrap();
        let checked = kinds.values().filter(|k| **k != "recipe").count();
        assert_eq!(expect.len(), checked, "{name}: every entity is checked");
        for kind in ["meal_plan", "meal_entry", "grocery_list", "grocery_item"] {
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
