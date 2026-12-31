# Feature Specification: Grocery lists (pantry-aware, aisle-grouped, checkable)

**Feature Branch**: `grocery-list` (created by the maintainer; spec directory `specs/003-grocery-lists`)

**Created**: 2026-12-23

**Status**: Accepted

**Input**: User description: "#190 feat(app): grocery lists (pantry-aware, aisle-grouped, checkable). R-12 (M1.5). Build from recipes or the meal plan; add, check, remove; checked state persists. Delete, backup, restore, export, and op-model fixtures per the entity matrix. Depends on #189." Scope note agreed 2026-12-23: this feature builds lists from recipes and by hand; adding a meal plan to the list belongs to #191, whose acceptance already says it "feeds the grocery list".

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Keep a grocery list and check it off in the store (Priority: P1)

The owner opens Groceries on iPhone or Mac and adds what they need by name ("milk", "2 lemons"), optionally
with a quantity and unit. Items are grouped by store aisle (Produce, Dairy & Eggs, …) so the list follows a walk
through the store. In the store they tap items to check them off; checked items move out of the way but stay
visible until cleared. They can uncheck an item, edit it, move it to another aisle, delete it, and clear all
checked items when done, with Undo.

*In the app (plan Revisions, T022 and T042): checked items appear under **In Cart**, and Clear Checked is the
**Clear** button.*

**Why this priority**: a list you can add to and check off is the core of R-12 and is useful on its own, before
any recipe or pantry link. It is also what the owner uses most, in the store, often with one hand.

**Independent Test**: on a fresh vault, add, edit, re-aisle, check, uncheck, delete (and undo), and clear
checked items; relaunch the app offline and in airplane mode; the list and every checked state are unchanged.

**Acceptance Scenarios**:

1. **Given** an empty list, **When** the owner adds "Milk", **Then** "Milk" appears unchecked under Dairy &
   Eggs, with no quantity required.
2. **Given** "Milk" is on the list, **When** the owner checks it, **Then** it shows as checked, moves below the
   unchecked items, and stays checked after relaunch, relock, and unlock.
3. **Given** an item whose name fond can't place in an aisle, **When** it is added, **Then** it appears under
   Other, and the owner can move it to any aisle.
4. **Given** checked items exist, **When** the owner chooses Clear Checked, **Then** they disappear in one change,
   unchecked items are untouched, and Undo brings them all back.
5. **Given** "Milk" is on the list, **When** the owner adds "milk" again, **Then** fond keeps one line for milk
   (per D2) instead of showing two unrelated lines.
6. **Given** items exist, **When** the owner relaunches, relocks and unlocks, or turns on airplane mode,
   **Then** the list is unchanged.

---

### User Story 2 - Add a recipe's ingredients, minus what the pantry has (Priority: P2)

From a recipe, the owner chooses Add to Groceries. fond shows a short review of the recipe's ingredients at the
servings shown on the recipe: those the pantry doesn't have in stock are selected to buy; those an in-stock
pantry item covers are listed separately and not selected (per D3), with the pantry item that matched. The
owner adjusts the selection and confirms; the selected ingredients join the list in their aisles, each
remembering which recipe it came from. Later they can remove everything a recipe added in one action.

**Why this priority**: it is the payoff that connects recipes, pantry, and shopping (journey J8), but the list
from US1 is useful without it.

**Independent Test**: with a known pantry and fixture recipe, Add to Groceries preselects exactly the
ingredients the pantry doesn't cover; confirming adds exactly the selected ones; Remove Recipe removes exactly
the items that recipe added.

**Acceptance Scenarios**:

1. **Given** a recipe with 7 ingredients and a pantry covering 5 in stock, **When** the owner chooses Add to
   Groceries, **Then** the review selects the 2 missing ingredients, lists the 5 covered ones unselected with
   the pantry item that covers each, and shows optional ingredients unselected.
2. **Given** the review is open, **When** the owner confirms, **Then** exactly the selected ingredients are
   added, with the recipe's quantities as scaled on the recipe screen, as one change.
3. **Given** the review is open, **When** the owner cancels, dismisses it, or the app closes, **Then** the list
   doesn't change.
