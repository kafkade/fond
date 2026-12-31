---

description: "Tasks for 004-meal-planning"
---

# Tasks: Meal planning

**Input**: Design documents from `specs/004-meal-planning/`

**Prerequisites**: [plan.md](plan.md) (Accepted 2026-12-24), [spec.md](spec.md) (Accepted 2026-12-24), [research.md](research.md), [data-model.md](data-model.md), [contracts/](contracts/), [quickstart.md](quickstart.md)

**Tests**: Included. The plan's Verification table names a check for every FR and SC, and the spec requires op-model
fixtures (FR-019). Within a story, write the tests first and see them fail.

**Organization**: Tasks are grouped by user story. Each task is tagged **(PR 1)** or **(PR 2)** by section, following
the plan's delivery: PR 1 is core, vault, fixtures, and docs; PR 2 is FFI, app, and changelog.

**Authorization**: these tasks don't authorize implementation. It starts when the maintainer says so, on a branch the
maintainer creates.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: can run in parallel (different files, no dependency on an unfinished task)
- **[Story]**: US1 (plan the week), US2 (shop for the week), US3 (change the plan)

## Phase 1: Setup

**Purpose**: Empty modules, so later tasks touch separate files

- [x] T001 [P] Add `pub mod plan;` and the new pure module (contract: [vault-and-ffi.md](contracts/vault-and-ffi.md)) in `crates/fond-core/src/lib.rs` and new `crates/fond-core/src/plan.rs` (verified 2026-12-24: `cargo test -p fond-core plan` 5 passed)
- [x] T002 [P] Add `mod plan;` with its test module and re-exports in `crates/fond-store/src/vault/mod.rs`, new `crates/fond-store/src/vault/plan.rs`, and new `crates/fond-store/src/vault/plan/tests.rs` (verified 2026-12-24: module and re-exports compile; clippy clean)

---

## Phase 2: Foundational (blocks all stories)

**Purpose**: Week and meal rules, range reads, and the fixture model that every story uses

- [x] T003 [P] Write core tests: `week_of` for every first weekday, across year ends and a leap day, and `None` out of range; meal keys and order; `by_day` gives one result for shuffled input, keeps unknown meal text after the four, and orders entries by ID (FR-002, FR-003, SC-006) in `crates/fond-core/src/plan.rs` (verified 2026-12-24: 5 tests in `fond_core::plan`)
- [x] T004 Implement `Meal`, `week_of`, `EntryRef`, and `by_day` (research R3, R5; the four meals are data-model.md `meal_entry.meal`) in `crates/fond-core/src/plan.rs` (after T003) (verified 2026-12-24: `cargo test -p fond-core plan` 5 passed)
- [x] T005 [P] Let the reference model accept a recipe's `rev` and `del` ops, which write no field (research R10); `cargo test -p fond-store --test pantry_ops_model --test grocery_ops_model` passes unchanged, in `crates/fond-store/tests/common/ops_model.rs` (verified 2026-12-24: pantry and grocery fixture tests passed unchanged)
- [x] T006 Write the fixture test: 13 fixtures, the fields in [plan-ops-fixtures.md](contracts/plan-ops-fixtures.md), every permutation and duplicate (FR-019, SC-009), in new `crates/fond-store/tests/plan_ops_model.rs` (after T005; it fails until T009, T021, and T030 add the fixtures) (verified 2026-12-24: `cargo test -p fond-store --test plan_ops_model` passed, 13 fixtures in every delivery order)
- [x] T007 Write and implement `plan_entries(from, to)`: shown entries of every live plan by date then ID, recipe titles, and the hidden count (research R2, R4, R7; shown and hidden are defined in data-model.md "Persisted entities"), rejecting a range that ends before it starts, in `crates/fond-store/src/vault/plan.rs` and `crates/fond-store/src/vault/plan/tests.rs` (after T002) (verified 2026-12-24: `a_range_includes_both_ends_and_nothing_outside`, `a_deleted_recipes_entries_are_hidden_and_counted_until_it_is_restored`)

**Checkpoint**: a week can be computed and read

---

