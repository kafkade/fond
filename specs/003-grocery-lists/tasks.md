---

description: "Tasks for 003-grocery-lists"
---

# Tasks: Grocery lists (pantry-aware, aisle-grouped, checkable)

**Input**: Design documents from `specs/003-grocery-lists/`

**Prerequisites**: [plan.md](plan.md) (Accepted 2026-12-23), [spec.md](spec.md) (Accepted 2026-12-23), [research.md](research.md), [data-model.md](data-model.md), [contracts/](contracts/), [quickstart.md](quickstart.md)

**Tests**: Included. The plan's Verification table names a test for every FR and SC, and the spec requires
executable op-model fixtures (FR-017).

**Organization**: Tasks are grouped by user story so each story can be implemented and tested on its own.

**Authorization**: The plan is accepted, and the maintainer authorized implementation on 2026-12-23 (plan.md,
Approval; see `AGENTS.md`, "Spec-Driven Workflow").

## Format: `[ID] [P?] [Story] Description`

- **[P]**: Can run in parallel (different files, no dependencies)
- **[Story]**: Which user story this task belongs to (US1, US2, US3)
- Paths are repository-relative. "Fixture NN" refers to the table in
  [contracts/grocery-ops-fixtures.md](contracts/grocery-ops-fixtures.md). "data-model.md `grocery_item.x`"
  cites the field rule in [data-model.md](data-model.md).

## Phase 1: Setup (Shared Infrastructure)

**Purpose**: Module scaffolding

- [x] T001 Add `pub mod grocery;` with an empty module and doc comment (R-12, ADR-009, research R3–R4) in `crates/fond-core/src/lib.rs` and new `crates/fond-core/src/grocery.rs` (verified 2026-12-23: `cargo test -p fond-core grocery` 6 passed)
- [x] T002 [P] Add `mod grocery;` and the re-export point for the typed API (research R1) in `crates/fond-store/src/vault/mod.rs`, new `crates/fond-store/src/vault/grocery.rs`, and new `crates/fond-store/src/vault/grocery/tests.rs` (verified 2026-12-23: `cargo test -p fond-store --lib vault::grocery` 16 passed)
- [x] T003 [P] Add `mod grocery;` for the FFI grocery methods (contract: [vault-and-ffi.md](contracts/vault-and-ffi.md)) in `crates/fond-ffi/src/lib.rs` and new `crates/fond-ffi/src/grocery.rs` (verified 2026-12-23: module wired in `lib.rs`; `cargo test -p fond-ffi --features sqlcipher` passed)

---

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: The shared fixture model and the list read every story uses

**⚠️ CRITICAL**: No user story work can begin until this phase is complete

- [x] T004 Move the reference §6.6 model (fixture loader, happened-before, causal delivery, permutations, duplicate delivery, winner by HLC then op `id`, conflict rows) out of `crates/fond-store/tests/pantry_ops_model.rs` into new `crates/fond-store/tests/common/ops_model.rs`, parametrized by fixture directory, entity kinds, and field lists (research R8); `pantry_ops_model.rs` keeps its fixtures, toy self-tests, and assertions, and `cargo test -p fond-store --test pantry_ops_model` passes unchanged (verified 2026-12-23: `cargo test -p fond-store --test pantry_ops_model` 3 passed with the same delivery-order counts as before the move (fixture 09: 40,320))
- [x] T005 Implement `GroceryRow` and `Vault::grocery_items()` returning `GroceryView { items, hidden }`: live items of live lists whose recipe is empty or visible (`vault::recipe::is_visible`), and the count of live items hidden by a non-visible recipe (research R7; data-model.md `grocery_item.list`, `grocery_item.recipe`, `grocery_item.deleted`, `grocery_list.deleted`) in `crates/fond-store/src/vault/grocery.rs` (verified 2026-12-23: `a_deleted_recipe_refuses_adds_and_hides_its_items_until_restored`, `every_live_list_is_one_list_and_adds_go_to_the_oldest` passed)

