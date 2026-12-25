# Research: Meal planning (004-meal-planning)

Phase 0 of [plan.md](plan.md). Each entry records a design question raised by the [spec](spec.md), what was
chosen, why, and what else was considered. Facts cite the code as of `main` at `adbf044`.

## R1. Where plan writes live: a typed vault module

- **Decision**: add `crates/fond-store/src/vault/plan.rs` (tests in `vault/plan/tests.rs`) with typed methods on
  `Vault`: read a date range, add, move, remove, restore, and add to groceries. Each method opens one
  `ops::Batch` and commits once.
- **Rationale**: FR-013 makes each action one change, and Undo and Add to Groceries touch several rows. This is
  the pattern of `vault/pantry.rs` and `vault/grocery.rs`. `check_reference` (`vault/entity.rs`) already requires a
  live plan and a visible recipe on local writes.
- **Alternatives**: call the generic `Vault::put` from the FFI (one entity per change; no multi-row Undo).

## R2. One ongoing plan (D1: A) without a protocol change

- **Decision**: as for the grocery list (003 research R2): the app reads **every live plan as one calendar**. New
  entries go to the live plan with the smallest ID. With none, the first add creates one named "Meal Plan" in the
  same batch, with no `start`. The app never shows, renames, or deletes a plan.
- **Rationale**: `meal_plan` has a random ID (ADR-025 §6.3), so two offline devices can each create one. Reading
  all of them is correct in every delivery order.
- **Alternatives**: one plan row per week, using `start` (creates a plan for each week viewed, and moving an entry
  between weeks would also change its plan).

## R3. Dates and weeks

- **Decision**: a planned date is `YYYY-MM-DD` text in the **Gregorian** calendar, never a moment in time. Week
  math lives in the shared core: `fond_core::plan::week_of(date, first_weekday)` returns the seven dates. The app
  passes in today's date and the region's first weekday, and displays the dates it gets back. It never does date
  arithmetic itself.
- **Rationale**: calendar days can't shift with time zones or daylight saving (SC-006), and one tested function
  serves both platforms (N-05). `chrono` is already a `fond-core` dependency, and the vault already validates the
  date format (`vault/entity.rs`, `FieldType::Date`).
- **Trap to avoid**: the app must build "today" with an explicit Gregorian calendar.
  `pantryDateText` in `apple/FondApp/Sources/PantryModel.swift` uses `Calendar.current`, so on a device set to the
  Buddhist calendar it would write the year 2569. That is an existing pantry bug outside this feature; the plan
  uses its own helper and doesn't reuse that one.
- **Midnight**: the open plan refreshes "today" on the system's day-changed notification and when the app becomes
  active.
- **Alternatives**: week math in Swift (`Calendar.dateInterval(of: .weekOfYear)`), which depends on the device
  calendar and time zone and would be tested twice.

## R4. Reading a week needs no index

- **Decision**: no migration. The week query filters live entries by `date BETWEEN ?1 AND ?2` over the whole table.
- **Rationale**: SC-004's 1,000 entries is a small scan, and ISO dates compare correctly as text. The performance
  test measures it; if it misses 100 ms, an index becomes a plan revision for the maintainer to decide.

## R5. Meals

- **Decision**: `fond_core::plan::Meal` has four keys in order: `breakfast`, `lunch`, `dinner`, `snack`. Reading
  keeps the stored text: exact matches show in that order, and any other text shows after them under its own name,
  sorted. Writing accepts only the four, except that Undo writes back exactly what was there.
- **Order within a meal**: by entry ID. IDs are time-ordered (UUIDv7), so this is the order added, and it is the
  same everywhere. A moved entry keeps its ID, so it sorts by when it was first added.

## R6. Moving an entry (FR-006)

- **Decision**: a move is one `put` that always writes **both** `date` and `meal`, even when only one changed.
  Undo is a move back to the previous date and meal.
- **Rationale**: ADR-025 §6.6 resolves each field separately. If one device wrote only `date` and another only
  `meal`, the merge would be a slot nobody chose. Writing both in one op gives both fields the same clock, so the
  later move wins whole. The losing date and meal are recorded as conflict rows.
- **No-op**: a move to the same date and meal writes nothing.
- **Alternatives**: remove and add again (loses identity; concurrent moves would leave two copies).

## R7. Hidden entries (FR-008)

