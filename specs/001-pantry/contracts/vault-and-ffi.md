# Contract: vault and FFI surface (001-pantry)

The interfaces this feature adds. Names are the intended ones; signatures may change in review, but each
must keep the listed behavior. Swift sees only the FFI layer.

## `fond-store` — `Vault` (new module `vault/pantry.rs`)

| Method | Returns | Behavior |
| --- | --- | --- |
| `pantry_items(include_deleted: bool)` | `Vec<PantryRow>` | Live items sorted by normalized name; with `include_deleted`, deleted items too (flagged) |
| `pantry_add(name: &str)` | `PantryAdd { id, outcome: Created \| Restocked \| Revived }` | Data-model "Add" rows; one batch |
| `pantry_edit(id, edit: PantryEdit)` | `bool` (changed) | `PantryEdit` has `name`, `qty`, `unit`, `par`, `expiry`, each `Keep \| Set(text) \| Clear`; a `name` with a different normalized form is refused (use rename) |
| `pantry_set_present(id, present: bool)` | `bool` | Live item only |
| `pantry_delete(id)` / `pantry_restore(id)` | `bool` | Tombstone / revive with details kept |
| `pantry_rename(id, new_name: &str)` | `PantryRename { Renamed { id } \| TargetExists { id } }` | D3-A; `TargetExists` writes nothing |
| `pantry_apply_update(changes: &[PantryChange])` | `PantryUpdate { Applied \| Stale }` | D2-A compare-and-set; `PantryChange { id, seen_present, seen_qty, qty: Keep \| Set \| Clear }` sets `present: false` |
| `pantry_present_names()` | `Vec<(Uuid, String)>` | In-stock items for coverage |

`PantryRow { id, name, present, qty, unit, par, expiry, deleted, updated }`. All errors are `StoreError`
values whose messages name the field or rule, never the content.

## `fond-core` — `pantry` module (pure)

```text
coverage(ingredients: &[IngredientRef], in_stock: &[PantryName]) -> Coverage
IngredientRef { name, optional }      PantryName { id, name }
Coverage { total, covered, percent: Option<u8>, ingredients: Vec<IngredientCoverage> }
IngredientCoverage { name, optional, matched: Option<PantryName> }
```

Deterministic for a given input set regardless of `in_stock` order (research R3).

## `fond-ffi` — `FondVault` (new file `src/pantry.rs`)

Thin `#[uniffi::export]` methods mirroring the vault methods above, IDs as strings and times as Unix seconds,
following `src/journal.rs`. Plus:

| Method | Returns | Behavior |
| --- | --- | --- |
| `pantry_coverage(recipe, expected_revision: Option<String>)` | `PantryCoverageOutcomeDto { Coverage { coverage } \| Changed \| Missing }` | Same `Changed`/`Missing` semantics as `cook_plan`; reads inside the handle job, parses and matches outside it under the panic guard |

Errors map to existing `FondError` variants (`InvalidArgument`, `RecordNotFound`, `Closed`, `Cancelled`); no
new variant is needed. Every call runs through `handle.run`, so relock and replacement abandon queued work
(N-08).

## Swift (`apple/FondApp/Sources`)

- `PantryModel` (new): list, add, edit, stock, delete, restore, rename; refreshes after each change and on
  library change notifications.
- Coverage on the recipe screen (`RecipeView.swift`), offer on `FinishScreen` (`CookModeView.swift`), Pantry
  destination in `LibraryView.swift`. Layout and copy per approved mockups (research R8).
