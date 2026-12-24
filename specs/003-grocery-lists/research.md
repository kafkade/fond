# Research: Grocery lists (003-grocery-lists)

Phase 0 of [plan.md](plan.md). Each entry records a design question raised by the [spec](spec.md), what was
chosen, why, and what else was considered. Facts cite the code as of `main` at `1157054`.

## R1. Where grocery writes live: a typed vault module

- **Decision**: add `crates/fond-store/src/vault/grocery.rs` (tests in `vault/grocery/tests.rs`, as for the
  pantry) with typed methods on `Vault`: list, add, edit, set checked, move aisle, delete, restore, clear
  checked (with an optional confirmed restock), add from a recipe, and remove a recipe. Each method opens one
  `ops::Batch` and commits once. The FFI never calls the generic `Vault::put` for grocery data.
- **Rationale**: the spec makes several actions multi-item (check a line, clear checked, add a recipe, remove
  a recipe, Undo) and requires each to be one change (FR-011). The generic API commits one entity per call
  (`vault/entity.rs`, `put`, `set_deleted`). `Batch` already holds many ops in one transaction
  (`vault/ops.rs`, `Batch::begin`, `put`, `commit`), and `vault/pantry.rs` is the direct precedent
  (`pantry_rename`, `pantry_apply_update`). `check_reference` already enforces a live list and a visible
  recipe on local writes (`vault/entity.rs`).
- **Alternatives**: loop over the generic API from Swift (many changes per action; breaks FR-011 and leaves a
  half-cleared list after a crash).

## R2. One list (D1: A) without a protocol change

- **Finding**: ADR-025 §6.3 gives `grocery_list` a UUIDv7 identity, so two devices that each create "the"
  list while offline end up with two lists after sync. A derived ID would avoid that but changes the
  protocol's identity rule for this entity.
- **Decision**: the app shows **one list view over every live list**: items from all live lists appear
  together. New items go to the live list with the smallest ID; if there is none, the add batch creates a
  list named "Groceries" first, in the same batch. Lists are never deleted from the app (D1-A), so a second
  list created concurrently just merges into the view.
- **Rationale**: correct under any delivery order, needs no protocol or format change, and the smallest-ID
  rule is deterministic on every device. The only effect of a concurrent create is a second list row nobody
  sees.
- **Alternatives**: a derived list ID (protocol change to §6.3); create the list with the library (doesn't
  help existing libraries, and two devices can still each create one if the list is deleted or missing).

## R3. Aisles (FR-002, D5: A) in the shared core

- **Decision**: a new pure module `crates/fond-core/src/grocery.rs` with an ordered `Aisle` set and
  `aisle_for(name) -> Aisle`, ported from the CLI's `categorize_ingredient` and `CATEGORY_ORDER`
  (`crates/fond-store/src/grocery.rs`). The thirteen aisles keep the CLI's order. The stored `aisle` field
  holds a stable lowercase key (`produce`, `meat_seafood`, `dairy_eggs`, `bakery`, `grains_pasta`, `canned`,
  `oils_vinegars`, `spices`, `condiments`, `baking`, `frozen`, `beverages`, `other`); the app maps keys to
  display names. An unknown or missing key is shown under Other and kept as stored.
- **Inheriting an aisle**: when the owner adds an item whose normalized name matches a live unchecked item,
  the new item takes that item's aisle (the one with the smallest ID). This keeps a line together after the
  owner moved it, with no new field; once the line is cleared, the rule places the name again (D5-A).
- **Rationale**: N-05 puts rules in Rust; a pure function gives every device the same aisle (FR-002,
  SC-004). Keys keep exports stable if display names change.
- **Rule hygiene**: matching is on whole words after the ADR-025 normalization, checked in order from most
  specific to least, as the CLI does; the port gets its own fixture table (about 60 names, including
  "chicken broth" → canned, "fish sauce" → condiments, "coconut milk" → canned, non-Latin names → other).
- **CLI**: the CLI keeps its module (it is the unreleased developer tool on its own home); a follow-up can point
  it at `fond-core`.
- **Alternatives**: store display names (exports change if names change); remember aisles per name (D5-B,
  format change).

## R4. Lines and combined quantities (D2: A, FR-006) in the shared core

