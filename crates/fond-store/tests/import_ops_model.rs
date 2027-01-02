//! Paprika import op-model fixtures (spec 007, FR-006, SC-004), checked
//! against the reference model in `common/ops_model.rs` in every delivery
//! order.

#[path = "common/ops_model.rs"]
mod ops_model;

use std::collections::{BTreeMap, BTreeSet};

use ops_model::{check, fixtures};
use serde_json::Value;

/// The fields checked per kind, in name order
/// (`contracts/import-ops-fixtures.md`).
fn fields(entity: &str) -> &'static [&'static str] {
    match entity {
        "recipe" => &["slug"],
        "source" => &["deleted", "imported", "key", "namespace", "recipe"],
        "rating" => &["deleted", "recipe", "score"],
        "note" => &["body", "deleted", "recipe"],
        "photo" => &["asset", "deleted", "pos", "recipe"],
        other => panic!("unexpected entity {other}"),
    }
}

#[test]
fn every_import_fixture_merges_to_its_expected_state_in_every_delivery_order() {
    let all = fixtures("import-ops");
    let names: Vec<&str> = all.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        all.len(),
        5,
        "the fixture set in contracts/import-ops-fixtures.md: {names:?}"
    );
    for (name, f) in &all {
        let batches = f["batches"].as_array().unwrap();
        let mut kinds: BTreeMap<&str, &str> = BTreeMap::new();
        let mut owners = BTreeSet::new();
        let mut revs = Vec::new();
        for op in batches.iter().flat_map(|b| b["ops"].as_array().unwrap()) {
            let entity = op["entity"].as_str().unwrap();
            assert_eq!(op["schema"], 1, "{name}");
            let personal = matches!(entity, "rating" | "note");
            let scope = if personal { "personal" } else { "household" };
            assert_eq!(op["scope"], scope, "{name}");
            assert_eq!(op.get("owner").is_some(), personal, "{name}");
            if let Some(owner) = op.get("owner") {
                owners.insert(owner.as_str().unwrap());
            }
            let known = kinds.insert(op["eid"].as_str().unwrap(), entity);
            assert!(known.is_none_or(|k| k == entity), "{name}");
            if op["op"] == "rev" {
                revs.push(op);
            }
        }
        assert!(owners.len() <= 1, "{name}: one owner across devices");
        // Each device writes the first revision with no parents; two devices'
        // byte-identical texts count as one head (ADR-025 §6.6).
        let streams: BTreeSet<&str> = batches
            .iter()
            .map(|b| b["stream"].as_str().unwrap())
            .collect();
        assert_eq!(revs.len(), streams.len(), "{name}: one rev per device");
        for rev in &revs {
            assert_eq!(rev["parents"], Value::Array(Vec::new()), "{name}");
            assert_eq!(rev["text"], revs[0]["text"], "{name}");
        }

        let expect = f["expect"].as_object().unwrap();
        assert_eq!(expect.len(), kinds.len(), "{name}: every entity is checked");
        for kind in ["recipe", "source", "photo", "rating", "note"] {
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

/// Two devices converge on one recipe, source, rating, and note; each keeps
/// its own photos; a recipe without a rating or note has neither entity.
#[test]
fn two_devices_converge_on_one_of_each_derived_entity() {
    let all = fixtures("import-ops");
    let count = |f: &Value, kind: &str| {
        f["batches"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|b| b["ops"].as_array().unwrap())
            .filter(|op| op["entity"] == kind)
            .map(|op| op["eid"].as_str().unwrap())
            .collect::<BTreeSet<_>>()
            .len()
    };
    let by_name: BTreeMap<&str, &Value> = all.iter().map(|(n, f)| (n.as_str(), f)).collect();
    let two = by_name["02-same-recipe-two-devices"];
    for kind in ["recipe", "source", "rating", "note"] {
        assert_eq!(count(two, kind), 1, "{kind}");
    }
    assert_eq!(count(two, "photo"), 4, "two photo sets");
    let none = by_name["05-no-rating-or-note"];
    assert_eq!((count(none, "rating"), count(none, "note")), (0, 0));
}
