# Contract: pantry op-model fixtures (FR-016)

Fixture files live in `crates/fond-store/tests/fixtures/pantry-ops/NN-short-name.json`. They are the M1.5
sync gate for pantry items and the acceptance input for #195's remote apply.

## File format

```json
{
  "name": "conflicting stock",
  "description": "A marks milk out while B marks it in, neither having seen the other.",
  "batches": [
    {"stream": "<uuid A>", "seq": 1, "frontier": {}, "ops": [ /* ADR-025 §6.2 put ops */ ]},
    {"stream": "<uuid B>", "seq": 1, "frontier": {}, "ops": [ ]}
  ],
  "expect": {
    "<eid>": {
      "fields": {"name": "Milk", "present": true, "qty": null, "deleted": false},
      "conflicts": [{"field": "present", "op": "<op id>"}]
    }
  }
}
```

- Ops use the ADR-025 §6.2 JSON shape (`id`, `hlc` as `{w, c}`, `entity: "pantry_item"`, `eid`,
  `scope: "household"`, `schema: 1`, `op: "put"`, `set`, `unset`). IDs are fixed test UUIDs; no real data.
- `fields` lists every field's merged value (`null` = unset); hidden values under `deleted: true` are still
  listed, because restore reveals them (§6.6).
- `conflicts` lists every non-winning maximal write.

## Evaluation (reference model, `tests/pantry_ops_model.rs`)

1. Happened-before per ADR-025 §6.1 (same stream by `(seq, index)`; across streams by `frontier`).
2. Per `(eid, field)`: maximal writes; winner by HLC order, ties per plan decision PD-1; others are conflicts.
3. Delivery: every permutation of the batches, applying a batch only when causally closed; plus each
   permutation with one batch delivered twice. Every run must equal `expect`.

## Required fixtures

| # | Case | Devices |
| --- | --- | --- |
| 01 | create | 1 |
| 02 | edit details (set and unset) | 1 |
| 03 | stock change | 1 |
| 04 | clear a detail | 1 |
| 05 | delete | 1 |
| 06 | restore keeps details | 1 |
| 07 | re-add a deleted name clears details | 1 |
| 08 | rename to a new name | 1 |
| 09 | rename onto a deleted name (out-of-stock source; destination has extra details) | 1 |
| 10 | concurrent same-name adds | 2 |
| 11 | conflicting stock changes | 2 |
| 12 | edit versus delete, then restore reveals the edit | 2 |
| 13 | re-add on one device concurrent with a detail edit on the other | 2 |
| 14 | stock change that saw the other device's change (no conflict) | 2 |
| 15 | equal HLCs on two devices (PD-1 tie-break) | 2 |

Rename onto a deleted name is a single-device fixture (09): FR-016 lists it with the multi-device cases,
but the rename itself happens on one device. Its concurrent risk, another device editing the destination
while it is deleted, is the same field merge as fixture 13 (re-add versus edit), so no separate two-device
rename fixture is required.

Single-device fixtures 01–09 are also checked against the real API: the shape tests in `vault/pantry.rs`
assert the outbox ops equal the fixture ops apart from `id` and `hlc`.