## Phase 3: User Story 1 - Plan the week's meals (Priority: P1) 🎯 MVP

**Goal**: See a week, put recipes on its meals, open them, and remove them with Undo

**Independent Test**: on a vault with a few recipes, plan meals on several days, go to another week and back, remove
one and undo; relaunch in airplane mode; the plan is unchanged

### Core and vault (PR 1)

- [x] T008 [US1] Write vault tests: the first add creates the plan and entry in one batch; later adds use the live plan with the smallest ID; several recipes in a meal and the same recipe twice; a hidden recipe or invalid date is refused; remove and restore; deleting a recipe hides and counts its entries and restoring it brings them back; two live plans read as one (FR-001, FR-007, FR-008, FR-013) in `crates/fond-store/src/vault/plan/tests.rs` (verified 2026-12-24: `cargo test -p fond-store vault::` 144 passed)
- [x] T009 [P] [US1] Write fixtures 01, 02, 05, 08, 09, 10, and 11 per [plan-ops-fixtures.md](contracts/plan-ops-fixtures.md) in `crates/fond-store/tests/fixtures/plan-ops/` (verified 2026-12-24: `plan_ops_model` passed)
- [x] T010 [US1] Implement `plan_add`, `plan_remove`, and `plan_restore`, one `ops::Batch` each (data-model.md `meal_plan.name`, `meal_plan.start`, `meal_plan.deleted`, `meal_entry.plan`, `meal_entry.date`, `meal_entry.meal`, `meal_entry.recipe`, `meal_entry.deleted`) in `crates/fond-store/src/vault/plan.rs` (after T008) (verified 2026-12-24: `cargo test -p fond-store vault::` 144 passed)
- [x] T011 [US1] Assert that the ops of add, add twice, and remove with Undo equal fixtures 01, 02, and 05 apart from IDs and clocks (FR-013) in `crates/fond-store/src/vault/plan/tests.rs` (after T009, T010) (verified 2026-12-24: `the_api_writes_the_single_device_fixture_ops`)
- [x] T012 [P] [US1] Test that plans and entries, removed ones included, survive a snapshot restore, and that live ones survive an open export and import with the same identity; an entry of a hidden recipe too (FR-014, SC-007) in `crates/fond-store/src/vault/tests.rs` (verified 2026-12-24: `meal_plans_round_trip_through_snapshots_and_open_exports`)

### FFI and app (PR 2)