**Checkpoint**: Foundation ready; user stories can begin

---

## Phase 3: User Story 1 - Keep a grocery list and check it off in the store (Priority: P1) 🎯 MVP

**Goal**: Add, edit, check, uncheck, move, delete, Undo, and clear grocery items, grouped by aisle into lines, on
iPhone and Mac, each as one vault change with its sync ops, offline.

**Independent Test**: On a fresh vault, add, edit, move, check, uncheck, delete and undo, and clear checked items;
relaunch offline and relock; the list and checked states are unchanged (quickstart §4 steps 1–3 and 8).

### Tests for User Story 1

- [x] T006 [P] [US1] Write the aisle table: about 60 names across all thirteen aisles in shop order, compound names before single words ("chicken broth" → `canned`, "fish sauce" → `condiments`, "coconut milk" → `canned`), whole-word matching, non-Latin and unknown names → `other`, `Aisle::from_key` for every key plus unknown and empty → `Other` (research R3; data-model.md `grocery_item.aisle`) in `crates/fond-core/src/grocery.rs` (`#[cfg(test)] mod tests`) (verified 2026-12-23: `names_go_to_the_expected_aisle` (79 names), `a_phrase_is_in_one_aisle_only`, `aisle_keys_round_trip_and_unknown_text_is_other` passed)
- [x] T007 [P] [US1] Write the lines table: grouping by ADR-025 normalized name and checked state; line aisle = smallest-ID item's; sums of integers, decimals, fractions, mixed and Unicode fractions with equal units (case and space insensitive) or none; side-by-side " · " text in item-ID order for different units, ranges, "about", and words; items without a quantity contribute nothing; distinct recipes; order: aisles in shop order, names within an aisle, then In Cart; identical output for shuffled input (research R4; data-model.md "Line", "List view") in `crates/fond-core/src/grocery.rs` (verified 2026-12-23: the three lines and quantity tests passed)
- [x] T008 [P] [US1] Write vault tests named in the plan's Verification table (FR-001–FR-005, FR-011): first add creates the list and the item in one batch, later adds reuse it; with two live lists, adds go to the smallest ID and both lists' items are listed (research R2); add with name only (data-model.md `grocery_item.name`, `grocery_item.checked`); quantity and unit kept as typed (data-model.md `grocery_item.qty`, `grocery_item.unit`); an empty or whitespace-only name is refused and writes nothing; a 1,000-character name and non-Latin names ("Ψωμί", "味噌") are stored and listed unchanged; a new item inherits the aisle of a live unchecked item with the same normalized name, else `aisle_for`; edit keeps checked state; a deleted item can't be edited; check, uncheck, move, delete, and restore touch only the seen IDs and skip unknown, deleted, and unchanged ones; clear checked deletes only seen checked items; an action that changes nothing commits nothing; each action leaves exactly one outbox entry in `crates/fond-store/src/vault/grocery/tests.rs` (verified 2026-12-23: `cargo test -p fond-store --lib vault::grocery` 16 passed)
- [x] T009 [P] [US1] Write single-device fixtures 01–06 (first add, edit, check then uncheck, move a line, delete then Undo, clear checked) in `crates/fond-store/tests/fixtures/grocery-ops/01-first-add.json` … `06-clear-checked.json` (verified 2026-12-23: `cargo test -p fond-store --test grocery_ops_model` passed, 15 fixtures in every delivery order)
- [x] T010 [P] [US1] Write two-device fixtures 10–15 (same name on two devices, check versus uncheck, edit versus delete then Undo, check versus clear, two lists created offline, check that saw the other's add) in `crates/fond-store/tests/fixtures/grocery-ops/10-*.json` … `15-*.json` (verified 2026-12-23: `cargo test -p fond-store --test grocery_ops_model` passed, 15 fixtures in every delivery order; fixture 13 is uncheck versus clear, plan Revisions)
- [x] T011 [US1] Write the grocery runner over the shared model (fields per the fixtures contract, "Fields checked") in new `crates/fond-store/tests/grocery_ops_model.rs` (verified 2026-12-23: `cargo test -p fond-store --test grocery_ops_model` passed, 15 fixtures in every delivery order; it also checks pantry fields for fixture 07)
- [x] T012 [US1] Add shape tests asserting the typed API's outbox ops equal fixtures 01–06 apart from `id` and `hlc` in `crates/fond-store/src/vault/grocery/tests.rs` (verified 2026-12-23: `the_api_writes_the_single_device_fixture_ops` passed for 01–06)

### Implementation for User Story 1

- [x] T013 [US1] Implement the `Aisle` set, `aisle_for(name)`, and `Aisle::from_key`, ported from the CLI's `categorize_ingredient` and `CATEGORY_ORDER` with whole-word matching after ADR-025 normalization (research R3; data-model.md `grocery_item.aisle`) in `crates/fond-core/src/grocery.rs` (verified 2026-12-23: `cargo test -p fond-core grocery` 6 passed; phrase table instead of ordered checks, plan Revisions)
- [x] T014 [US1] Implement `lines(items)` with a strict quantity parse (no ranges or approximations; reuse `quantity::format_quantity`) per research R4 and contract vault-and-ffi.md in `crates/fond-core/src/grocery.rs` (verified 2026-12-23: `cargo test -p fond-core grocery` 6 passed; exact fractions instead of `format_quantity`, plan Revisions)
- [x] T015 [US1] Implement `grocery_add(name, qty, unit)`: create the list in the same batch when no live list exists (data-model.md `grocery_list.id`, `grocery_list.name`), one new item per add (data-model.md `grocery_item.id`), target the smallest-ID live list (data-model.md `grocery_item.list`), inherit or place the aisle (data-model.md `grocery_item.aisle`), one `Batch` via `entity::validate` and `entity::write_put` in `crates/fond-store/src/vault/grocery.rs` (verified 2026-12-23: `cargo test -p fond-store --lib vault::grocery` 16 passed)
- [x] T016 [US1] Implement `grocery_edit` (`Keep | Set | Clear` for `qty` and `unit`; `name` set only, non-empty), `grocery_set_checked(ids, checked)`, and `grocery_move(ids, aisle)` (data-model.md `grocery_item.name`, `grocery_item.qty`, `grocery_item.unit`, `grocery_item.checked`, `grocery_item.aisle`; action table) in `crates/fond-store/src/vault/grocery.rs` (verified 2026-12-23: `cargo test -p fond-store --lib vault::grocery` 16 passed)
- [x] T017 [US1] Implement `grocery_delete(ids)`, `grocery_restore(ids)`, and `grocery_clear_checked(seen, &[])` without restock (data-model.md `grocery_item.deleted`; research R6) in `crates/fond-store/src/vault/grocery.rs` (verified 2026-12-23: `cargo test -p fond-store --lib vault::grocery` 16 passed)
- [x] T018 [US1] Make T006–T012 pass: `cargo test -p fond-core grocery`, `cargo test -p fond-store vault::grocery`, `cargo test -p fond-store --test grocery_ops_model`, and `cargo test -p fond-store --test pantry_ops_model` (verified 2026-12-23: `cargo test -p fond-core grocery` 6 passed; `cargo test -p fond-store --lib vault::grocery` 16 passed; both ops-model suites passed)
- [x] T019 [US1] Add snapshot and open-export round-trip assertions for lists and live, checked, and deleted items written through the typed API (FR-012, SC-006) in `crates/fond-store/src/vault/tests.rs` (verified 2026-12-23: `grocery_items_round_trip_through_snapshots_and_open_exports` passed)
- [x] T020 [P] [US1] Expose `grocery_list` (grouped by `fond_core::grocery::lines`, with recipe titles and the hidden count), `grocery_add`, `grocery_edit`, `grocery_set_checked`, `grocery_move`, `grocery_delete`, `grocery_restore`, and `grocery_clear_checked` with DTOs following `src/pantry.rs` (contract: vault-and-ffi.md) in `crates/fond-ffi/src/grocery.rs`, with tests in new `crates/fond-ffi/tests/grocery.rs` (SQLCipher-gated) (verified 2026-12-23: `fond-ffi` `tests/grocery.rs` passed, in the 519-test SQLCipher run)
- [x] T021 [P] [US1] Add lifecycle tests: invalidate the handle during a grocery write and during Clear Checked; expect `Closed` or `Cancelled` and no partial batch (FR-018, SC-009) in `crates/fond-ffi/tests/lifecycle.rs` (verified 2026-12-23: grocery relock cases in `tests/lifecycle.rs` passed, in the 519-test SQLCipher run)
- [x] T022 [US1] Write the surface brief and direction contract for the Groceries screen (Operate mode; research R9) in `.impeccable/surfaces/`, render mockups of the list (aisles, In Cart, a combined line, a line with recipes, the hidden footer), the item editor, the empty state, and the Undo bar on iPhone and Mac, show them to the maintainer, and STOP until a layout is chosen; record the choice in the plan's Revisions in `specs/003-grocery-lists/plan.md` (verified 2026-12-23: four layouts and a states sheet rendered; the maintainer chose A with an iPhone Store Mode toggle to D and accepted its rendering; recorded in plan Revisions with `mockups/`; surface brief and direction contract written for `GroceryViews.swift`)
- [x] T023 [US1] Implement `GroceryModel` (list view, add, edit, check, move, delete, Undo IDs only, clear; refresh after each change and on library changes; drop state on relock) in new `apple/FondApp/Sources/GroceryModel.swift` (verified 2026-12-23: `GroceryTests` 9 passed on macOS and iOS Simulator)
- [x] T024 [US1] Implement the list, item editor, and Undo bar per the chosen mockup, with VoiceOver labels and actions, Dynamic Type, and checked state not shown by color alone (FR-015) in new `apple/FondApp/Sources/GroceryViews.swift` (verified 2026-12-23: built on both platforms; matches the chosen mockups in the T049 review; each amount is one row that opens Edit Item, see plan Revisions)
- [x] T025 [US1] Add the Groceries destination after Pantry to the sidebar and the compact toolbar in `apple/FondApp/Sources/LibraryView.swift` (verified 2026-12-23: sidebar shown in `mac-groceries-light` and `ipad-groceries-split-light`; at compact width Show List opens the list in a sheet)
- [x] T026 [US1] Add a grocery fixture to the design-capture library and grocery shots (`iphone-groceries-*`, `ipad-groceries-*`, `mac-groceries-*`) in `apple/FondApp/Sources/DesignCapture.swift`, `apple/FondApp/Tests/FondTests/DesignSnapshotTests.swift`, and `apple/FondApp/Tests/FondDesignUITests/DesignCaptureUITests.swift` (verified 2026-12-23: 24 iPhone and iPad captures rendered by `DesignSnapshotTests`; the `groceries` Mac scene launches, but its two `DesignCaptureUITests` shots weren't run (Automation Mode needs a password), so the Mac captures came from a temporary self-capture, since removed)
- [x] T027 [US1] Write app tests for add, aisles, combined lines, check and uncheck, move, delete and Undo, clear, relaunch and relock in new `apple/FondApp/Tests/FondTests/GroceryTests.swift` (verified 2026-12-23: `GroceryTests` 9 passed on macOS and iOS Simulator)

**Checkpoint**: User Story 1 is usable on both devices and the M1.5 grocery sync gate for its fixtures passes

---

## Phase 4: User Story 2 - Add a recipe's ingredients, minus what the pantry has (Priority: P2)

**Goal**: From a recipe, a review preselects only the ingredients the pantry doesn't cover, at the servings
shown; confirming adds them as one change; a recipe's items can be removed together.

**Independent Test**: With a known pantry and fixture recipe, the review preselects exactly the uncovered
non-optional ingredients; confirm adds exactly the selection; Remove Recipe removes exactly that recipe's items
(quickstart §4 steps 4–5 and 7; SC-004).

### Tests for User Story 2

- [x] T028 [P] [US2] Write vault tests for `grocery_add_from_recipe` (one batch, each item with `recipe`, aisles placed or inherited, refused with nothing written when the recipe isn't visible or a row name is empty) and `grocery_remove_recipe` (only that recipe's live items; hand-added and other recipes' items stay) (FR-009; data-model.md `grocery_item.recipe`) in `crates/fond-store/src/vault/grocery/tests.rs` (verified 2026-12-23: `a_recipes_items_are_added_and_removed_together`, `a_deleted_recipe_refuses_adds_and_hides_its_items_until_restored` passed)
- [x] T029 [P] [US2] Write fixtures 08 (add from a recipe) and 09 (remove a recipe's items) and extend the shape tests to them in `crates/fond-store/tests/fixtures/grocery-ops/08-add-from-recipe.json`, `09-remove-recipe.json`, and `crates/fond-store/src/vault/grocery/tests.rs` (verified 2026-12-23: `cargo test -p fond-store --test grocery_ops_model` passed, 15 fixtures in every delivery order; shape test covers 08 and 09)
- [x] T030 [P] [US2] Write FFI tests for `grocery_review`: displayed revision; `Changed` for a stale `expected_revision` and `Missing` for a deleted recipe; quantities equal `scale_recipe` for the same factor and rules; `selected` is true only for uncovered non-optional ingredients; covered rows name the pantry item; `on_list` set by a live unchecked item with the same normalized name; matches equal `pantry_coverage` for the same recipe and pantry (FR-007, FR-008; data-model.md "Review row") in `crates/fond-ffi/tests/grocery.rs` (verified 2026-12-23: review cases in `crates/fond-ffi/tests/grocery.rs` passed, in the 519-test SQLCipher run)

### Implementation for User Story 2

- [x] T031 [US2] Implement `grocery_add_from_recipe(recipe, rows)` and `grocery_remove_recipe(recipe)` per the data-model.md action table, one item per confirmed row, duplicates by name allowed (data-model.md `grocery_item.id`, `grocery_item.recipe`), in `crates/fond-store/src/vault/grocery.rs` (verified 2026-12-23: `cargo test -p fond-store --lib vault::grocery` 16 passed)
- [x] T032 [US2] Implement `grocery_review(recipe, expected_revision, scale, rules)`: read the recipe view, in-stock pantry names, and live unchecked names in one handle job; parse, scale, and match outside it under the `cook.rs` panic guard (research R5); expose `grocery_add_from_recipe` and `grocery_remove_recipe` in `crates/fond-ffi/src/grocery.rs` (verified 2026-12-23: T030 tests pass)
- [x] T033 [US2] Add a review-during-relock case to `crates/fond-ffi/tests/lifecycle.rs` (SC-009) (verified 2026-12-23: passed, in the 519-test SQLCipher run)
- [x] T034 [US2] Render mockups of Add to Groceries on the recipe screen and the review sheet (to buy, in your pantry, optional, already on the list) on iPhone and Mac, show them to the maintainer, and STOP until one is chosen; record it in `specs/003-grocery-lists/plan.md` Revisions (verified 2026-12-23: the button, three review layouts, and a states sheet rendered; the maintainer chose A "Sorted sheet"; recorded in plan Revisions with `mockups/`)
- [x] T035 [US2] Add Add to Groceries to the recipe screen and the review sheet per the chosen mockup, passing the card's current scale and rules and the displayed revision; on `Changed` reload the review, on `Missing` or a refused add close it with a message in `apple/FondApp/Sources/RecipeView.swift` and `apple/FondApp/Sources/GroceryViews.swift` (verified 2026-12-23: `testTheReviewSelectsWhatThePantryLacksAndAddsOnlyWhatIsConfirmed`, `testAReviewOfAnEditedRecipeShowsItsCurrentIngredientsAndADeletedOneAddsNothing`; a recipe with no ingredients shows "This recipe lists none." and no button (`RecipeView.swift`))
- [x] T036 [US2] Show each line's recipes, a Remove Recipe menu of the recipes on the list, and the hidden-items footer in `apple/FondApp/Sources/GroceryViews.swift` (verified 2026-12-23: `testTwoRecipesShareALineAndRemovingOneLeavesTheOther`)
- [x] T037 [US2] Write app tests: review preselection, cancel adds nothing, confirm adds exactly the selection at the shown servings, two recipes combine on one line, remove recipe, hidden items after deleting and restoring a recipe in `apple/FondApp/Tests/FondTests/GroceryTests.swift` (verified 2026-12-23: `GroceryTests` 9 passed on macOS and iOS Simulator)

**Checkpoint**: User Stories 1 and 2 work independently

---

## Phase 5: User Story 3 - Restock the pantry after shopping, only when confirmed (Priority: P3)

**Goal**: Clearing checked items offers to mark matching out-of-stock pantry items in stock, none selected; only
a confirmed, still-current selection changes the pantry, in the same change as the clear (D4-A).

**Independent Test**: Check items matching out-of-stock pantry items and clear; skip → pantry unchanged; confirm
one → only it is in stock; change it first → the sheet reloads (quickstart §4 step 6).

### Tests for User Story 3

- [x] T038 [P] [US3] Write vault tests for `grocery_restock_candidates(seen)` (only out-of-stock live pantry items, matched by the pantry coverage rule) and `grocery_clear_checked(seen, restock)`: tombstones and `present: true` puts in one batch; `Stale` writes nothing when a selected pantry item is deleted or already in stock; no other grocery action writes pantry ops (FR-010, SC-010) in `crates/fond-store/src/vault/grocery/tests.rs` (verified 2026-12-23: four restock tests passed, including `a_stale_restock_writes_nothing` and `no_other_grocery_action_touches_the_pantry`)
- [x] T039 [P] [US3] Write fixture 07 (clear checked with a confirmed restock) and extend the shape tests to it in `crates/fond-store/tests/fixtures/grocery-ops/07-clear-with-restock.json` and `crates/fond-store/src/vault/grocery/tests.rs` (verified 2026-12-23: `cargo test -p fond-store --test grocery_ops_model` passed, 15 fixtures in every delivery order; shape test covers 07)

### Implementation for User Story 3

- [x] T040 [US3] Implement `grocery_restock_candidates` and the restock compare-and-set in `grocery_clear_checked` per research R6 in `crates/fond-store/src/vault/grocery.rs` (verified 2026-12-23: `cargo test -p fond-store --lib vault::grocery` 16 passed)
- [x] T041 [US3] Expose `grocery_restock_candidates` and the restock argument with `GroceryClearDto { Cleared | Stale }` in `crates/fond-ffi/src/grocery.rs`, with tests in `crates/fond-ffi/tests/grocery.rs` (verified 2026-12-23: restock cases in `crates/fond-ffi/tests/grocery.rs` passed, in the 519-test SQLCipher run)
- [x] T042 [US3] Render mockups of the restock sheet after Clear Checked on iPhone and Mac, show them to the maintainer, and STOP until one is chosen; record it in `specs/003-grocery-lists/plan.md` Revisions (verified 2026-12-23: two options rendered on iPhone and Mac; the maintainer chose A "Sheet when you clear"; recorded in plan Revisions with `mockups/`)
- [x] T043 [US3] Show the restock sheet per the chosen mockup when candidates exist (none selected; skip clears only; reload on `Stale`) in `apple/FondApp/Sources/GroceryViews.swift` and `apple/FondApp/Sources/GroceryModel.swift` (verified 2026-12-23: restock tests in `GroceryTests`; `iphone-groceries-restock-light` capture)
- [x] T044 [US3] Write app tests: offer lists matches unselected, skip, confirm one, stale reload, no offer without matches, Undo restores the items but not the restock in `apple/FondApp/Tests/FondTests/GroceryTests.swift` (verified 2026-12-23: `GroceryTests` 9 passed on macOS and iOS Simulator)
- [x] T045 [US3] Add relock-during-a-grocery-action and restore-during-a-grocery-action cases: restore replaces the library only after `drained()`, the pending action fails with `Closed` or `Cancelled`, the restored vault has no partial change, and an open review or restock sheet is discarded (SC-009) in `apple/FondApp/Tests/FondTests/VaultControllerTests.swift` (verified 2026-12-23: `testRelockDuringAGroceryClearWritesNothingAndDropsTheOffer` (with an open review), `testRestoreDuringAGroceryClearLeavesTheRestoredLibraryUntouched`, both platforms)

**Checkpoint**: All user stories work independently

---

## Phase 6: Polish & Cross-Cutting Concerns

- [x] T046 [P] Add grocery name, quantity, and unit markers to the journey, including an item added from a recipe and a cleared, undone item (FR-013, SC-007) in `apple/FondApp/Tests/FondTests/PlaintextAtRestTests.swift` (verified 2026-12-23: `PlaintextAtRestTests` passed on macOS and iOS Simulator)
- [x] T047 [P] Add 300 grocery items (half checked) and a 500-item pantry to the 3,000-recipe library and time the list, one check, Add to Groceries for a 30-ingredient recipe, and Clear Checked (SC-003) in `apple/FondApp/Tests/FondTests/LibraryPerformanceTests.swift` (verified 2026-12-23: warm medians, macOS / iOS Simulator: list 1.8 / 1.7 ms, check 0.1 / 0.2 ms, add 30 ingredients 3.0 / 3.6 ms, clear 150 items 5.6 / 7.2 ms; at the FFI, owner devices pending in T051)
- [x] T048 [P] Note the typed grocery API, the one-list view, and the aisle keys, and that the format is unchanged, in `docs/vault-format-v1.md` (verified 2026-12-23: `npx markdownlint-cli2@0.22 "**/*.md"` 0 errors)
- [x] T049 Run impeccable's finish review of the grocery screens against the direction contract from T022, with iPhone, iPad, and Mac captures; apply its fixes in `apple/FondApp/Sources/GroceryViews.swift`; document the screens in a Groceries section of `DESIGN.md` (verified 2026-12-23: independent review: `fix` with four fixes, all applied; a second reviewer scored them resolved, `ship`; Groceries section added to `DESIGN.md`)
- [x] T050 Run the repository checks: `cargo fmt --all --check`, `cargo clippy -- -D warnings`, `cargo test`, then `source apple/scripts/sqlcipher-env.sh` and `cargo clippy -p fond-store -p fond-ffi --features sqlcipher --all-targets -- -D warnings` and `cargo test -p fond-store -p fond-ffi --features sqlcipher`, then the `Fond` scheme tests on macOS and an iOS Simulator no other project is using (verified 2026-12-23: fmt and clippy clean; `cargo test` 962 passed; SQLCipher clippy clean, 519 passed; `Fond` tests 143 passed on macOS, 144 on iOS Simulator; 0 failed)
- [ ] T051 Prepare the owner walk-through checklist from [quickstart.md](quickstart.md) §4 (steps 1–11, per device, plan rows) in new `specs/003-grocery-lists/checklists/owner-walkthrough.md`, then record the owner's results on both devices; record blocked steps as blocked (checklist prepared 2026-12-23; device results pending)
- [x] T052 [US2] Test that editing a recipe leaves its items on the list as added (spec US2 scenario 6) in `crates/fond-store/src/vault/grocery/tests.rs` (verified 2026-12-31: `editing_a_recipe_leaves_its_items_on_the_list_as_added`; `cargo test -p fond-store --lib vault::grocery` 17 passed)

---

## Dependencies & Execution Order

### Phase Dependencies

- **Setup (Phase 1)**: none
- **Foundational (Phase 2)**: after Setup; BLOCKS all stories
- **US1 (Phase 3)**: after Foundational
- **US2 (Phase 4)**: after Foundational and US1's vault add path (T015) and core lines (T014); its review reuses the pantry coverage rule, which already exists
- **US3 (Phase 5)**: after US1's clear (T017) and screens (T024)
- **Polish (Phase 6)**: after the stories in scope

### Within Each Story

- Tests first; they fail before implementation
- Core → vault → FFI → mockup gate → Swift model → views → app tests
- Mockup tasks (T022, T034, T042) are hard stops for the maintainer's choice

### Parallel Opportunities

- T002 and T003 in Setup
- US1: T006–T010 together (different files); T020 and T021 together once the vault API exists
- US2: T028, T029, and T030 together
- US3: T038 and T039 together
- Polish: T046, T047, and T048 together

## Parallel Example: User Story 1

```text
Task: "Aisle table in crates/fond-core/src/grocery.rs"
Task: "Vault tests in crates/fond-store/src/vault/grocery/tests.rs"
Task: "Single-device fixtures 01–06 in crates/fond-store/tests/fixtures/grocery-ops/"
Task: "Two-device fixtures 10–15 in crates/fond-store/tests/fixtures/grocery-ops/"
```

## Implementation Strategy

### MVP First (User Story 1)

1. Setup and Foundational
2. US1 through T019 (core, vault, fixtures, round trips): the grocery sync gate for US1's actions
3. US1 FFI and app (T020–T027) after the mockup choice
4. **STOP and validate** with quickstart §1–§3 and §4 steps 1–3 and 8

### Delivery as two PRs (plan "Delivery")

- **PR 1** (no app changes): T001–T002, T004–T019, T028–T029, T031, T038–T040, T048, plus `cargo` checks from
  T050, and TV01 for the rows it proves
- **PR 2**: T003, T020–T027, T030, T032–T037, T041–T047, T049–T051, TV01 for the remaining rows, TV02
  (changelog), TV03

## Notes

- [P] tasks touch different files and don't depend on incomplete tasks; tasks that share a file run in ID order
- Don't commit, branch, or open PRs: the maintainer commits (`AGENTS.md`, "Git Policy")
- Stop at any checkpoint to validate a story on its own

## Completion rules

- Tick a task only after its check passes, and note the evidence on the task
  line, for example `- [x] T012 … (verified: cargo test -p core passed)`.
- If the implementation contradicts the plan, stop and propose a revision for
  the plan's "Revisions" section instead of changing the design silently.
- Follow the repository's Git policy; don't commit unless `AGENTS.md` allows
  it.

## Phase 7: Verification and documentation

- [x] TV01 Fill the plan's Verification table with each command, result, and evidence in `specs/003-grocery-lists/plan.md` (verified 2026-12-23: automated rows filled; owner-device rows stay Pending until T051)
- [x] TV02 Update directly related documentation and the changelog's Unreleased section (Added: grocery lists) in `CHANGELOG.md` (verified 2026-12-23: `CHANGELOG.md`, `DESIGN.md`, `apple/README.md`)
- [ ] TV03 Update the release contract or issue checklists only as far as the evidence supports (`docs/release-alpha.md`: any note on R-12 that the meal-plan source is #191 needs the maintainer's approval; #190 acceptance boxes, only with maintainer authorization for issue edits)
