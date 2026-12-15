//! Pantry op-model fixtures (#189, FR-016, SC-007), checked against a small
//! reference model of ADR-025's field merge rules.
//!
//! The model implements only what the fixtures need: happened-before from
//! §6.1 (same stream by `(seq, index)`, other streams by the batch
//! `frontier`), causal closure on delivery, and §6.6's field rule (the value
//! is the maximal write with the highest HLC order, ties by op `id`; every
//! other maximal write is a conflict row). It is test code, not the
//! production merge: remote apply is #195, which must pass these fixtures too.
//!
//! Every fixture is delivered in every permutation of its batches, and each
//! permutation again with one batch delivered twice; every run must produce
//! the fixture's expected fields and conflict rows.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use serde_json::{Value, json};

/// Every pantry field (`deleted` included), in name order.
const PANTRY_FIELDS: [&str; 7] = ["deleted", "expiry", "name", "par", "present", "qty", "unit"];

#[derive(Clone, Debug)]
struct Write {
    stream: String,
    seq: u64,
    idx: usize,
    frontier: BTreeMap<String, u64>,
    order: (u64, u64, String),
    id: String,
    value: Value,
}

fn happened_before(a: &Write, b: &Write) -> bool {
    if a.stream == b.stream {
        (a.seq, a.idx) < (b.seq, b.idx)
    } else {
        b.frontier.get(&a.stream).is_some_and(|n| *n >= a.seq)
    }
}

/// One device applying batches as they arrive.
#[derive(Default)]
struct Device {
    applied: HashMap<String, u64>,
    pending: Vec<Value>,
    maximal: BTreeMap<(String, String), Vec<Write>>,
}

impl Device {
    fn deliver(&mut self, batch: &Value) {
        let (stream, seq) = key(batch);
        let known = self.applied.get(&stream).is_some_and(|n| *n >= seq)
            || self.pending.iter().any(|p| key(p) == (stream.clone(), seq));
        if known {
            return; // A duplicate delivery is a no-op.
        }
        self.pending.push(batch.clone());
        while let Some(i) = self.pending.iter().position(|b| self.closed(b)) {
            let b = self.pending.remove(i);
            self.apply(&b);
        }
    }

    fn closed(&self, batch: &Value) -> bool {
        let (stream, seq) = key(batch);
        let through = |s: &str| self.applied.get(s).copied().unwrap_or(0);
        through(&stream) == seq - 1 && frontier(batch).iter().all(|(s, n)| through(s) >= *n)
    }

    fn apply(&mut self, batch: &Value) {
        let (stream, seq) = key(batch);
        let frontier = frontier(batch);
        for (idx, op) in batch["ops"].as_array().unwrap().iter().enumerate() {
            assert_eq!(op["op"], "put");
            let eid = op["eid"].as_str().unwrap().to_owned();
            let mut writes: Vec<(String, Value)> = op["set"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(f, v)| (f.clone(), v.clone()))
                .collect();
            if let Some(unset) = op["unset"].as_array() {
                writes.extend(
                    unset
                        .iter()
                        .map(|f| (f.as_str().unwrap().to_owned(), Value::Null)),
                );
            }
            for (field, value) in writes {
                let w = Write {
                    stream: stream.clone(),
                    seq,
                    idx,
                    frontier: frontier.clone(),
                    order: (
                        op["hlc"]["w"].as_u64().unwrap(),
                        op["hlc"]["c"].as_u64().unwrap(),
                        op["id"].as_str().unwrap().to_owned(),
                    ),
                    id: op["id"].as_str().unwrap().to_owned(),
                    value,
                };
                let max = self.maximal.entry((eid.clone(), field)).or_default();
                // Causal delivery: nothing already applied happened after `w`.
                assert!(max.iter().all(|m| !happened_before(&w, m)));
                max.retain(|m| !happened_before(m, &w));
                max.push(w);
            }
        }
        self.applied.insert(stream, seq);
    }