- [x] T013 [US1] Expose `plan_week`, `plan_add`, `plan_remove`, and `plan_restore` with their DTOs, following `src/grocery.rs`; test the week's shape, previous and next dates, titles, the hidden count, and invalid dates in `crates/fond-ffi/src/lib.rs`, new `crates/fond-ffi/src/plan.rs`, and new `crates/fond-ffi/tests/plan.rs` (verified 2026-12-31: `cargo test -p fond-ffi --features sqlcipher --test plan` 13 passed, including `the_week_has_seven_days_four_meals_and_its_neighbours`, `a_deleted_recipes_entries_are_counted_until_it_is_restored`, `bad_dates_ids_and_weekdays_are_refused`)
- [x] T014 [US1] Render mockups of the week on iPhone and Mac (this week, empty week, no recipes, hidden entries, today marked, and how Plan, Pantry, and Groceries fit the iPhone toolbar), at least two directions; the maintainer chooses; save the choice to `specs/004-meal-planning/mockups/` and record it in `specs/004-meal-planning/plan.md` Revisions (verified 2026-12-24: the maintainer chose board on Mac and iPad, day view and tab bar on iPhone; mockups/week.png, mockups/week-iphone-states.png; plan Revisions)
- [x] T015 [US1] Render mockups of adding a meal (recipe picker, date and meal) and moving one (menu, optional drag); the maintainer chooses; save to `specs/004-meal-planning/mockups/` and record in `specs/004-meal-planning/plan.md` Revisions (this also decides US3's screens) (verified 2026-12-24: the maintainer chose recipe picker, and the shared week grid for moving and Add to Plan; mockups/add-and-move-iphone.png, mockups/add-and-move-mac.png; plan Revisions)
- [x] T047 [US1] Replace the iPhone's Pantry and Groceries toolbar buttons with a tab bar (Recipes, Pantry, Groceries, and search; Plan joins in T018) that keeps each tab's place; Show List switches to Groceries; check that Return to Cooking, cook mode, relock, sheets, deleted recipes, and Store Mode still work, the existing `Fond` tests pass, and the Mac and iPad are unchanged; update Navigation in `DESIGN.md`, in `apple/FondApp/Sources/LibraryView.swift` (after T014) (verified 2026-12-25: `Fond` scheme on iOS 26.5 Simulator and macOS, 148 tests each, 1 skipped, 0 failed, including 5 in `LibraryNavigationTests`; temporary UI tests on simulators passed for each tab's place, Show List, search and deletion, Return to Cooking with Store Mode, relock through Face ID, rotation on iPhone 17 Pro Max, and an unchanged iPad sidebar; largest text size and dark mode checked in captures; `DESIGN.md` updated)
- [x] T016 [US1] Implement `PlanDay`: Gregorian `YYYY-MM-DD` for a device date and display text for a stored one, never through `Calendar.current` (research R3), and `PlanModel`: shown week, add, remove, Undo, day change, reload, and relock, in new `apple/FondApp/Sources/PlanModel.swift` (verified 2026-12-31: `PlanTests` 10 passed on macOS and iOS Simulator, including the `PlanDay` cases; week navigation waits for the shown week to load, see plan Revisions)
- [x] T017 [US1] Implement the board (Mac and iPad) with its recipe list, the iPhone day view with its week strip, the recipe picker with the library's search and tags, dragging a recipe onto the board, opening a recipe, the hidden count, and Undo with `FloatingNotice`, per `mockups/week.png` and `mockups/add-and-move-*.png`, with VoiceOver labels (each day in the strip reads its date and number of meals), Dynamic Type, and today marked in words (FR-002, FR-004, FR-017) in new `apple/FondApp/Sources/PlanViews.swift` (after T016, T047) (verified 2026-12-31: built on both platforms; `iphone-plan-{light,dark,ax}`, `iphone-plan-picker-light`, and `ipad-plan-{light,dark}` rendered by `DesignSnapshotTests` and checked against `mockups/week.png` and `mockups/add-and-move-*.png`; Add to Groceries waits for T028)
- [x] T018 [US1] Add Plan to the Mac and iPad sidebar and the iPhone tab bar, and own `PlanModel` with reload and relock, in `apple/FondApp/Sources/LibraryView.swift` and `apple/FondApp/Sources/LibraryModel.swift` (verified 2026-12-31: `LibraryNavigationTests` covers Plan when resizing and on Show List; `Fond` scheme 158 tests on macOS and iOS Simulator, 1 skipped, 0 failed)
- [x] T019 [US1] Write app tests: add, two in one meal, other weeks and back, remove and Undo, hidden and restored, relaunch and relock; `PlanDay` across time zones, daylight-saving days, year ends, and the Buddhist and Japanese calendars (SC-006) in new `apple/FondApp/Tests/FondTests/PlanTests.swift` (verified 2026-12-31: `PlanTests` 10 passed on macOS and iOS Simulator; time zones, daylight-saving days, year ends, a leap day, and the Buddhist and Japanese calendars)

**Checkpoint**: the owner can plan a week (MVP)

---

## Phase 4: User Story 2 - Shop for the planned week (Priority: P2)

**Goal**: One pantry-aware review puts the week's ingredients on the grocery list

**Independent Test**: with a known pantry and three planned fixture recipes, the review selects exactly what the pantry
lacks, and confirming adds exactly the selected items, credited to the right recipes

### Core and vault (PR 1)

- [x] T020 [US2] Write vault tests for `plan_add_to_groceries`: items of several recipes in one batch, each with its recipe; `Stale` with nothing written when a recipe changed or was deleted, or an included recipe's entries in the range changed; too large a change is refused whole; an item naming a recipe that isn't included is refused; no plan or pantry op is written, and no other plan action writes a grocery or pantry op (FR-012, FR-013) in `crates/fond-store/src/vault/plan/tests.rs` (verified 2026-12-24: `cargo test -p fond-store vault::` 144 passed)
- [x] T021 [P] [US2] Write fixture 06 per [plan-ops-fixtures.md](contracts/plan-ops-fixtures.md) in `crates/fond-store/tests/fixtures/plan-ops/` (verified 2026-12-24: `plan_ops_model` passed)
- [x] T022 [US2] Let the grocery item writer take a recipe per item, with `grocery_add_from_recipe` calling it for one; `cargo test -p fond-store vault::grocery` passes unchanged (research R9) in `crates/fond-store/src/vault/grocery.rs` (verified 2026-12-24: 15 existing grocery vault tests passed unchanged)
- [x] T023 [US2] Implement `plan_add_to_groceries` with its checks inside the transaction (research R9) in `crates/fond-store/src/vault/plan.rs`, and assert its ops equal fixture 06 in `crates/fond-store/src/vault/plan/tests.rs` (after T020, T021, T022) (verified 2026-12-24: `a_reviewed_week_joins_the_grocery_list_as_one_change`, `a_review_that_no_longer_matches_the_plan_writes_nothing`, `a_bad_or_oversized_review_is_refused_whole`; fixture 06 ops match)

### FFI and app (PR 2)

- [x] T024 [US2] Write FFI tests for `plan_grocery_review`: a one-recipe week equals `grocery_review` at its own and at changed servings; sections and preselection per data-model.md "Preselection"; planned twice counts twice; already on the list starts left out and can be included; lines combine across recipes; unreadable and ingredient-free recipes are reported without failing the rest; line keys stay the same when choices change (FR-009, FR-010, FR-011, SC-005) in `crates/fond-ffi/tests/plan.rs` (verified 2026-12-31: `a_one_recipe_week_reviews_like_the_recipe_itself`, `lines_are_sorted_into_sections_and_only_what_to_buy_starts_selected`, `a_recipe_planned_twice_adds_twice_and_lines_combine_across_recipes`, `a_recipe_already_on_the_list_starts_left_out_and_can_be_included`, `recipes_that_add_nothing_are_reported_without_failing_the_rest`, `only_the_range_is_reviewed_and_line_keys_survive_new_choices`)
- [x] T025 [US2] Share `review()` with the plan and implement `plan_grocery_review` and `plan_add_to_groceries` (research R8, R9; validation per data-model.md "Validation") in `crates/fond-ffi/src/grocery.rs` and `crates/fond-ffi/src/plan.rs` (after T024) (verified 2026-12-31: `review()` shared from `grocery.rs`; `confirming_adds_the_selected_lines_credited_to_their_recipes`, `a_review_that_no_longer_matches_the_plan_adds_nothing`; unreadable recipes are reported as `Unreadable` by the same path)
- [x] T026 [US2] Render mockups of the week's review (recipes with servings and include, the three sections, planned twice, already on your list, pantry has everything, changed while open, too large) on iPhone and Mac; the maintainer chooses; save to `specs/004-meal-planning/mockups/` and record in `specs/004-meal-planning/plan.md` Revisions (verified 2026-12-24: the maintainer chose one combined list; mockups/grocery-review.png, mockups/grocery-review-states.png; plan Revisions)
- [x] T027 [US2] Implement `PlanReviewModel`: loads from the later of today and the week's start, applies include and servings choices, keeps line choices by key across reloads, confirms, reloads on `Stale`, explains `TooLarge`, and holds the session it opened in, in `apple/FondApp/Sources/PlanModel.swift` (verified 2026-12-31: `PlanTests` covers loading from today, choices kept by key across reloads, `Stale` reload, and the session; `TooLarge` sets the alert)
- [x] T028 [US2] Implement the review sheet per the chosen mockup, offered only when the week has meals from today on, with "N items added." and Show List afterward, in `apple/FondApp/Sources/PlanViews.swift` (after T026, T027) (verified 2026-12-31: `iphone-plan-review-light` and `ipad-plan-review-light` rendered and checked against `mockups/grocery-review*.png`; offered only when the week has meals from today on; "N items added." with Show List)
- [x] T029 [US2] Write app tests: past days left out, preselection, leave out and include, changed servings, cancel adds nothing, confirm adds exactly the selection, reload when the plan or a recipe changes, moving or removing a meal afterward leaves the list alone, and no action for a past week in `apple/FondApp/Tests/FondTests/PlanTests.swift` (verified 2026-12-31: `PlanTests` 14 passed on macOS and iOS Simulator, including the 4 shopping tests; `Fond` scheme 162 tests on each, 1 skipped, 0 failed)

**Checkpoint**: plan and shop work together (journey J8)

---

## Phase 5: User Story 3 - Change the plan as the week changes (Priority: P3)

**Goal**: Move a meal in one action, and plan a recipe while reading it

**Independent Test**: move an entry to another day and another meal; add a recipe from its own screen; each shows only
in the new place, after relaunch too

### Core and vault (PR 1)

- [x] T030 [P] [US3] Write fixtures 03, 04, 07, 12, and 13 per [plan-ops-fixtures.md](contracts/plan-ops-fixtures.md) in `crates/fond-store/tests/fixtures/plan-ops/` (verified 2026-12-24: `plan_ops_model` passed)
- [x] T031 [US3] Write vault tests: a move writes both date and meal in one op even when one is the same; the ID is kept; the same slot writes nothing; moving back restores the slot, stored text of an unknown meal included; moving back a removed entry writes nothing; the ops equal fixtures 03 and 04 (FR-006, FR-007) in `crates/fond-store/src/vault/plan/tests.rs` (verified 2026-12-24: `cargo test -p fond-store vault::` 144 passed)
- [x] T032 [US3] Implement `plan_move` and `plan_move_back` (research R6; data-model.md `meal_entry.id`, `meal_entry.date`, `meal_entry.meal`) in `crates/fond-store/src/vault/plan.rs` (after T031) (verified 2026-12-24: `a_move_writes_the_whole_slot_and_keeps_the_entry`; fixtures 03 and 04 ops match)

### FFI and app (PR 2)

- [x] T033 [US3] Expose `plan_move` and `plan_move_back` with tests in `crates/fond-ffi/src/plan.rs` and `crates/fond-ffi/tests/plan.rs` (verified 2026-12-31: `a_move_keeps_the_entry_and_undo_puts_it_back`)
- [x] T034 [US3] Add moving with Undo to `PlanModel` in `apple/FondApp/Sources/PlanModel.swift`, and the shared week grid, opened by menu, keyboard, or VoiceOver action, plus dragging between squares on the board as an extra (FR-006), per `mockups/add-and-move-*.png`, in `apple/FondApp/Sources/PlanViews.swift` (verified 2026-12-31: Move… in the meal's menu and as a VoiceOver action opens `PlanWeekGrid`; meals drag between squares on the board; `iphone-plan-move-light` checked against `mockups/add-and-move-iphone.png`)
- [x] T035 [US3] Add Add to Plan, using the week grid from T034, to the recipe screen, which stays open afterward (FR-005) in `apple/FondApp/Sources/RecipeView.swift` (verified 2026-12-31: Add to Plan beside Edit on the recipe screen opens the grid; the recipe stays open with an Undo notice; `iphone-plan-add-light`)
- [x] T036 [US3] Write app tests: move across days, meals, and weeks, Undo a move, and add from a recipe in `apple/FondApp/Tests/FondTests/PlanTests.swift` (verified 2026-12-31: `testAMoveKeepsTheMealAcrossDaysMealsAndWeeksAndUndoPutsItBack`, `testPlanningFromARecipeCanBeUndone`; `PlanTests` 16 passed; `Fond` scheme 164 tests on macOS and iOS Simulator, 1 skipped, 0 failed)

**Checkpoint**: all three stories work

---

## Phase 6: Polish & Cross-Cutting Concerns

- [x] T037 [P] Describe the typed plan API, the one-calendar rule, and the meal keys, and state that the format is unchanged, in `docs/vault-format-v1.md` (PR 1) (verified 2026-12-24: Meal plans section; Markdown lint clean)
- [x] T038 Run PR 1's checks: `cargo fmt --all --check`, `cargo clippy -- -D warnings`, `cargo test`, the SQLCipher clippy and tests from [quickstart.md](quickstart.md) §2, and Markdown lint; confirm all 13 fixtures pass in `crates/fond-store/tests/plan_ops_model.rs` (PR 1) (verified 2026-12-24: fmt and clippy clean; `cargo test` 982 passed; SQLCipher clippy clean, 534 passed; sync vectors 9 passed; CLI and dormant crates 219 passed; Markdown lint 0 errors; 0 failed)
- [x] T039 [P] Add lifecycle cases: invalidate the handle during a plan action, the review, and Add to Groceries; expect `Closed` or `Cancelled` and no partial batch (FR-020, SC-010) in `crates/fond-ffi/tests/lifecycle.rs` (PR 2) (verified 2026-12-31: `relock_during_plan_actions_leaves_no_partial_change`, `relock_during_a_week_review_ends_cleanly`; `cargo test -p fond-ffi --features sqlcipher --test lifecycle` 18 passed)
- [x] T040 [P] Add relock-during and restore-during cases for Add to Groceries from the plan, with an open review that must not write to the next session (FR-020, SC-010) in `apple/FondApp/Tests/FondTests/VaultControllerTests.swift` (PR 2) (verified 2026-12-31: `testRelockDuringAddToGroceriesFromThePlanWritesNothing`, `testRestoreDuringAddToGroceriesFromThePlanLeavesTheRestoredLibraryUntouched`; `VaultControllerTests` 34 passed on macOS)
- [x] T041 [P] Add planning, moving, and shopping for a marked recipe to the journey (FR-015, SC-008) in `apple/FondApp/Tests/FondTests/PlaintextAtRestTests.swift` (PR 2) (verified 2026-12-31: the journey plans the marked recipe from its screen, moves it, and shops for the week; `PlaintextAtRestTests` passed on macOS)
- [x] T042 [P] Time opening a week, each plan action, and the review and confirmation for 14 recipes, with 1,000 entries, 300 grocery items, and 500 pantry items (SC-004); if a week read misses the budget, stop and propose the index from research R4, in `apple/FondApp/Tests/FondTests/LibraryPerformanceTests.swift` (PR 2) (verified 2026-12-31: warm medians on macOS: week with 1,000 entries 0.4 ms, add, move, and remove 0.5 ms, review and Add to Groceries for 14 recipes 14.6 ms; no index needed (research R4))
- [x] T043 Add a plan fixture, scene, and shots (`iphone-plan-*`, `ipad-plan-*`, `mac-plan-*`) in `apple/FondApp/Sources/DesignCapture.swift`, `apple/FondApp/Tests/FondTests/DesignSnapshotTests.swift`, `apple/FondApp/Tests/FondDesignUITests/DesignCaptureUITests.swift`, and the scene list in `apple/README.md` (PR 2) (verified 2026-12-31: `plan` scene and the iPhone and iPad shots `iphone-plan-*` and `ipad-plan-*` rendered by `DesignSnapshotTests`; the Mac shots `mac-plan-light` and `mac-plan-dark` are in `DesignCaptureUITests` but weren't run (Automation Mode needs a password), so the Mac board was checked with a temporary offscreen render, since removed; scene list in `apple/README.md`)
- [x] T044 Run impeccable's finish review of the plan screens against the chosen mockups with the captures from T043; apply its fixes in `apple/FondApp/Sources/PlanViews.swift`; add a Plan section to `DESIGN.md` (PR 2, after T043) (verified 2026-12-31: an independent review against the mockups found 6 should-fix and 6 nice-to-have items; the fixes are applied and listed in plan Revisions, with the two left for later; Plan section added to `DESIGN.md`; re-rendered and checked)
- [x] T045 Run PR 2's checks: T038's commands, `apple/build-xcframework.sh`, and the `Fond` scheme tests on macOS and an iOS Simulator no other project is using (quickstart.md §3; FR-018), and record the totals in `specs/004-meal-planning/plan.md` (PR 2) (verified 2026-12-31: fmt and clippy clean; `cargo test` 991 passed; SQLCipher clippy clean, 1,046 passed; sync vectors 9 passed; Markdown lint 152 files, 0 errors; `apple/build-xcframework.sh` (arm64) built; `Fond` scheme 166 tests on macOS and on the iOS 26 Simulator, 1 skipped, 0 failed; totals in plan Verification)
- [ ] T046 Prepare the owner walk-through from [quickstart.md](quickstart.md) §4 (steps 1–15, per device, plan rows; covers FR-016, FR-017, SC-001, SC-002, SC-003) in new `specs/004-meal-planning/checklists/owner-walkthrough.md`, then record the owner's results on both devices; record blocked steps as blocked (PR 2) (checklist prepared 2026-12-31; device results pending)

---

## Dependencies & Execution Order

```text
Setup (T001-T002) → Foundational (T003-T007) → US1 core (T008-T012) ─┬→ US2 core (T020-T023) ─┐
                                                                     └→ US3 core (T030-T032) ─┴→ T037, T038 → PR 1
PR 1 → US1 app (T013-T019) → US2 app (T024-T029) → US3 app (T033-T036) → T039-T046 → PR 2
```

- **US1** needs only the foundation.
- **US2** needs US1's `plan_add` to have entries to shop for; it doesn't need US3.
- **US3** needs US1's entries; it doesn't need US2.
- **T006** passes only when all 13 fixtures exist (T009, T021, T030). Each story can check its own by name before then.
- **Maintainer choices**: T014, T015, and T026 were made on 2026-12-24, before implementation.
- **T047** (tab bar) comes before the plan screens, and can be its own small PR, since it changes Pantry and Groceries.
- Tasks that share a file run in order: `vault/plan.rs`, `vault/plan/tests.rs`, `fond-ffi/src/plan.rs`,
  `PlanModel.swift`, `PlanViews.swift`, and `PlanTests.swift`.

## Parallel Opportunities

```text
Foundation:   T003 (core tests) | T005 (reference model) | T007 (range read)
US1 core:     T008 (vault tests) | T009 (fixtures) | T012 (snapshot and export)
US2:          T021 (fixture 06) | T022 (grocery writer)
US3:          T030 (fixtures) alongside any US2 task
App:          T047 (tab bar) can be built while PR 1 is in review
Polish:       T039 | T040 | T041 | T042
```

## Implementation Strategy

1. **PR 1** delivers the core and vault for all three stories, with the sync gate. Nothing is visible in the app.
2. **Mockups** (T014, T015, T026) are chosen. The iPhone tab bar (T047) can be built while PR 1 is in review.
3. **MVP**: US1's app tasks make planning useful on their own. Stop there and check it before adding shopping.
4. **PR 2** adds US2, then US3, then polish. If it grows too large to review, US3's app tasks (T033–T036) can move to
   their own PR without affecting US1 or US2.
5. The owner walk-through (T046) follows a merged build and can stay open after PR 2 merges.

## Completion rules

- Tick a task only after its check passes, and note the evidence on the task line.
- If the implementation contradicts the plan, stop and propose a revision for the plan's "Revisions" section instead of
  changing the design silently.
- Follow the repository's Git policy: agents leave every change uncommitted.

## Phase 7: Verification and documentation

- [x] TV01 Fill the Verification table with each command, result, and evidence in `specs/004-meal-planning/plan.md` (verified 2026-12-31: every automated row filled; owner-device rows stay Pending until T046)
- [x] TV02 Update directly related documentation and the changelog's Unreleased section (Added: meal planning) in `CHANGELOG.md` (verified 2026-12-31: `CHANGELOG.md` (Added: meal planning), `DESIGN.md` (Plan), `apple/README.md` (design captures))
- [ ] TV03 Update the release contract or issue checklists only as far as the evidence supports, and only with maintainer authorization (`docs/release-alpha.md`; the boxes on #191, and the first box on #190, which waited for the meal plan)