- **Decision**: `fond_core::grocery::lines(items) -> Vec<Line>` groups live items by
  `(normalized name, checked)`; unchecked lines sit in their aisle, checked lines in the In Cart part of the
  list. A line's aisle is the aisle of its smallest-ID item; moving a line moves every item on it (one batch).
  The combined quantity:
  - every item has a quantity, all units are equal after trim and lowercase (or all empty), and every
    quantity parses as an exact number (integer, decimal, fraction, mixed fraction, or Unicode fraction) →
    the exact sum (plan Revisions, T014; first planned with `quantity::format_quantity`, which rounds), plus the unit;
  - otherwise → each item's own quantity and unit, in item-ID order, joined with " · " (the Middle Dot Rule),
    with items without a quantity contributing nothing; a line with no quantities shows none.
  - Ranges ("2–3"), approximations ("about 1"), and words ("a handful") never sum. `quantity::parse_quantity`
    takes the lower bound of ranges for scaling, so the grocery rule uses a strict parse that rejects them.
  - Each line lists the distinct recipes its items came from (visible recipes only) in title order.
- **Rationale**: honest by construction (ADR-007, ADR-009): no unit conversion, no fake precision, and the
  stored items keep their recipe links so Remove Recipe stays exact. Grouping by checked state means an item
  added after its line was checked shows up as still to buy.
- **Alternatives**: merge at add time (D2-B, rejected by the maintainer); group by name only (a half-checked
  line needs a third state the owner can't act on).

## R5. Add from a recipe (FR-007, FR-008, D3: A)

- **Decision**: two FFI calls, following `cook_plan` and `pantry_coverage` (`crates/fond-ffi/src/cook.rs`,
  `src/pantry.rs`):
  1. `grocery_review(recipe, expected_revision, scale, rules)` reads the recipe view and the in-stock pantry
     names in one handle job, then outside the job parses the displayed revision, scales it exactly as the
     card does (`scale_recipe_with`, `ScaleFactorDto`, `rules`), and runs `fond_core::pantry::coverage`. It
     returns one row per ingredient: name, scaled quantity and unit, optional, matched pantry item, aisle,
     `on_list` (a live unchecked item has the same normalized name), and `selected` (true only when not
     covered and not optional). `Changed` and `Missing` behave as in `cook_plan`.
  2. `grocery_add_from_recipe(recipe, rows)` writes the rows the owner confirmed (name, quantity, unit as
     shown) as one batch, each item with `recipe` set and its aisle from R3.
- **Stale reviews**: the rows are a snapshot of what the owner reviewed, so adding them is correct even if the
  recipe changed in between (spec US2 scenario 6). If the recipe was deleted, `check_reference` refuses the
  batch and nothing is written; the app says so and closes the review.
- **Rationale**: the same parse, scale, and coverage code as the recipe screen, so the review agrees with the
  coverage line (FR-008) and with the quantities on the card.
- **Alternatives**: read `proj_ingredients` (unscaled, no revision binding); let Swift compute the selection
  (duplicates the coverage rule outside Rust).

## R6. Clear checked, the restock offer (D4: A, FR-010), and Undo (FR-005)

- **Clear**: `grocery_clear_checked(seen, restock)` deletes exactly the checked items the owner saw (`seen`
  IDs), so an item checked on another device a moment ago is not swept away unseen. Items in `seen` that are
  already gone or unchecked are skipped.
- **Restock offer**: before clearing, the app asks `grocery_restock_candidates(seen)`, which matches each seen
  item's name against out-of-stock, live pantry items with the pantry coverage rule (an item name is the
  "ingredient") and returns the matches. If there are none, Clear runs at once. Otherwise a sheet lists them,
  none selected; confirming passes the selected pantry IDs with the `present: false` the owner saw. Inside the
  clear's transaction each selected pantry item must still be live and out of stock; if any isn't, nothing is
  written and the call returns `Stale`, and the app refreshes the sheet (the pantry's compare-and-set pattern,
  001-pantry research R5). Otherwise the grocery tombstones and the pantry `present: true` puts are one
  batch.
- **Undo**: the app keeps only the IDs of what a delete or clear removed (no text, as `JournalUndo` in
  `JournalViews.swift` does) and shows an Undo bar for a few seconds; `grocery_restore(ids)` revives them in
  one batch (`deleted: false` puts, an explicit restore under ADR-025 §6.2). Undo does not reverse a
  confirmed restock: that was a separate, reviewed pantry change, which the pantry can undo.
