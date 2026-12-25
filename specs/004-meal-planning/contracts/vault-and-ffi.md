# Contract: vault and FFI surface (004-meal-planning)

The interfaces this feature adds. Names are the intended ones; signatures may change in review, but each
must keep the listed behavior. Swift sees only the FFI layer.

## `fond-core` — `plan` module (pure)

```text
Meal (breakfast, lunch, dinner, snack)   Meal::key() -> &str   Meal::parse(text) -> Option<Meal>
week_of(date, first_weekday: 1..=7) -> Option<[date; 7]>        None when a date would leave chrono's range
by_day(dates, entries: &[EntryRef]) -> Vec<Day>                 days in order, meals in order, entries by ID
EntryRef { id, date, meal, recipe }
```

Results don't depend on input order, the clock, the time zone, or the locale.

## `fond-store` — `Vault` (new module `vault/plan.rs`)

| Method | Returns | Behavior |
| --- | --- | --- |
| `plan_entries(from, to)` | `PlanView { entries: Vec<PlanRow>, hidden, titles }` | Shown entries in the inclusive range, by date then ID, and the hidden count (research R7) |
| `plan_add(recipe, date, meal: Meal)` | `Uuid` | Creates the plan if needed; refused if the recipe isn't visible |
| `plan_move(id, date, meal: Meal)` | `Option<PlanSlot>` | Writes both fields; returns the previous slot for Undo, or `None` when already there |
| `plan_move_back(id, slot: &PlanSlot)` | `bool` | Undo of a move; accepts any stored meal text; `false` if the entry was removed |
| `plan_remove(ids)` / `plan_restore(ids)` | the changed IDs / `usize` | Tombstone or revive in one batch; skips those already so |
| `plan_add_to_groceries(add: &PlanGroceries)` | `PlanGroceriesResult { Added { ids } \| Stale }` | Research R9 |

`PlanRow { id, date, meal: String, recipe }`. `PlanSlot { date, meal: String }`.
`PlanGroceries { from, to, recipes: Vec<{ id, revision, entries }>, items: Vec<{ recipe, GroceryNew }> }`.

`grocery_add_from_recipe` keeps its signature and behavior; it and `plan_add_to_groceries` share one item writer.

## `fond-ffi` — `FondVault` (new file `src/plan.rs`)

Thin `#[uniffi::export]` methods with IDs and dates as strings, following `src/grocery.rs`.

| Method | Returns | Behavior |
| --- | --- | --- |
| `plan_week(day, first_weekday)` | `PlanWeekDto` | The week containing `day` |
| `plan_add(recipe, date, meal)` | entry ID | |
| `plan_move(id, date, meal)` / `plan_move_back(id, slot)` | `PlanSlotDto?` / `bool` | |
| `plan_remove(ids)` / `plan_restore(ids)` | `[String]` / `u32` | |
| `plan_grocery_review(from, to, choices)` | `PlanReviewDto` | Research R8; reads only |
| `plan_add_to_groceries(review, items)` | `PlanGroceriesDto { Added { ids } \| Stale }` | One change |

```text
PlanWeekDto    { days: [PlanDayDto; 7], previous, next, hidden }     previous/next: a date in that week
PlanDayDto     { date, meals: [PlanMealDto] }                        the four meals always, then any others with entries
PlanMealDto    { meal: MealDto?, key, entries: [{ id, recipe, title }] }
PlanChoiceDto  { recipe, included: Bool?, servings: UInt32? }        nil means the default
PlanReviewDto  { recipes: [PlanReviewRecipeDto], lines: [PlanReviewLineDto] }
PlanReviewRecipeDto { id, title, revision, entries, base_servings?, servings?, included, on_list, problem? }
PlanReviewLineDto   { key, section, name, quantity?, recipes, matched_name?, on_list, selected, items }
```

Rules:

- With one recipe planned once and no choices, the review's rows equal `grocery_review`'s rows for that recipe
  (FR-011). A test compares them directly.
- A recipe that can't be read is returned with `problem`, and never fails the whole review.
- Reads happen in one handle job; parsing, scaling, matching, and grouping run after it, under the panic guard.
- Errors map to existing `FondError` variants, including the one for a change that is too large; no new variant.
- Every call runs through `handle.run`, so relock and replacement abandon queued work (N-08).

## Swift (`apple/FondApp/Sources`)

- `PlanModel` (new): the shown week, add, move, remove, Undo; reloads after its changes and on library changes;
  dropped on relock. Undo holds IDs and slots only.
- `PlanReviewModel` (new): the week's grocery review and its choices, tied to the session it opened in, as
  `GroceryReviewModel` is.
- `PlanDay` (new): Gregorian `YYYY-MM-DD` for a device date, and display text for a stored one. The only place that
  converts dates.
- `PlanViews.swift` (new): the week, the recipe picker, the date-and-meal chooser, and the review sheet.
- Plan destination in `LibraryView.swift`; Add to Plan in `RecipeView.swift`. Layout and copy follow the approved
  mockups (research R11).
