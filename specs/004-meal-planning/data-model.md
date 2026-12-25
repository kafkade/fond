# Data model: Meal planning (004-meal-planning)

No persisted format changes. Tables, ops, snapshot columns, and export overlay are those of
`docs/vault-format-v1.md`, `docs/snapshot-format-v1.md`, `docs/export-format-v1.md`, and ADR-025 §6.3.

## Persisted entities (existing)

### `meal_plan` → `meal_plans`

| Field | Type | How this feature uses it |
| --- | --- | --- |
| `id` | UUIDv7 | New entries go to the live plan with the smallest ID (research R2) |
| `name` | text, required | "Meal Plan" when the app creates it; never shown |
| `start` | date, optional | Never written or read; kept if present |
| `deleted` | bool | Never set by the app; entries of a deleted plan aren't shown |

### `meal_entry` → `meal_entries`

| Field | Type | How this feature uses it |
| --- | --- | --- |
| `id` | UUIDv7 | Identity, kept when moved; order within a meal |
| `plan` | uuid, required | Set on create |
| `date` | date, required | Gregorian `YYYY-MM-DD` |
| `meal` | text, required | `breakfast`, `lunch`, `dinner`, or `snack`; other text is shown, never written |
| `recipe` | uuid, required | Must be visible when the entry is created |
| `deleted` | bool | Tombstone, reversed by Undo |

An entry is **shown** when it and its plan are live and its recipe is visible. It is **hidden** (and counted) when
only the recipe isn't visible.

## Actions and ops

Each row is one `ops::Batch`.

| Action | Ops | Nothing is written when |
| --- | --- | --- |
| Add | `meal_plan` put if there is none, then `meal_entry` put (all fields) | the recipe isn't visible, or the date or meal is invalid (error) |
| Move | one `meal_entry` put with `date` **and** `meal` | already there |
| Remove | `meal_entry` put `deleted: true` | already removed |
| Undo a remove | `meal_entry` put `deleted: false` | already back |
| Undo a move | as Move, back to the previous date and meal | the entry was removed meanwhile |
| Add to Groceries | `grocery_list` put if there is none, then one `grocery_item` put per chosen item | the review is stale; the change is too large; nothing is chosen |

No action writes a recipe, a pantry item, or a cook log. Only Add to Groceries writes grocery entities, and it
writes no plan entity.

## Entry states

```text
            add                 remove
 (none) ───────────▶ planned ───────────▶ removed
                     │  ▲  ▲                 │
                move └──┘  └─────────────────┘ undo
 planned ◀──────────▶ hidden     (recipe deleted / restored; no op on the entry)
```

## Derived, never stored

- **Week**: seven dates from `week_of(date, first_weekday)`. Each day has four meals in order, then any others,
  each with its entries by ID. Also the hidden count and the dates of the previous and next weeks.
- **Review recipe**: recipe, title, revision, times planned, its own servings, chosen servings, included or not,
  already on the list or not, and a problem (`NoIngredients`, `Unreadable`) if it adds nothing.
- **Review line**: a section (`ToBuy`, `InPantry`, `Optional`), a name, the combined quantity, the recipes, the
  matching pantry item, whether the name is already on the list, whether it starts selected, and its items. Its
  key is the section and normalized name, so a choice survives a recalculation.

### Preselection

| Ingredient | Section | Selected at first |
| --- | --- | --- |
| Not optional, not covered by the pantry | To Buy | Yes |
| Not optional, covered | In Your Pantry | No |
| Optional, covered or not | Optional | No |

An ingredient that is required in one recipe and optional in another appears in both sections.

## Validation

- Dates must be real Gregorian dates in `YYYY-MM-DD`; a range must not end before it starts.
- `first_weekday` is 1 (Sunday) to 7 (Saturday), as the system reports it.
- Servings must be at least 1.
- Items sent to Add to Groceries must name an included recipe and have a non-empty name.
- Errors name the field or rule, never a title, ingredient, or date.