- **Alternatives**: clear by "everything checked now" (can delete items checked elsewhere and never seen);
  keep a Recently Deleted screen as the pantry does (more UI for a list whose items are short-lived; the spec
  chose Undo).

## R7. Items of a deleted recipe (spec edge case)

- **Decision**: the list query returns live items whose `recipe` is empty or visible
  (`vault::recipe::is_visible`), plus a count of live items hidden because their recipe isn't. The app shows
  that count as a footer ("2 items from a deleted recipe are hidden"). Restoring the recipe brings them back.
  Clear and line actions only touch the items the owner saw.
- **Rationale**: ADR-025 §6.6 hides dependents of a hidden recipe rather than deleting them, and the open
  export already writes stubs for such recipes (`docs/export-format-v1.md`). Showing the count keeps the
  spec's "nothing disappears silently".
- **Alternatives**: delete grocery items with the recipe (diverges from the protocol; a concurrent restore
  could not bring them back).

## R8. Op-model fixtures (FR-017, SC-008)

- **Decision**: move the pantry reference model's generic parts out of
  `crates/fond-store/tests/pantry_ops_model.rs` into `tests/common/ops_model.rs` (causal delivery,
  permutations, duplicate delivery, §6.6 field rule with the op-ID tie-break), parametrized by entity kind and
  field list. `pantry_ops_model.rs` keeps its fixtures and assertions unchanged. A new
  `tests/grocery_ops_model.rs` runs fixtures in `tests/fixtures/grocery-ops/` (format and list in
  [contracts/grocery-ops-fixtures.md](contracts/grocery-ops-fixtures.md)). Shape tests in
  `vault/grocery/tests.rs` assert the real API writes the single-device fixtures' ops.
- **Rationale**: one model for both entities; the pantry gate keeps passing byte for byte.
- **Honest limit**: as for the pantry, this proves the expected results are well-defined and
  order-independent, not #195's production apply.
- **Alternatives**: copy the model (two drifting copies).

## R9. App placement (iPhone and Mac)

- **Decision (structure only)**: Groceries is a library destination after Pantry, in the sidebar at regular
  width and in the compact toolbar menu (`LibraryView.swift`, `LibrarySidebar`, the `.pantry` case). Add to
  Groceries is an action on the recipe screen next to the coverage line and in the recipe's toolbar menu; it
  opens the review as a sheet. Clear Checked, Remove Recipe (a menu of recipes on the list), and the Undo bar
  live on the list screen. Checking is a tap on the row's leading control; the row opens its editor.
- **Visual design**: list, review, restock offer, and empty state are decided from rendered mockups shown to
  the maintainer before the UI tasks start (maintainer preference for visual decisions), as for the pantry.
  Captures use `DesignSnapshotTests.swift` and the Mac capture path. The surface brief goes in
  `.impeccable/surfaces/`.
- **Alternatives**: a tab bar (the app has none); groceries inside Pantry (mixes "what I have" with "what to
  buy").

## R10. Performance (SC-003)

- **Decision**: the list is one scan of `grocery_items` by list (indexed, `idx_grocery_items_list`) joined to
  recipe visibility, then grouping in `fond-core` over ≤ 300 items. The review parses and scales one recipe
  and matches ≤ 500 pantry names, as coverage does. Extend `LibraryPerformanceTests.swift` with 300 items
  (half checked) and 500 pantry items on the 3,000-recipe library: time the list, one check, Add to Groceries
  for a 30-ingredient recipe, and Clear Checked, on macOS and the iOS Simulator; owner devices are a manual
  step in [quickstart.md](quickstart.md).
- **Alternatives**: cache lines (derived state to keep consistent; not needed at this size).

## R11. Privacy and lifecycle checks (SC-007, SC-009)

- **Decision**: add grocery markers (item name, quantity, unit) to the journey in
  `PlaintextAtRestTests.swift`, including an item added from a recipe and a cleared, undone item; add FFI
  lifecycle cases to `crates/fond-ffi/tests/lifecycle.rs` that invalidate the handle during Add to Groceries
  and Clear Checked with restock and check `Closed`/`Cancelled` and no partial batch; the app tests drop an
  open review or restock sheet on relock. Error messages name fields and rules, never values
  (`entity::validate`).
