# Contract: grocery op-model fixtures (FR-017)

Fixture files live in `crates/fond-store/tests/fixtures/grocery-ops/NN-short-name.json`. They are the M1.5
sync gate for grocery lists and items and the acceptance input for #195's remote apply. The file format and
evaluation are the pantry's ([001-pantry contract](../../001-pantry/contracts/pantry-ops-fixtures.md)), with
`entity` `grocery_list` or `grocery_item`; the reference model moves to `tests/common/ops_model.rs` and is
shared (research R8).

## Fields checked

- `grocery_list`: `deleted`, `name`.
- `grocery_item`: `aisle`, `checked`, `deleted`, `list`, `name`, `qty`, `recipe`, `unit`.
- `pantry_item` (fixture 07 only): the pantry contract's fields.

## Required fixtures

| # | Case | Devices |
| --- | --- | --- |
| 01 | first add creates the list and the item in one batch | 1 |
| 02 | edit name, quantity, unit (set and unset) | 1 |
| 03 | check, then uncheck | 1 |
| 04 | move a line of two items to another aisle | 1 |
| 05 | delete, then Undo restores every field | 1 |
| 06 | clear checked leaves unchecked items | 1 |
| 07 | clear checked with a confirmed restock (grocery tombstones and pantry `present: true` in one batch) | 1 |
| 08 | add from a recipe (several items with `recipe`) | 1 |
| 09 | remove a recipe's items, leaving hand-added items | 1 |
| 10 | same name added on two devices: two items, one line | 2 |
| 11 | check versus uncheck of the same item | 2 |
| 12 | edit versus delete, then Undo reveals the edit | 2 |
| 13 | check on one device concurrent with clear on the other | 2 |
| 14 | both devices create a list while offline: two lists, items of both live | 2 |
| 15 | check that saw the other device's add (no conflict) | 2 |

Single-device fixtures 01–09 are also checked against the real API: the shape tests in
`vault/grocery/tests.rs` assert the outbox ops equal the fixture ops apart from `id` and `hlc`.
