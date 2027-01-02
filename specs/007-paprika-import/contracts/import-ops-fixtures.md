# Contract: Paprika import op-model fixtures (FR-006, SC-004)

Fixture files live in `crates/fond-store/tests/fixtures/import-ops/NN-short-name.json`, in the pantry's format
([001-pantry contract](../../001-pantry/contracts/pantry-ops-fixtures.md)), run on the shared model in
`tests/common/ops_model.rs`. They are the M1.5 sync gate for imports and input for #195, which ADR-025 §6.6 asks
to cover "two devices importing the same Paprika recipe offline".

## Fields checked

- `recipe`: `slug`. Its `rev` ops write no field in the model; fixtures 02–05 assert that both devices' `rev`
  ops carry byte-identical `text` and no parents, which §6.6 counts as one head.
- `source`: `deleted`, `imported`, `key`, `namespace`, `recipe`.
- `rating`: `deleted`, `recipe`, `score`.
- `note`: `body`, `deleted`, `recipe`.
- `photo`: `asset`, `deleted`, `pos`, `recipe`.

## Required fixtures

| # | Case | Devices | Expected |
| --- | --- | --- | --- |
| 01 | import one recipe with two photos, a rating, and a note in one batch | 1 | recipe, source, 2 photos, rating, note live |
| 02 | the same recipe imported on both devices offline | 2 | one recipe, one source, one rating, one note (derived IDs); two photo sets |
| 03 | both import offline; one then changes the rating | 2 | one rating with the changed score; the other writes recorded |
| 04 | both import offline; one then deletes the note | 2 | one note, deleted |
| 05 | a recipe with no rating or notes imported on both devices | 2 | no rating or note entities |

Re-importing after sync writes nothing, so it has no fixture; `vault/import/tests.rs` checks it on a vault that
holds the other device's source row.

Every fixture is checked in every permutation of delivery order and with a duplicate delivery.

Fixtures 01 and 05 are also checked against the real API: the shape tests in `vault/import/tests.rs` assert that
the outbox ops equal the fixture ops apart from `id`, random `eid`s (photos), `asset`, and `hlc`. Derived IDs are
compared exactly.