4. **Given** two recipes both need onions, **When** both are added, **Then** the list shows onions once with
   both quantities accounted for (per D2) and both recipes credited.
5. **Given** a recipe's items are on the list, **When** the owner removes that recipe from the list, **Then**
   every item it added is removed in one change, and items added by hand or by other recipes stay.
6. **Given** a recipe was added and its text has changed since, **When** the owner looks at the list, **Then**
   the items stay as they were added (the list is a snapshot, not a live view of the recipe).

---

### User Story 3 - Restock the pantry after shopping, only when confirmed (Priority: P3)

When the owner clears checked items, fond offers to mark the matching pantry items back in stock (per D4). It
lists the checked items that match a pantry item that's out of stock, none selected; nothing changes in the
pantry unless the owner selects items and confirms.

**Why this priority**: it closes the loop from shopping back to the pantry with little effort, but both lists
are useful without it, and the pantry already has a one-tap Back in Stock. D4 keeps it in scope.

**Independent Test**: check off items that match out-of-stock pantry items, clear them; skip → pantry
unchanged; confirm one → only that pantry item is back in stock.

**Acceptance Scenarios**:

1. **Given** checked items "Milk" and "Lemons" match out-of-stock pantry items, **When** the owner clears checked
   items, **Then** fond offers to mark them in stock, none selected.
2. **Given** the offer is shown, **When** the owner skips or dismisses it, **Then** the checked items are cleared
   and no pantry item changes.
3. **Given** the owner selects "Milk" and confirms, **Then** only the "Milk" pantry item is back in stock, in the
   same change that clears the checked items.
4. **Given** no checked item matches an out-of-stock pantry item, **When** the owner clears checked items, **Then**
   no pantry offer appears.

---

### Edge Cases

- An empty or whitespace-only name is refused with a clear message.
- Quantity and unit are stored exactly as typed; text that isn't a number ("a handful", "to taste") is kept and
  never combined arithmetically with anything else.
- The same ingredient written two ways ("1 onion" and "½ onion"; "200 g butter" and "1 stick butter") is shown
  per D2: combined only when it can be done honestly, otherwise listed side by side on the one line.
- Adding a recipe twice adds its ingredients again (for example, cooking it twice this week); the review marks
  each ingredient already on the list ("Already on your list") and keeps it selected (plan Revisions, T034).
- A recipe with no ingredients can't be added (the action is unavailable, with a reason).
- When a recipe whose items are on the list is deleted, ADR-025 hides those items until the recipe is restored
  (dependents of a recipe are hidden, not deleted). The list says how many items are hidden this way so nothing
  disappears silently; restoring the recipe brings them back.
- Very long names and non-Latin names display, wrap, and group without truncating stored data.
- Two devices checking or editing the same item, or one checking while the other deletes, resolve by ADR-025
  §6.6. Fixtures prove the expected outcomes now; live sync is proven in M2 with #195.
- Two devices adding the same name offline end up with two items (grocery items allow duplicates by
  protocol); the list shows them on one line per D2.
- Relock, restore, or termination in the middle of a list change (including Add to Groceries and Clear
  Checked) leaves either the whole change or none of it.
- A list of a few hundred items, including many checked ones, still opens, checks, and clears without a
  visible delay (N-09).

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: Users MUST be able to add a grocery item with only a name; it is created unchecked. Quantity and
  unit are optional and kept exactly as typed.
- **FR-002**: The system MUST assign each new item an aisle from a fixed, ordered set of store aisles, chosen from
  the item's name by a deterministic rule in the shared core, with Other for names it can't place; the same name
  gets the same aisle on every device. Users MUST be able to move any item to another aisle (per D5).
- **FR-003**: The list MUST be shown grouped by aisle in the fixed aisle order, unchecked items first; checked
  items MUST stay visible, set apart from unchecked ones, until cleared.
- **FR-004**: Users MUST be able to check and uncheck an item in one action; the checked state persists across
  relaunch, relock, backup and restore, and sync.
- **FR-005**: Users MUST be able to edit an item's name, quantity, unit, and aisle, delete an item, and clear all
  checked items at once; a deletion or clear MUST offer Undo, which restores exactly what it removed.