    /// Per entity: every field's value and the conflict rows.
    fn state(&self, fields: &[&str]) -> BTreeMap<String, Value> {
        let eids: BTreeSet<&String> = self.maximal.keys().map(|(e, _)| e).collect();
        eids.into_iter()
            .map(|eid| {
                let mut values = serde_json::Map::new();
                let mut conflicts = Vec::new();
                for field in fields {
                    let Some(max) = self.maximal.get(&(eid.clone(), (*field).to_owned())) else {
                        values.insert((*field).to_owned(), Value::Null);
                        continue;
                    };
                    let winner = max.iter().max_by(|a, b| a.order.cmp(&b.order)).unwrap();
                    values.insert((*field).to_owned(), winner.value.clone());
                    for m in max.iter().filter(|m| m.id != winner.id) {
                        conflicts.push(json!({"field": field, "op": m.id}));
                    }
                }
                conflicts.sort_by_key(|c| (c["field"].to_string(), c["op"].to_string()));
                (
                    eid.clone(),
                    json!({"fields": values, "conflicts": conflicts}),
                )
            })
            .collect()
    }
}

fn key(batch: &Value) -> (String, u64) {
    (
        batch["stream"].as_str().unwrap().to_owned(),
        batch["seq"].as_u64().unwrap(),
    )
}

fn frontier(batch: &Value) -> BTreeMap<String, u64> {
    batch["frontier"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(s, n)| (s.clone(), n.as_u64().unwrap()))
        .collect()
}

fn permutations(n: usize) -> Vec<Vec<usize>> {
    fn go(prefix: &mut Vec<usize>, left: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) {
        if left.is_empty() {
            out.push(prefix.clone());
            return;
        }
        for i in 0..left.len() {
            let x = left.remove(i);
            prefix.push(x);
            go(prefix, left, out);
            prefix.pop();
            left.insert(i, x);
        }
    }
    let mut out = Vec::new();
    go(&mut Vec::new(), &mut (0..n).collect(), &mut out);
    out
}

/// Deliver `batches` in every order, and every order with one batch twice
/// (right after itself and again at the end); returns the runs checked.
fn check(name: &str, batches: &[Value], fields: &[&str], expect: &Value) -> usize {
    let expect: BTreeMap<String, Value> = expect
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| (k.clone(), normalized(v)))
        .collect();
    let mut runs = 0;
    for order in permutations(batches.len()) {
        let mut plans = vec![order.clone()];
        for (pos, b) in order.iter().enumerate() {
            let mut twice = order.clone();
            twice.insert(pos + 1, *b);
            twice.push(*b);
            plans.push(twice);
        }
        for plan in plans {
            let mut device = Device::default();
            for i in &plan {
                device.deliver(&batches[*i]);
            }
            assert!(
                device.pending.is_empty(),
                "{name}: {plan:?} left batches pending"
            );
            let got: BTreeMap<String, Value> = device
                .state(fields)
                .into_iter()
                .map(|(k, v)| (k, normalized(&v)))
                .collect();
            assert_eq!(got, expect, "{name}: delivery order {plan:?}");
            runs += 1;
        }
    }
    runs
}

fn normalized(state: &Value) -> Value {
    let mut conflicts = state["conflicts"].as_array().cloned().unwrap_or_default();
    conflicts.sort_by_key(|c| (c["field"].to_string(), c["op"].to_string()));
    json!({"fields": state["fields"], "conflicts": conflicts})
}

fn fixtures() -> Vec<(String, Value)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pantry-ops");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    files
        .into_iter()
        .map(|p| {
            let name = p.file_stem().unwrap().to_string_lossy().into_owned();
            let v: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
            (name, v)
        })
        .collect()
}

#[test]
fn every_pantry_fixture_merges_to_its_expected_state_in_every_delivery_order() {
    let all = fixtures();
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
        let runs = check(name, batches, &PANTRY_FIELDS, &f["expect"]);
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
    assert_eq!(check("toy-seq", &batches, &["x"], &expect), 2 + 2 * 2);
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
        check("toy-concurrent", &batches, &["x", "y"], &expect),
        6 * 4
    );

    // A write that saw the other is not a conflict.
    let batches = [
        toy_put("a", 1, json!({}), "a1", 10, json!({"x": 1})),
        toy_put("b", 1, json!({"a": 1}), "b1", 11, json!({"x": 2})),
    ];
    let expect = json!({"e": {"fields": {"x": 2}, "conflicts": []}});
    check("toy-saw", &batches, &["x"], &expect);
}
