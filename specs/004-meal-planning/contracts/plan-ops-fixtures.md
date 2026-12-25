# Contract: meal plan op-model fixtures (FR-019)

Fixture files live in `crates/fond-store/tests/fixtures/plan-ops/NN-short-name.json`. They are the M1.5 sync gate
for meal plans and entries and the acceptance input for #195's remote apply. The file format and evaluation are
the pantry's ([001-pantry contract](../../001-pantry/contracts/pantry-ops-fixtures.md)), run on the shared model in
`tests/common/ops_model.rs`, which gains support for a recipe's `rev` and `del` ops (they write no field; research
R10). Fixture 11 is the only one that uses them.

## Fields checked

- `meal_plan`: `deleted`, `name`, `start`.
- `meal_entry`: `date`, `deleted`, `meal`, `plan`, `recipe`.
- `grocery_list`, `grocery_item` (fixture 06 only): the 003 contract's fields.

## Required fixtures

| # | Case | Devices | Expected |
| --- | --- | --- | --- |
| 01 | first add creates the plan and the entry in one batch | 1 | both live |
| 02 | the same recipe twice in one meal | 1 | two entries |
| 03 | move to another day; the op carries `date` and `meal` | 1 | same entry, new slot |
| 04 | move, then Undo | 1 | the original slot |
| 05 | remove, then Undo | 1 | every field restored |
| 06 | add to groceries from the plan (two recipes, one planned twice) in one batch | 1 | grocery items only; entries unchanged |
| 07 | move versus move of the same entry, one changing only the day and one only the meal | 2 | the later move whole; the other's date and meal recorded |
| 08 | move versus remove | 2 | removed; Undo shows the moved slot |
| 09 | the same recipe planned in the same slot on both devices | 2 | two entries |
| 10 | each device creates a plan while offline | 2 | two plans, all entries live |
| 11 | a recipe deleted on one device while the other moves its entry | 2 | the entry live at the new slot (hiding is tested in the vault) |
| 12 | a move that saw the other device's move | 2 | the last move; no conflict |
| 13 | Undo of a move versus another device's move | 2 | the later one whole; the other recorded |

Every fixture is checked in every permutation of delivery order and with a duplicate delivery.

Fixtures 01–06 are also checked against the real API: the shape tests in `vault/plan/tests.rs` assert that the
outbox ops equal the fixture ops apart from `id`, `eid`, and `hlc`.