- **FR-006**: Items with the same normalized name (ADR-025 normalization) MUST be shown on one line, combining
  quantities per D2; checking that line checks every item on it, and the line shows which recipes it came from.
- **FR-007**: Users MUST be able to add a recipe's ingredients from the recipe screen through a review that
  preselects the ingredients not covered by in-stock pantry items (per D3), shows covered and optional
  ingredients unselected, uses the quantities at the servings shown, and adds only what the owner confirms, as
  one change. Nothing changes if the review is cancelled or the app closes.
- **FR-008**: Pantry coverage in the review MUST use the shared core's coverage rule from the pantry feature
  (001-pantry D1-B), for the revision the app displays, so the review and the recipe's coverage line agree.
- **FR-009**: Every item added from a recipe MUST record that recipe; users MUST be able to remove all items a
  recipe added in one action, leaving other items untouched.
- **FR-010**: When checked items are cleared, the system MUST offer to mark matching
  out-of-stock pantry items in stock, none selected, and MUST change the pantry only for the items the owner
  confirms, in the same change as the clear. The grocery list MUST never change the pantry otherwise, and the
  pantry MUST never change the grocery list (ADR-009, 001-pantry FR-009).
- **FR-011**: Every grocery action (add, edit, check, uncheck, move, delete, clear, undo, add from a recipe,
  remove a recipe, and a confirmed restock) MUST be one vault transaction that records all its sync ops, so
  grocery lists and items sync (R-15), back up and restore (R-14), and export to the JSON overlay exactly as the
  entity matrix in `docs/release-alpha.md` states.
- **FR-012**: Deleted grocery items MUST be excluded from the list and the open export, kept in vault
  snapshots, and synced as tombstones.
- **FR-013**: Grocery item names, quantities, units, and aisles MUST never appear in logs, crash reports,
  notifications, widgets, or any network request other than encrypted sync (N-01, N-02, N-13).
- **FR-014**: Grocery lists MUST work fully offline and without an Apple Account (N-03), so the list works in a
  store with no signal.
- **FR-015**: Grocery screens MUST meet the accessibility baseline: VoiceOver labels and actions on all
  controls, Dynamic Type, and checked state not conveyed by color alone (N-10).
- **FR-016**: Grocery lists MUST be available on iPhone and Mac in the one multiplatform app (N-06).
- **FR-017**: Op-model fixtures MUST define the sync ops and expected merged result for list create, item
  create, edit, check, uncheck, aisle move, delete, restore (Undo), clear checked, add from a recipe, and remove
  a recipe, and for concurrent check versus uncheck, edit versus delete, uncheck versus clear (plan Revisions:
  a clear only removes checked items), and the same name added on two devices. Each concurrent case lists its
  expected state and recorded losing values (ADR-025 §6.6) and is checked in every permutation of delivery
  order and with a duplicate delivery. This is the M1.5 sync gate; executable remote apply and live two-device
  proof are M2.
- **FR-018**: Grocery calls across the app/core boundary MUST follow N-08: no panic escapes, network work never
  holds the vault, and lock, restore, and migration cancel or finish pending grocery work without a partial
  change.

### Key Entities *(include if feature involves data)*

- **Grocery list** (household, synced): a name, deleted flag, created and updated times. The app uses one list
  per D1. Already defined in the vault, snapshot, and export formats and ADR-025 §6.3.
- **Grocery item** (household, synced): the list it belongs to, a name, checked flag, optional quantity and unit
  (text as typed), optional aisle, optional recipe it came from, deleted flag, created and updated times.
  Duplicates are allowed. Already defined; this feature adds no persisted fields.
- **List line** (derived, never stored): the items with one normalized name, their combined quantity per D2,
  and the recipes they came from.
- **Add-to-groceries review** (ephemeral, device-local): a recipe's ingredients at the shown servings, each
  marked to buy, in the pantry, or optional; discarded on cancel.
- **Aisle set** (fixed, shipped with the app): the ordered store aisles and the naming rule that places an item.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: The owner can add an item by name in under 5 seconds and check it off in one tap.
- **SC-002**: Adding a recipe's ingredients takes at most three actions from the recipe screen (open, review,
  confirm) and under 15 seconds for a 12-ingredient recipe.
