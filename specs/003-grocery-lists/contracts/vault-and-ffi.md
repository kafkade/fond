# Contract: vault and FFI surface (003-grocery-lists)

The interfaces this feature adds. Names are the intended ones; signatures may change in review, but each
must keep the listed behavior. Swift sees only the FFI layer.

## `fond-core` — `grocery` module (pure)

```text
Aisle (13 keys in shop order: produce … other)   aisle_for(name) -> Aisle   Aisle::from_key(text) -> Aisle
ItemRef { id, name, checked, qty, unit, aisle, recipe }
lines(items: &[ItemRef]) -> Vec<Line>
Line { name, checked, aisle, quantity: Option<String>, item_ids: Vec<Id>, recipes: Vec<Id> }
```

Deterministic for a given item set regardless of input order (research R3, R4). `Aisle::from_key` maps an
unknown or missing key to `Other`.

## `fond-store` — `Vault` (new module `vault/grocery.rs`)

| Method | Returns | Behavior |
| --- | --- | --- |
| `grocery_items()` | `GroceryView { items: Vec<GroceryRow>, hidden: u32 }` | Live items of live lists whose recipe is empty or visible; `hidden` counts the rest (R7) |
| `grocery_add(name, qty, unit)` | `Uuid` | Creates the list if needed; aisle inherited or from `aisle_for` (R3); one batch |
| `grocery_edit(id, edit: GroceryEdit)` | `bool` (changed) | `GroceryEdit` has `name`, `qty`, `unit`, each `Keep \| Set(text) \| Clear` (`name` can't be cleared) |
| `grocery_set_checked(ids, checked)` | `u32` (changed) | Seen IDs only; skips unknown, deleted, and unchanged |
| `grocery_move(ids, aisle)` | `u32` | Sets the aisle key on each seen item |
| `grocery_delete(ids)` / `grocery_restore(ids)` | `u32` | Tombstone / revive in one batch |
| `grocery_clear_checked(seen, restock: &[RestockChange])` | `GroceryClear { Cleared { ids } \| Stale }` | R6; `RestockChange { pantry_id }` must still be live and out of stock |
| `grocery_restock_candidates(seen)` | `Vec<RestockCandidate { item_id, pantry: PantryName }>` | Out-of-stock live pantry items matched by the pantry coverage rule |
| `grocery_add_from_recipe(recipe, rows: &[GroceryNew])` | `Vec<Uuid>` | One batch; `GroceryNew { name, qty, unit }`; refused if the recipe isn't visible |
| `grocery_remove_recipe(recipe)` | `u32` | Tombstones every live item with that recipe |

`GroceryRow { id, list, name, checked, qty, unit, aisle, recipe, updated }`. All errors are `StoreError`
values whose messages name the field or rule, never the content.

## `fond-ffi` — `FondVault` (new file `src/grocery.rs`)

Thin `#[uniffi::export]` methods mirroring the vault methods above, IDs as strings, following
`src/pantry.rs`. `grocery_list()` returns the list view already grouped by `fond_core::grocery::lines`
(`GroceryListDto { aisles: Vec<GroceryAisleDto>, in_cart: Vec<GroceryLineDto>, hidden }`), with recipe titles
resolved for each line. Plus:

| Method | Returns | Behavior |
| --- | --- | --- |
| `grocery_review(recipe, expected_revision: Option<String>, scale: Option<ScaleFactorDto>, rules: bool)` | `GroceryReviewOutcomeDto { Review { rows } \| Changed \| Missing }` | R5: reads inside the handle job, parses, scales, and matches outside it under the panic guard; same `Changed`/`Missing` semantics as `cook_plan` |

Errors map to existing `FondError` variants (`InvalidArgument`, `RecordNotFound`, `Closed`, `Cancelled`); no
new variant is needed. Every call runs through `handle.run`, so relock and replacement abandon queued work
(N-08).

## Swift (`apple/FondApp/Sources`)

- `GroceryModel` (new): list view, add, edit, check, move, delete, Undo, clear with restock, remove recipe;
  refreshes after each change and on library change notifications; holds Undo IDs only.
- `GroceryViews.swift` (new): list, item editor, review sheet, restock sheet, Undo bar.
- Groceries destination in `LibraryView.swift`; Add to Groceries on `RecipeView.swift`. Layout and copy per
  approved mockups (research R9).
