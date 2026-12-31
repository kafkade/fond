# Implementation Plan: Meal planning

**Branch**: to be created by the maintainer (spec directory `specs/004-meal-planning`) | **Date**: 2026-12-24 | **Spec**: [spec.md](spec.md)

**Input**: Feature specification from `specs/004-meal-planning/spec.md` (Accepted 2026-12-24; D1–D4: A)

**Status**: Accepted

## Summary

Bring meal planning (R-13, journey J8) to the iPhone + Mac app: one ongoing calendar shown a week at a time, with
recipes on Breakfast, Lunch, Dinner, and Snack, moving and Undo, and one pantry-aware review that puts the week's
ingredients on the grocery list. The stored data, op shapes, snapshot columns, and export overlay already exist at
v1, so nothing persisted changes. The work is: week and meal rules in `fond-core`; a typed vault module that makes
every plan action one transaction; FFI methods, including a week review built on the single-recipe review; SwiftUI
screens chosen from rendered mockups; and the M1.5 sync gate as op-model fixtures. It also completes the "or the
meal plan" part of R-12. Design details and alternatives are in [research.md](research.md).

## Technical Context

**Language/Version**: Rust 2024 edition (stable, as CI's `dtolnay/rust-toolchain@stable`); Swift / SwiftUI with Xcode 26

**Primary Dependencies**: existing only: `chrono`, `rusqlite` with SQLCipher, `uniffi`, `fond-domain`, `fond-core` (scaling, pantry coverage, grocery lines); no new crates

**Storage**: the app's SQLCipher vault, tables `meal_plans` and `meal_entries` from `V001__vault_format_v1.sql`; no migration

**Testing**: `cargo test` (unit tests in modules, integration tests in `crates/*/tests`), XCTest app tests in `apple/FondApp/Tests/FondTests`

**Target Platform**: iOS 26 and macOS 26, one multiplatform SwiftUI target (`com.kafkade.fond`)

**Project Type**: mobile and desktop app over a Rust core (Cargo workspace + XcodeGen project)

**Performance Goals**: opening a week, each plan action, and the review and confirmation for 14 recipes < 100 ms with 1,000 entries, 300 grocery items, and 500 pantry items on the N-09 baseline library (SC-004)

**Constraints**: offline, no account (N-03); no plaintext outside the vault (N-02); FFI safety (N-08); no format or protocol change; one change ≤ 512 KiB (ADR-025 §6.1)

**Scale/Scope**: ≤ ~14 recipes a week, ≤ ~1,000 entries, ≤ ~3,000 recipes; 1 core module, 1 vault module, 1 FFI file, 2 new Swift files, 2 touched screens, 13 fixtures

No unknowns remain; research R1–R11 resolves each design question.

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

| Gate (constitution / `AGENTS.md`) | Pre-design | Post-design | How the design meets it |
| --- | --- | --- | --- |
| I. `AGENTS.md` governs | Pass | Pass | No conflict between the Spec Kit templates and `AGENTS.md` found |
| II. Product truth and scope | Pass | Pass | Traces to R-13 and the rest of R-12 (M1.5), R-14, R-15, R-16/R-17 (M2); reads R-11; multi-recipe coordination stays excluded |
| III. Approval gates | Pass | Pass | Spec and plan accepted and implementation authorized 2026-12-24 |
| IV. Evidence over claims | Pass | Pass | Every FR and SC has a command or procedure below; device steps are marked manual |
| V. Git and tracker boundaries | Pass | Pass | The maintainer creates the branch; no commit, PR, or issue change by agents |
| VI. Specs are not releases | Pass | Pass | Changelog entry under `Unreleased` at implementation; no version bump |
| Local-first, data ownership, no telemetry | Pass | Pass | No network and no system calendar access; export unchanged |
| Security and privacy by default | Pass | Pass | No new keys; nothing outside SQLCipher; errors name rules, not content; plaintext scan extended |
| Family-shared schema | Pass | Pass | Plans and entries are household-scoped (existing schema) |
| Cooklang-native | Pass | Pass | The review only reads parsed text; never writes recipes |
| iPhone + Mac first; logic in Rust (N-05) | Pass | Pass | Weeks, meals, order, and the review in Rust; Swift converts today's date and holds UI |
| Vault mutation rule (one `ops::Batch` per change) | Pass | Pass | Every action is one batch (data-model action table) |
| Persisted formats and protocol unchanged | Pass | Pass | No migration, field, or version change (research R2, R4) |
| CI required context `CI` unchanged | Pass | Pass | No workflow change; new tests run in existing jobs |

No violations.

## Project Structure

### Documentation (this feature)

```text
specs/004-meal-planning/
├── spec.md
├── plan.md              # this file
├── research.md          # Phase 0
├── data-model.md        # Phase 1
├── quickstart.md        # Phase 1
├── contracts/
│   ├── vault-and-ffi.md
│   └── plan-ops-fixtures.md
├── checklists/requirements.md
└── tasks.md             # /speckit-tasks (not created here)
```

### Source Code (repository root)

```text
crates/fond-core/src/
├── lib.rs                       # pub mod plan
└── plan.rs                      # NEW: Meal, week_of, by_day, unit tests
crates/fond-store/src/vault/
├── mod.rs                       # mod plan; re-exports
├── plan.rs                      # NEW: typed plan API, one Batch per action
├── plan/tests.rs                # NEW: behavior and op-shape tests
└── grocery.rs                   # the item writer takes a recipe per item; behavior unchanged
crates/fond-store/tests/
├── common/ops_model.rs          # accepts recipe rev/del ops, which write no field
├── plan_ops_model.rs            # NEW: fixtures 01-13, permutations and duplicates
└── fixtures/plan-ops/*.json     # NEW
crates/fond-ffi/src/
├── lib.rs                       # mod plan
├── plan.rs                      # NEW: FondVault plan methods, the week review, DTOs
└── grocery.rs                   # review() shared with plan.rs; behavior unchanged
crates/fond-ffi/tests/
├── plan.rs                      # NEW (SQLCipher-gated)
└── lifecycle.rs                 # plan cases added
apple/FondApp/Sources/
├── PlanModel.swift              # NEW: PlanModel, PlanReviewModel, PlanDay
├── PlanViews.swift              # NEW: board, day view, picker, week grid, review sheet
├── LibraryView.swift            # Plan destination; the iPhone tab bar
├── LibraryModel.swift           # owns PlanModel; reload and relock
├── RecipeView.swift             # Add to Plan
└── DesignCapture.swift          # plan fixture and scene
apple/FondApp/Tests/FondTests/
├── PlanTests.swift              # NEW
└── PlaintextAtRestTests.swift, LibraryPerformanceTests.swift, VaultControllerTests.swift, DesignSnapshotTests.swift  # plan cases added
docs/vault-format-v1.md          # note the typed plan API (format unchanged)
DESIGN.md                        # Plan section after the finish review
CHANGELOG.md                     # Unreleased: Added meal planning
```

**Structure Decision**: the existing workspace layout. The CLI's `crates/fond-store/src/meal_plan.rs` is not
touched.

**Delivery**: two PRs, as for grocery lists. PR 1: core, vault, fixtures, docs. PR 2: FFI, app screens, app tests,
changelog. Screens start only after the maintainer picks from rendered mockups (research R11).

## Complexity Tracking

None.

## Architecture decisions

- No new ADR. [ADR-025](../../docs/adr/025-sync-protocol-v1.md) is used as written, and
  [ADR-009](../../docs/adr/009-pantry-model.md) governs the pantry-aware review.
- **Confirmed by the maintainer with this plan (2026-12-24)**, because each is a behavior the spec left open:
  1. The grocery review can't be split. A week too large for one change (about 1,200 items) is refused with
     advice to leave recipes out (research R9).
  2. If the plan or a recipe changes while the review is open, confirming reloads it instead of adding
     (research R9).
  3. Servings changed in the review use plain scaling, not smart scaling (research R8).

## Data, security, and recovery design *(mandatory)*

- **Migrations and compatibility**: none. Existing rows are read as they are: other plans join the one calendar,
  and unknown meal text is shown and kept. Older builds read everything this feature writes.
- **Failure and interruption handling**: each action is one `ops::Batch` (rows, op drafts, outbox, HLC) that commits
  or rolls back whole. Relock and replacement invalidate the handle and abandon queued work (N-08), so a call
  either finished first or fails with `Closed` or `Cancelled`. Add to Groceries re-checks entries and revisions in
  its transaction and returns `Stale` without writing. The review, its choices, and Undo are in memory only and
  are dropped on relock.
- **Security boundaries**: no new keys or secrets. Titles and dates cross the FFI only as fields for the app's own
  UI. They never reach logs, notifications, widgets, the system calendar, or the network except inside sync
  envelopes. Errors carry field and rule names only. The review runs under the existing panic guard.
- **Unchanged guarantees**: recipe text and revisions, the pantry, the single-recipe review and the grocery list's
  behavior, snapshot and export bytes for existing data, sync envelopes and enrollment, the pantry and grocery
  fixtures' results, the CLI home, and the required `CI` check.

## Verification *(mandatory)*

| Criterion | Command or procedure | Result | Evidence |
| --- | --- | --- | --- |
| FR-001 | `cargo test -p fond-store vault::plan` (add, several per meal, same recipe twice, hidden recipe refused) | Pass | `the_first_add_creates_the_plan_and_later_adds_reuse_it`, `an_unknown_recipe_or_a_date_with_no_stored_form_is_refused`; `testAddingPutsRecipesOnTheirDayAndMealAndTwoCanShareAMeal` (2026-12-31) |
| FR-002 | `cargo test -p fond-core plan` (weeks, meal order); `PlanTests` (previous, next, this week, today) | Pass | `fond_core::plan` tests; `testThePlanOpensOnTodayInAWeekFromTheRegionsFirstDay`, `testOtherWeeksKeepTheWeekdayAndTodayComesBack` (2026-12-31) |
| FR-003 | `cargo test -p fond-core plan` (shuffled input gives one order) | Pass (core) | `days_group_meals_in_order_whatever_order_entries_arrive_in` (2026-12-24) |
| FR-004 | `PlanTests` (search and tag in the picker; open from the plan); quickstart step 2 | Pass (automated) | picker uses the library's `search` and `listRecipes(tag:)`; `iphone-plan-picker-light`; open from the plan and owner step pending (2026-12-31) |
| FR-005 | `PlanTests` (add from a recipe); quickstart step 6 | Pass (automated) | `testPlanningFromARecipeCanBeUndone`; owner-device step pending (2026-12-31) |
| FR-006 | `vault::plan` (both fields written, identity kept); fixtures 03, 07, 12; quickstart step 4 without dragging | Pass (automated) | `a_move_writes_the_whole_slot_and_keeps_the_entry`; fixtures 03, 07, 12; `a_move_keeps_the_entry_and_undo_puts_it_back`; `testAMoveKeepsTheMealAcrossDaysMealsAndWeeksAndUndoPutsItBack`; owner-device step pending (2026-12-31) |
| FR-007 | `vault::plan` (remove, restore, move back); `PlanTests` Undo; fixtures 04, 05 | Pass | `removed_entries_come_back_exactly_and_the_recipe_is_untouched`; fixtures 04, 05; `testRemovingCanBeUndone`, move Undo test (2026-12-31) |
| FR-008 | `vault::plan` (delete and restore a planned recipe); `PlanTests` hidden count | Pass | `a_deleted_recipes_entries_are_hidden_and_counted_until_it_is_restored`; `testADeletedRecipesMealsAreHiddenUntilItIsRestored` (2026-12-31) |
| FR-009 | `cargo test -p fond-ffi --features sqlcipher --test plan` (sections, preselection, range); `PlanTests` confirm and cancel | Pass | `lines_are_sorted_into_sections_and_only_what_to_buy_starts_selected`, `only_the_range_is_reviewed_and_line_keys_survive_new_choices`, `confirming_adds_the_selected_lines_credited_to_their_recipes`; `testTheReviewStartsTodaySelectsWhatThePantryLacksAndCancelAddsNothing`, `testLeavingOutIncludingAndServingsChangeTheLinesAndConfirmAddsTheSelection` (2026-12-31) |
| FR-010 | `--test plan` (planned twice; already on the list; include and leave out) | Pass | `a_recipe_planned_twice_adds_twice_and_lines_combine_across_recipes`, `a_recipe_already_on_the_list_starts_left_out_and_can_be_included` (2026-12-31) |
| FR-011 | `--test plan`: a one-recipe week equals `grocery_review`, at its own and at changed servings | Pass | `a_one_recipe_week_reviews_like_the_recipe_itself` (2026-12-31) |
| FR-012 | `--test plan` and `vault::plan` (items record recipes; plan changes write no grocery op, grocery changes no plan op, neither a pantry op) | Pass | `plan_actions_write_only_the_plan`, `a_reviewed_week_joins_the_grocery_list_as_one_change`, `confirming_adds_the_selected_lines_credited_to_their_recipes`; `testAChangedPlanReloadsTheReviewAndLaterPlanChangesLeaveTheList` (2026-12-31) |
| FR-013 | Shape tests: one outbox entry per action with the fixture's ops (`vault::plan`, fixtures 01–06) | Pass | `the_api_writes_the_single_device_fixture_ops` (fixtures 01–06) (2026-12-24) |
| FR-014 | `cargo test -p fond-store vault::` export and snapshot tests with removed entries | Pass | `meal_plans_round_trip_through_snapshots_and_open_exports` (2026-12-24) |
| FR-015 | `PlaintextAtRestTests` plan markers; review of error messages | Pass | `PlaintextAtRestTests` plans, moves, and shops for a marked recipe; errors name rules only (2026-12-31) |
| FR-016 | Quickstart step 10 (airplane mode, no Apple Account) | Pending | checklists/owner-walkthrough.md step 10 |
| FR-017 | VoiceOver and Dynamic Type pass (quickstart step 15, both devices) | Pending | labels, actions, and accessibility sizes built and checked in captures (`iphone-plan-ax`); owner-device check in checklists/owner-walkthrough.md |
| FR-018 | `Fond` scheme tests on macOS and iOS Simulator (CI `apple` job) | Pass (local) | 166 passed on macOS and on the iOS 26 Simulator, 1 skipped, 0 failed; CI runs on the pull request (2026-12-31) |
| FR-019 | `cargo test -p fond-store --test plan_ops_model` (fixtures 01–13) | Pass | 13 fixtures passed (2026-12-24) |
| FR-020 | `cargo test -p fond-ffi --features sqlcipher --test lifecycle` plan cases; `VaultControllerTests` | Pass | `relock_during_plan_actions_leaves_no_partial_change`, `relock_during_a_week_review_ends_cleanly`; `testRelockDuringAddToGroceriesFromThePlanWritesNothing`, `testRestoreDuringAddToGroceriesFromThePlanLeavesTheRestoredLibraryUntouched` (2026-12-31) |
| SC-001 | Quickstart step 1, timed by hand | Pending | |
| SC-002 | Quickstart step 4, counting actions | Pending | |
| SC-003 | Quickstart step 7, counting actions | Pending | |
| SC-004 | `LibraryPerformanceTests` plan cases (Simulator, macOS); quickstart step 14 on owner devices | Pass (Simulator, macOS) | warm medians, macOS / iOS Simulator: week with 1,000 entries 0.4 / 0.4 ms, add, move, and remove 0.5 / 1.1 ms, review and add for 14 recipes 14.6 / 17.3 ms; owner devices pending (2026-12-31) |
| SC-005 | `--test plan` fixture weeks; `PlanTests` on both platforms | Pass | `--test plan` review cases; `PlanTests` shopping tests on macOS and iOS Simulator (2026-12-31) |
| SC-006 | `cargo test -p fond-core plan` (year ends, leap day, every first weekday); `PlanTests` for `PlanDay` across time zones, daylight-saving days, and non-Gregorian calendars; quickstart step 11 | Pass (automated) | `fond_core::plan`; `testTodayIsTheDayInTheDevicesTimeZone`, `testAStoredDayIsTheSameDayOnDaylightSavingDaysAndYearEnds`, `testOtherCalendarsStillStoreGregorianDates`; owner-device step pending (2026-12-31) |
| SC-007 | Snapshot and open-export round-trip tests with plan rows; quickstart step 13 | Pass (automated) | round-trip test above; owner-device step pending (2026-12-24) |
| SC-008 | `PlaintextAtRestTests` with planned-recipe markers | Pass | as FR-015 (2026-12-31) |
| SC-009 | `cargo test -p fond-store --test plan_ops_model` (all permutations and duplicates) | Pass | every permutation and duplicate delivery, up to 120 orders per fixture (2026-12-24) |
| SC-010 | `--test lifecycle` and `VaultControllerTests` plan cases | Pass | as FR-020 (2026-12-31) |

## Revisions

- 2026-12-24 (T014, maintainer's choice, combining two mockups): on Mac and iPad, Plan is a **board**: seven day columns by
  four meal rows, beside a searchable recipe list to drag from. On iPhone it shows **one day at a time**: a week
  strip with up to three dots per day, then the selected day's meals, with a large photo where the recipe has one.
  Plan opens on today; arrows or a swipe change the week, and Today returns. This changes how FR-002 reads on iPhone,
  and the spec says so. Mockups: [week](mockups/week.png), [iPhone states](mockups/week-iphone-states.png).
- 2026-12-24 (T014, maintainer's choice; **adds scope**): iPhone gets a **tab bar** with Recipes, Plan, Pantry, and Groceries,
  plus search. Pantry and Groceries leave the recipe list's toolbar, which already had five buttons. Each tab keeps
  its place. Show List switches to the Groceries tab instead of opening a sheet. Settings, the tag filter, New Recipe,
  and import stay on Recipes. Mac and iPad keep the sidebar, which gains Plan. The work is T047, before the week's
  screens.
- 2026-12-24 (T015, maintainer's choice): + beside a meal opens a **recipe picker** with that day and meal set and
  changeable, search, and tags; one tap adds. Moving, and Add to Plan on a recipe, use one shared **week grid** of
  days by meals that shows what's planned; one tap on a square moves or adds, with Undo. On Mac, + opens the picker as
  a popover, and dragging works for adding and moving. Mockups: [iPhone](mockups/add-and-move-iphone.png),
  [Mac](mockups/add-and-move-mac.png).
- 2026-12-24 (T026, maintainer's choice): the review opens on **one combined list** (To Buy, In Your Pantry, Optional). A
  row above it counts the recipes and opens them, to leave one out or change servings. On Mac both show side by side.
  Mockups: [review](mockups/grocery-review.png), [states](mockups/grocery-review-states.png).
- 2026-12-25 (T047, found while building the tab bar; **for the maintainer's review**): four details the mockups don't
  show. Return to Cooking moves into the tab bar's own slot, because above the tabs it covered Store Mode's Clear and
  the search field. The tab's name, and nothing else, is kept in the scene's saved state, because fond relocks each
  time it leaves the screen and would otherwise always return to Recipes. Search still narrows to the tag chosen on
  Recipes, and its first row says so and offers Search All Recipes. Pantry's own search field sits under its title.

- 2026-12-31 (T016–T019, found while building; **for the maintainer's review**): the week buttons and the swipe wait
  until the shown week has loaded, so a quick second tap can't step from the week before. On iPhone the week strip's
  text stops growing at the xxLarge size, because seven days in a row can't take accessibility sizes (VoiceOver reads
  each day in full), and at accessibility sizes "Nothing planned" moves under the meal's name. On the board the days
  share the width, at least 96 pt each; narrower, the board scrolls sideways and opens on today's column (iPad in
  portrait with the sidebar showing).
- 2026-12-31 (T027–T029): the review counts as out of date only when an included recipe, or its meals in the
  range, changed (research R9); planning a different recipe while it's open doesn't, since what was reviewed is still
  right. The review's title shows both years when the week crosses New Year.

- 2026-12-31 (T044 finish review; **for the maintainer's review**): the picker's Return key adds only when the search
  shows exactly one recipe, and the picker offers Undo like the week grid. On the board, + shows only in empty squares
  from today on (on the Mac, on hover elsewhere; on iPad, also in filled squares), the toolbar's Add to Groceries keeps
  its title, today's tint fills its whole column, and the board no longer jumps to today, so the meal names stay in
  view; it scrolls sideways a whole day at a time. The review's recipes row is a filled bar with the recipes' tiles,
  as drawn. The week grid's labels and squares grow with the text size, past days' labels are secondary, and photos
  no longer overlap. Left for later: pinning the board's day header and meal names while scrolling, and smaller
  inline rows for second entries on the board.

## Approval

| Date | Gate | Decision |
| --- | --- | --- |
| 2026-12-24 | Plan | Accepted by the maintainer ("accept plan"), including the three behaviors under Architecture decisions |
| 2026-12-24 | Mockups and the tab bar revision | Chosen by the maintainer (week: A on Mac, C on iPhone; tab bar; recipe picker; week grid; one list) |
| 2026-12-24 | Implementation | Authorized by the maintainer (ran `/speckit-implement`) |