- **SC-003**: With 300 grocery items (half checked) and 500 pantry items on the N-09 baseline library, opening
  the list, each item action, Add to Groceries for a 30-ingredient recipe, and Clear Checked each complete in
  under 100 ms on the owner's iPhone and Mac.
- **SC-004**: For a fixture set of item names, aisle placement is the expected aisle in 100% of cases on both
  iPhone and Mac; for fixture recipes and pantries, the review preselects exactly the expected ingredients.
- **SC-005**: For fixture items, the combined line quantities equal the expected text in 100% of cases, and no
  quantity is combined across units or non-numeric text that D2 doesn't allow.
- **SC-006**: A vault snapshot restore and an open-export import into a clean vault reproduce every live list
  and item with identical fields, checked state, and identity; snapshots also reproduce deleted items.
- **SC-007**: A scan of the app container after grocery use finds no plaintext markers placed in item names,
  quantities, units, or aisles, including in staging, caches, and app-switcher snapshots (N-02 procedure in
  `docs/plaintext-at-rest.md`).
- **SC-008**: Every op-model fixture in FR-017 produces its expected state and recorded losing values in every
  permutation of delivery order and with duplicate delivery.
- **SC-009**: Tests show that locking, restoring, or migrating the vault while a grocery action or Add to
  Groceries is in flight leaves no partial change, raises no crash across the app/core boundary, and leaves no
  vault handle open after relock (N-08).
- **SC-010**: In tests and in the 14-day dogfood, zero pantry changes happen from the grocery list without an
  explicit, confirmed owner action.

## Assumptions

- One user and one Apple ID (OD-6); grocery lists and items are household-scoped with no owner.
- One shopper per trip and one store layout; aisle order is a fixed, sensible default, not per store.
- The list holds up to a few hundred items; the library up to about 3,000 recipes (release-alpha assumptions).
- Quantities added from a recipe are the ones the recipe screen shows at its current servings, including smart
  scaling if it's on; changing the recipe's servings later doesn't change items already on the list.
- Aisle placement starts from the CLI's keyword categorizer (13 aisles: Produce, Meat & Seafood, Dairy & Eggs,
  Bakery & Bread, Grains & Pasta, Canned & Jarred, Oils & Vinegars, Spices & Seasonings, Condiments & Sauces,
  Baking, Frozen, Beverages, Other), moved into the shared core; the plan may refine its rules and must keep
  them deterministic.
- Adding a meal plan's recipes to the list is #191; it will reuse this feature's add-from-recipe review.
- Mockups of the list, the review, and (if kept) the restock offer are chosen during planning, as for the
  pantry.

## Traceability *(mandatory)*

