# Data model: Grocery lists (003-grocery-lists)

Phase 1 of [plan.md](plan.md). Every persisted entity already exists at v1 in the vault
(`V001__vault_format_v1.sql`), the snapshot (`docs/snapshot-format-v1.md`), the open export
(`docs/export-format-v1.md`), and the sync protocol (ADR-025 §6.3). This feature adds no field, table, or
version; it fixes how the app uses the existing fields.

## Persisted (household, synced)

### `grocery_list`

| Field | Type | Rule in this feature |
| --- | --- | --- |
| `id` | UUIDv7 | Created once, by the first add on a device that sees no live list (research R2) |
| `name` | text | `"Groceries"`; not editable in the app (D1-A) |
| `deleted` | bool | Never set by the app; a list deleted elsewhere hides with its items |

### `grocery_item`

| Field | Type | Rule in this feature |
| --- | --- | --- |
| `id` | UUIDv7 | One per source entry; duplicates by name are allowed (ADR-025) and grouped into lines (R4) |
| `list` | uuid | The live list with the smallest ID at add time (R2) |
| `name` | text | As typed or as the recipe names it; non-empty after trimming |
| `checked` | bool | `false` on create |
| `qty`, `unit` | text, optional | As typed, or the recipe's scaled quantity and unit as shown; never rewritten |
| `aisle` | text, optional | A stable aisle key (R3); unknown keys display under Other and are kept |
| `recipe` | uuid, optional | Set only for items added from a recipe |
| `deleted` | bool | Tombstone on delete, clear, or remove recipe; `false` again on Undo |

## Derived (never stored)

- **Line**: the live, visible items with the same ADR-025 normalized name and the same `checked` value. Aisle
  = the aisle of its smallest-ID item. Quantity = the sum or the side-by-side text (research R4). Recipes = the
  distinct visible recipes of its items, by title.
- **List view**: lines grouped by aisle in the fixed aisle order, unchecked lines first (by name within an
  aisle), then the In Cart lines (checked), plus the count of items hidden because their recipe isn't
  visible (R7).
- **Review row** (US2): one per recipe ingredient: name, scaled quantity and unit, optional, matched pantry
  item, aisle, `on_list`, `selected` (R5).
- **Restock candidate** (US3): a seen checked item and the out-of-stock pantry item it matches (R6).

## Actions and their batches

Every action is one `ops::Batch`: entity rows, op drafts, one outbox entry, HLC, and reprojection, all or
nothing.

| Action | Ops in the batch | Refused when |
| --- | --- | --- |
| Add item | `grocery_list` put (only if no live list), `grocery_item` put | Empty name |
| Edit item | `grocery_item` put of changed fields (`set`/`unset`) | Deleted item; empty name |
| Check / uncheck a line | `grocery_item` put `checked` for each seen item whose value differs | — (unknown or deleted IDs are skipped) |
| Move a line | `grocery_item` put `aisle` for each seen item | Unknown aisle key |
| Delete a line or item | `grocery_item` put `deleted: true` for each seen item | — |
| Clear checked | `grocery_item` put `deleted: true` for each seen checked item; with restock, `pantry_item` put `present: true` for each selected pantry item | Restock: any selected pantry item no longer live and out of stock → `Stale`, nothing written |
| Undo | `grocery_item` put `deleted: false` for each removed item still deleted | — |
| Add from recipe | `grocery_list` put (only if no live list), one `grocery_item` put per confirmed row, each with `recipe` | Recipe not visible (`check_reference`); a row with an empty name |
| Remove recipe | `grocery_item` put `deleted: true` for each live item with that `recipe` | — |

An action that would write nothing commits nothing (no empty outbox entry), as in the pantry module.

## State of one item

```text
            add / add from recipe
                    │
                    ▼
   ┌──────────► unchecked ◄──── uncheck ────┐
   │                │                        │
   │              check                      │
   │                ▼                        │
   │             checked ────────────────────┘
   │                │
   │      delete / clear / remove recipe   (delete and remove recipe also apply to unchecked)
   │                ▼
   └── undo ──── deleted (tombstone; kept in snapshots, synced, not exported)
```

Edits (name, quantity, unit, aisle) keep the checked state. A deleted item can't be edited, only restored.

## Validation

- Names: trimmed for the empty check; stored as typed. Errors name the rule ("name must not be empty"), never
  the value.
- Aisle: one of the thirteen keys when written by this app.
- References: `list` must be a live list and `recipe` a visible recipe for local writes (existing
  `check_reference`).