- **Decision**: the range read returns entries with visible recipes and a count of live entries in the range whose
  recipe isn't visible, using `recipe::is_visible` as the grocery view does.

## R8. The week's grocery review (D2: A, D3: A)

- **Decision**: one stateless FFI call computes the whole review from the range and the owner's choices so far:
  which recipes are included and each one's servings. Changing a choice calls it again.
  1. In one handle job: read the entries in range, each distinct recipe's displayed text and revision, in-stock
     pantry names, and the grocery items.
  2. Off the handle, under the existing panic guard: parse, scale, and match each included recipe with the
     **same function** `grocery_review` uses today, moved so both call it (FR-011).
  3. Group rows into To Buy, In Your Pantry, and Optional. In each group, `fond_core::grocery::lines` combines
     rows with the same name, exactly as the grocery list will show them.
- **Recipes planned more than once**: the recipe appears once with "planned twice", and each of its ingredients
  produces **one item per planned entry**. The line rule then adds exact amounts ("2 lbs" twice is "4 lbs") and
  lists others side by side. Multiplying instead would need rules for "2-3" or "a handful".
- **Servings**: a recipe starts unscaled at its own servings, as its card does. A change scales to that many
  servings with smart scaling off, which is the card's default. Recipes with no readable servings can't be
  changed. The choice lives only in the open review (D2-A).
- **Already on your list**: a recipe with any live grocery item, checked or not, starts left out (FR-010).
- **Range**: from the later of today and the week's first day, to the week's last day. A past week has no action.
- **Rationale**: Rust owns all of it (N-05), and Swift holds only choices. Parsing 14 recipes is a few
  milliseconds (one 30-ingredient review and add measured 3.6 ms on the Simulator in 003).
- **Alternatives**: call `grocery_review` per recipe from Swift (14 separate reads that may disagree, and Swift
  would have to combine lines).

## R9. Confirming the review

- **Decision**: `plan_add_to_groceries` writes all chosen items in **one batch**, each with its recipe. In the same
  transaction it checks that the included recipes' entries in the range are exactly those reviewed, and that each
  recipe still has the reviewed revision. If not, it writes nothing and returns `Stale`; the app reloads the
  review and keeps the owner's choices for lines that still exist.
- **Reuse**: the item writer in `vault/grocery.rs` (`insert`: aisle inheritance and target list) is changed to take
  a recipe per item, and `grocery_add_from_recipe` calls it with one. Existing grocery tests must pass unchanged.
- **Size**: ADR-025 §6.1 refuses a batch over 512 KiB before it commits. An item op is about 415 bytes, so about
  1,200 items fit: 14 recipes with 30 ingredients are 420. A larger week fails whole with `TooLarge`, and the app
  says to leave some recipes out. It is never split, because half a week's shopping would look complete.

## R10. Sync gate: fixtures on the shared reference model

- **Decision**: add `crates/fond-store/tests/plan_ops_model.rs` and 13 fixtures in `fixtures/plan-ops/`, on the
  existing `tests/common/ops_model.rs`. The list is in
  [contracts/plan-ops-fixtures.md](contracts/plan-ops-fixtures.md).
- **Recipe visibility**: the reference model covers field merges, not recipe revisions, and today it asserts that
  every op is a `put`. It gets one small addition: a recipe's `rev` and `del` ops are delivered in causal order
  but write no field. The "recipe deleted while planned" case then has two parts: fixture 11, showing that a
  concurrent recipe delete leaves the entry's fields untouched, and a vault test showing that the entry hides and
  returns. The pantry and grocery fixtures must give the same results after the change.

## R11. Screens and mockups

- **Decision**: Plan is a library destination beside Pantry and Groceries. Rendered mockups come first in
  implementation, for the maintainer to choose: (1) the week on iPhone and Mac with its empty and hidden states,
  (2) adding and moving a meal, and (3) the week's grocery review. No screen is built before its mockup is chosen.
- **Fixed regardless of the mockup**: moving works from a menu and by VoiceOver action, with drag only as an
  extra; the recipe picker uses the library's search and tags; Undo reuses `FloatingNotice`; the review reuses the
  row and sheet style of Add to Groceries.
- **iPhone toolbar**: Plan would be its third destination there. The first mockup must show how all three fit.
- **Chosen 2026-12-24**: see the plan's Revisions.