- **Release requirements**: R-12 (grocery lists; journey J8, stage M1.5), except "or the meal plan", which
  #191 (R-13) delivers. Coverage obligations from the entity matrix: R-14 (backup, restore, export), R-15
  (synced entity; op-model fixtures now, live sync in M2), R-16 and R-17 (conflict, deletion, and version
  safety; proven in M2 with #195 and #196). Reads R-11 (pantry coverage). Constraints: N-01, N-02, N-03, N-05,
  N-06, N-08, N-09, N-10, N-13.
- **Issue**: #190
- **Related ADRs**: [ADR-009](../../docs/adr/009-pantry-model.md) (pantry and grocery model; grocery
  subtracts only what the pantry can honestly support, confirmed changes only; status Accepted 2026-12-14),
  [ADR-007](../../docs/adr/007-unit-conversion.md) (quantities are correct or the operation is refused; status
  Proposed), [ADR-024](../../docs/adr/024-iphone-mac-first-product-direction.md),
  [ADR-025](../../docs/adr/025-sync-protocol-v1.md) §6.3 (`grocery_list`, `grocery_item`; duplicates allowed)
  and §6.6 (dependents of a recipe are hidden, not deleted).

## Current behavior and evidence *(mandatory)*

| Surface | Current behavior | Source |
| --- | --- | --- |
| Vault schema | `grocery_lists` (household, `name`, `deleted`, timestamps) and `grocery_items` (household, `list`, `name`, `checked`, optional `qty`, `unit`, `aisle`, `recipe`, `deleted`, timestamps) exist, with an index on `list`. | `crates/fond-store/vault-migrations/V001__vault_format_v1.sql` (`CREATE TABLE grocery_lists`, `grocery_items`) |
| Vault writes | Generic `Vault::put` / `delete_entity` / `restore_entity` accept both kinds with UUIDv7 IDs. A local write must reference a live list and a visible recipe (`check_reference`). Each call is one `ops::Batch`; there is no typed grocery API and no multi-item action in one batch. | `crates/fond-store/src/vault/entity.rs` (`check_reference`); `crates/fond-store/src/vault/schema.rs` (`GROCERY_LIST`, `GROCERY_ITEM`) |
| Vault tests | A test creates a list and an item and checks it; no test covers grocery merge of remote ops (remote apply is #195). | `crates/fond-store/src/vault/tests.rs` (the `EntityKind::GroceryList` / `GroceryItem` puts near the `milk` assertions) |
| Snapshot | Both tables are in `FONDSNP1` with all columns, deleted rows included. | `crates/fond-store/src/vault/snapshot.rs`; `docs/snapshot-format-v1.md` |
| Open export | Live items and lists are written to the JSON overlay; a deleted list with live items is exported with `"deleted": 1`; hidden recipes that live items point to are exported as stubs (ID and slug only). | `crates/fond-store/src/vault/export.rs`; `docs/export-format-v1.md` |
| Sync protocol | `grocery_list` and `grocery_item` are household entities with UUIDv7 identity; grocery items allow duplicates; items of a hidden recipe are hidden, not deleted (not yet exercised: remote apply is #195). | `docs/adr/025-sync-protocol-v1.md` §6.3, §6.6 |
| Pantry coverage | The shared core computes recipe coverage by in-stock pantry items (001-pantry D1-B), and the FFI exposes it for the displayed revision. | `crates/fond-core/src/pantry.rs` (`coverage`); `crates/fond-ffi/src/pantry.rs` (`pantry_coverage`) |
| Grocery logic | Exists only for the CLI's file-based home: `GroceryRepository::from_recipe` and `from_plan` build lists on the fly (not stored or checkable), subtract pantry-covered ingredients, merge quantities with fraction parsing, and place items in 13 aisles with a keyword categorizer. Not reachable from the app's vault. | `crates/fond-store/src/grocery.rs` (`categorize_ingredient`, `CATEGORY_ORDER`, `aggregate_sourced_ingredients`) |
| FFI | No grocery functions; the pantry is the closest pattern. | `crates/fond-ffi/src/pantry.rs` |
| App | No grocery screens. The library has a Pantry destination (sidebar on Mac/iPad, toolbar on iPhone); the recipe screen shows pantry coverage. | `apple/FondApp/Sources/LibraryView.swift`; `apple/FondApp/Sources/PantryViews.swift`; `apple/FondApp/Sources/RecipeView.swift` |

## Data, security, and recovery *(mandatory)*

- **Persisted data and migrations**: Unchanged format. The grocery tables, their op shapes, snapshot columns,
  and export overlay already exist at v1; no migration, no new field, and no format version change. The aisle
  is stored per item in the existing `aisle` field. If planning finds a needed field (for example, remembering
  an aisle per name, or a manual sort order), that becomes a format change requiring its own decision and doc
  updates.
- **Encryption, keys, and secrets**: Grocery data lives only in the SQLCipher vault and travels only inside
  sync envelopes, encrypted snapshots, and (after the plaintext warning) open exports. No new keys; no plaintext
  caches, widgets, or temp files.
- **Interruption and recovery**: each grocery action is one vault transaction; relock, restore, migration,
  termination, or failure keeps all of it or none, and pending work is cancelled or finished per N-08. The
  Add-to-Groceries review and the restock offer are ephemeral: if the app closes first, nothing changes. Undo
  is available for a few seconds after a delete or clear; after that, snapshots still hold the deleted items.
- **Privacy**: item names are authored content and never appear in logs, notifications, crash reports, widgets,
  or network requests other than encrypted sync. The restock offer is an in-app prompt, never a notification.

## Out of scope

- Adding a meal plan to the list (#191, R-13).
- Unit conversion between different units ("1 stick" and "113 g" of butter), beyond what D2 allows.
- Per-store aisle layouts, custom aisles, or remembering an aisle per name across items (would need a format
  change).
- Several named lists, shared lists with other people, or list sharing outside the app (D1; sharing is
  post-alpha).
- Prices, budgets, barcode scanning, store integrations, or online ordering (no network beyond sync, N-13).
- Widgets, Siri, Shortcuts, Apple Watch, and Reminders export (dormant or not in the alpha).
- Live two-device sync proof of grocery data (M2, with #195).
- Migrating grocery data from the CLI home (R-02 excludes legacy overlay data).

## Decisions

### D1: One list or several

- **Options**: A: one list, "Groceries", created on first use; no list management in the UI. B: several named
  lists the owner creates, renames, and deletes (for example one per store). C: one list now, with the format
  already able to hold several if a later version adds them.
- **Recommendation**: A (which is C in practice: the format already allows several lists). One shopper, one
  household, and one store is the alpha's case, and it keeps the in-store screen simple. Deleting the list as a
  whole isn't offered; Clear Checked and Delete cover items.
- **Status**: Decided (2026-12-23): option A

### D2: How the same ingredient from several sources is shown

- **Options**: A: keep one stored item per source (each recipe's ingredient and each hand-added entry, with its
  recipe), and show them on one line per normalized name; the line sums quantities only when every item has
  the same unit (or none) and a number fond can parse ("1 onion" + "½ onion" → "1½ onion"), and otherwise lists
  them side by side ("200 g · 1 stick"). Checking the line checks every item on it. B: merge at add time into one
  stored item with a summed quantity where possible, dropping per-recipe links. C: show every stored item as its
  own line.
- **Recommendation**: A. It never fakes precision (ADR-007, ADR-009), keeps each item's recipe so Remove Recipe
  is exact, matches the protocol's "duplicates allowed" so two devices adding milk never conflict, and needs no
  format change. The line rule lives in the shared core so iPhone and Mac agree.
- **Status**: Decided (2026-12-23): option A

### D3: What "pantry-aware" does when adding a recipe

- **Options**: A: a review before adding: ingredients the pantry covers (in stock, by the pantry coverage rule)
  and optional ingredients are listed but not selected; the rest are selected; the owner confirms. B: add only
  the uncovered ingredients with no review, and say how many were skipped. C: add everything and label covered
  items "in pantry".
- **Recommendation**: A. It subtracts what the pantry can honestly support but leaves the call to the owner
  (the pantry may say "in stock" when there's too little), matches the pantry's confirmed-change pattern, and
  makes a wrong fuzzy match visible before it costs a trip.
- **Status**: Decided (2026-12-23): option A

### D4: Restocking the pantry from checked items

- **Options**: A: when clearing checked items, offer to mark matching out-of-stock pantry items in stock, none
  selected, saved with the clear as one change (US3). B: no link in this feature; the owner uses the pantry's
  Back in Stock. C: checking an item marks the pantry item in stock automatically.
- **Recommendation**: A, as a P3 story the plan can drop without affecting US1–US2. It saves the most common
  follow-up after shopping while keeping every pantry change confirmed; C would change the pantry silently, which
  ADR-009 and 001-pantry FR-009 rule out.
- **Status**: Decided (2026-12-23): option A

### D5: Moving an item to another aisle

- **Options**: A: the move applies to that item only; a later "milk" is placed by the rule again. B: remember the
  owner's aisle for that name and use it for later items (needs a new synced field or entity: a format change).
- **Recommendation**: A for the alpha, with no format change; B can follow if dogfood shows the rule
  misplaces items the owner buys often.
- **Status**: Decided (2026-12-23): option A

## Approval

| Date | Gate | Decision |
| --- | --- | --- |
| 2026-12-23 | Spec | Accepted by the maintainer, with D1: A, D2: A, D3: A, D4: A, D5: A |
