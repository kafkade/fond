---

description: "Tasks for 001-pantry"
---

# Tasks: Pantry (presence-first, confirmed deduction)

**Input**: Design documents from `specs/001-pantry/`

**Prerequisites**: [plan.md](plan.md) (Accepted 2026-12-14), [spec.md](spec.md) (Accepted 2026-12-14), [research.md](research.md), [data-model.md](data-model.md), [contracts/](contracts/), [quickstart.md](quickstart.md)

**Tests**: Included. The plan's Verification table names a test for every FR and SC, and the spec requires
executable op-model fixtures (FR-016).

**Organization**: Tasks are grouped by user story so each story can be implemented and tested on its own.

**Authorization**: The plan is accepted; implementation is not yet authorized. Start only when the maintainer
says so (see `AGENTS.md`, "Spec-Driven Workflow").

## Format: `[ID] [P?] [Story] Description`

- **[P]**: Can run in parallel (different files, no dependencies)
- **[Story]**: Which user story this task belongs to (US1, US2, US3)
- Paths are repository-relative. "Fixture NN" refers to the table in
  [contracts/pantry-ops-fixtures.md](contracts/pantry-ops-fixtures.md).

## Phase 1: Setup (Shared Infrastructure)

**Purpose**: Module scaffolding and the protocol clarification the fixtures depend on

- [x] T001 Add `pub mod pantry;` with an empty module and doc comment (R-11, ADR-009, research R3) in `crates/fond-core/src/lib.rs` and `crates/fond-core/src/pantry.rs` (verified: `cargo test -p fond-core pantry` 7 passed)
- [x] T002 [P] Add `mod pantry;` and re-export point for the typed API (research R1) in `crates/fond-store/src/vault/mod.rs` and new `crates/fond-store/src/vault/pantry.rs` (verified: `cargo test -p fond-store --lib vault::pantry` 21 passed)
- [x] T003 [P] Add `mod pantry;` for the FFI pantry methods (contract: [vault-and-ffi.md](contracts/vault-and-ffi.md)) in `crates/fond-ffi/src/lib.rs` and new `crates/fond-ffi/src/pantry.rs` (verified: `cargo test -p fond-ffi --features sqlcipher --test pantry` 4 passed)
- [x] T004 [P] Amend ADR-025 §6.6 with the PD-1 tie-break: concurrent maximal writes with equal HLC `(w, c)` are ordered by op `id` as lowercase text, higher wins (plan "Architecture decisions") in `docs/adr/025-sync-protocol-v1.md`. The sync vectors cover no merge, so `test-vectors/sync-v1/` needs no change; confirm with `cargo test -p fond-store --test sync_v1_vectors` (`AGENTS.md`, Reference Documents) (verified: `cargo test -p fond-store --test sync_v1_vectors` 9 passed; matches the code's existing `(w, c, id)` order in `vault/recipe.rs` and `vault/sync.rs`)

---

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: Shared vault reads and the fixture harness every story's sync checks use

**⚠️ CRITICAL**: No user story work can begin until this phase is complete

- [x] T005 Implement `PantryRow` and `Vault::pantry_items(include_deleted)` (sorted by `normalized_name`; fields per [data-model.md](data-model.md) Pantry item.id, .name, .present, .qty, .unit, .par, .expiry, .deleted) in `crates/fond-store/src/vault/pantry.rs` (verified: used by every `vault::pantry` test, 21 passed)
- [x] T006 Implement `Vault::pantry_present_names()` returning `(id, name)` of live in-stock items (data-model.md Pantry item.present, Pantry item.deleted) in `crates/fond-store/src/vault/pantry.rs` (verified: `vault::pantry::tests::present_names_are_live_and_in_stock` passed)
- [x] T007 [P] Write the fixture loader and the reference §6.6 field model: happened-before from §6.1 (`seq`, `index`, `frontier`), maximal writes per `(eid, field)`, winner by HLC then op `id` (PD-1), conflict rows; delivery over every causally-closed permutation plus each permutation with one duplicate batch (research R6; [pantry-ops-fixtures.md](contracts/pantry-ops-fixtures.md) "Evaluation") in `crates/fond-store/tests/pantry_ops_model.rs` (verified: `cargo test -p fond-store --test pantry_ops_model` 3 passed)
- [x] T008 Add model self-tests with two non-pantry toy fixtures (one sequential, one concurrent) proving the permutation runner and conflict rows work before pantry fixtures exist in `crates/fond-store/tests/pantry_ops_model.rs` (verified: toy-model tests in `pantry_ops_model` passed)

**Checkpoint**: Foundation ready; user stories can begin

---

## Phase 3: User Story 1 - Keep a pantry of what's in the kitchen (Priority: P1) 🎯 MVP

**Goal**: Add, edit, stock, delete, restore, re-add, and rename pantry items on iPhone and Mac, each as one
vault change with its sync ops, offline.

**Independent Test**: On a fresh vault, add, mark out, mark in, edit, delete, restore, re-add, and rename
items; relaunch offline and relock; the list is unchanged (quickstart §4 steps 1–4 and 7).

### Tests for User Story 1

- [x] T009 [P] [US1] Write vault tests named in the plan's Verification table (FR-001–FR-005, FR-009, FR-010): add creates in stock with `scope = household` and no `owner` (data-model.md Pantry item.scope, Pantry item.owner); an empty or whitespace-only name is refused and writes nothing; a 1,000-character name and non-Latin names (for example "Ψωμί", "味噌") are stored and listed unchanged; names equal after `normalized_name` are one item; stock changes keep details; set/change/clear details and invalid expiry refused (data-model.md Pantry item.expiry); re-add revives in one batch with details cleared while restore keeps them; cooking, logging, and importing never touch pantry rows; each action leaves exactly one outbox entry in `crates/fond-store/src/vault/pantry.rs` (`#[cfg(test)] mod tests`) (verified: `cargo test -p fond-store --lib vault::pantry` 21 passed; tests live in `crates/fond-store/src/vault/pantry/tests.rs`, the `pantry` module's test file)
- [x] T010 [US1] Write rename tests for D3-A: new name; onto a deleted name (source out of stock, destination with extra details, cleared per data-model.md state table); onto a live name refused with both untouched in `crates/fond-store/src/vault/pantry.rs` (verified: three `rename_*` tests passed)
- [x] T011 [P] [US1] Write single-device fixtures 01–09 (create, edit, stock, clear, delete, restore, re-add, rename, rename onto deleted) in `crates/fond-store/tests/fixtures/pantry-ops/01-create.json` … `09-rename-onto-deleted.json` (verified: fixtures 01–09 pass every delivery order (`pantry_ops_model`))
- [x] T012 [P] [US1] Write two-device fixtures 10–15 (concurrent same-name adds, conflicting stock, edit vs delete then restore, re-add vs edit, stock change that saw the other, equal HLC per PD-1) in `crates/fond-store/tests/fixtures/pantry-ops/10-*.json` … `15-*.json` (verified: fixtures 10–15 pass every delivery order; fixture 15 initially had a wrong hand-written expectation, which the model caught and which was corrected)
- [x] T013 [US1] Add shape tests asserting the typed API's outbox ops equal fixtures 01–09 apart from `id` and `hlc` in `crates/fond-store/src/vault/pantry.rs` (verified: `vault::pantry::tests::the_api_writes_the_single_device_fixture_ops` passed)

### Implementation for User Story 1

- [x] T014 [US1] Implement `pantry_add` with outcomes `Created | Restocked | Revived` per the data-model.md state table (data-model.md Pantry item.scope and Pantry item.owner fixed by the household kind; Pantry item.name non-empty after trimming; Pantry item.deleted revive unsets set details) as one `Batch` using `entity::validate` and `entity::write_put` in `crates/fond-store/src/vault/pantry.rs` (verified: add tests passed)
- [x] T015 [US1] Implement `pantry_edit` with `Keep | Set | Clear` per field (data-model.md Pantry item.name same-normalized-form only, Pantry item.qty, .unit, .par, .expiry; empty input means unset) and `pantry_set_present` in `crates/fond-store/src/vault/pantry.rs` (verified: edit and stock tests passed)
- [x] T016 [US1] Implement `pantry_delete` and `pantry_restore` (data-model.md Pantry item.deleted) in `crates/fond-store/src/vault/pantry.rs` (verified: `readd_revives_in_one_batch_and_restore_keeps_details` passed)
- [x] T017 [US1] Implement `pantry_rename` returning `Renamed | TargetExists`, tombstone plus create or revive in one `Batch` (data-model.md state table, D3-A) in `crates/fond-store/src/vault/pantry.rs` (verified: rename tests passed)
- [x] T018 [US1] Run the pantry fixtures through the reference model and make T007–T013 pass: `cargo test -p fond-store vault::pantry` and `cargo test -p fond-store --test pantry_ops_model` (verified: `vault::pantry` 21 passed, `pantry_ops_model` 3 passed (fixture 09 alone: 40,320 delivery orders))
- [x] T019 [US1] Add snapshot and open-export round-trip assertions for live and deleted pantry items written through the typed API (FR-011, SC-005) in `crates/fond-store/src/vault/tests.rs` (verified: `vault::tests::pantry_items_round_trip_through_snapshots_and_open_exports` passed)
- [x] T020 [P] [US1] Expose `pantry_items`, `pantry_add`, `pantry_edit`, `pantry_set_present`, `pantry_delete`, `pantry_restore`, `pantry_rename` with DTOs following `journal.rs` (contract: vault-and-ffi.md) and FFI unit tests in `crates/fond-ffi/src/pantry.rs` (verified: `cargo test -p fond-ffi --features sqlcipher --test pantry` 4 passed; FFI tests are in `crates/fond-ffi/tests/pantry.rs` because a vault opens only with SQLCipher)
- [x] T021 [P] [US1] Add lifecycle tests: invalidate the handle during a pantry write; expect `Closed` or `Cancelled` and no partial batch. For migration, assert that opening a vault that needs migration finishes migrating before the handle accepts any job (migrations run in `Vault::open_keyed`, `crates/fond-store/src/vault/mod.rs`, inside `DbHandle::open`, `crates/fond-ffi/src/vault.rs`), so no pantry call can overlap a migration (FR-017, SC-008) in `crates/fond-ffi/tests/lifecycle.rs` (verified: `cargo test -p fond-ffi --features sqlcipher --test lifecycle` 14 passed; the migration-ordering case asserts first-call behavior and cites the code path)
- [x] T022 [US1] Render mockups of the Pantry list, item editor, and Recently Deleted section on iPhone and Mac (research R8) with `DesignSnapshotTests.swift`, show them to the maintainer, and STOP until a layout is chosen; record the choice in the plan's Revisions in `specs/001-pantry/plan.md` (verified: three HTML mockups rendered at Mac and iPhone sizes on the impeccable decision page; maintainer chose B "Need first" on 2026-12-14; recorded in plan Revisions)
- [x] T023 [US1] Implement `PantryModel` (list, add, edit, stock, delete, restore, rename; refresh after each change and on library changes; drop state on relock) in `apple/FondApp/Sources/PantryModel.swift` (verified: `PantryTests` 5 passed on macOS and on the iOS Simulator)
- [x] T024 [US1] Implement the Pantry screens per the chosen mockup, with VoiceOver labels, Dynamic Type, and stock not shown by color alone (FR-014) in `apple/FondApp/Sources/PantryViews.swift` (verified: iPhone and iPad captures (`DesignSnapshotTests`, `iphone-pantry-*`, `ipad-pantry-split-light`) match mockup B; olive tint, plain list, no checkmarks. VoiceOver and Dynamic Type pass on devices is still T047)
- [x] T025 [US1] Add the Pantry destination to the sidebar and the compact toolbar in `apple/FondApp/Sources/LibraryView.swift` (verified: sidebar row and compact toolbar button; `ipad-pantry-split-light` capture; full macOS app suite 107 tests passed)
- [x] T026 [US1] Write app tests for add, duplicate names, stock, details, delete/restore, re-add, rename, relaunch and relock in `apple/FondApp/Tests/FondTests/PantryTests.swift` (verified: `xcodebuild … test -only-testing:FondTests/PantryTests` passed on macOS and the iOS Simulator)

**Checkpoint**: User Story 1 is usable on both devices and the M1.5 pantry sync gate (FR-016, SC-007) passes

---

## Phase 4: User Story 2 - See how much of a recipe the pantry covers (Priority: P2)

**Goal**: A recipe shows how many of its non-optional ingredients are in stock, with per-ingredient matches,
identically on iPhone and Mac.

**Independent Test**: With a known pantry and fixture recipes, displayed counts, matches, and percentages equal
the expected values (quickstart §4 step 5; SC-003).

### Tests for User Story 2

- [x] T027 [P] [US2] Write a table of coverage cases: exact and phrase matches both directions, whole-word prep-word removal, tie-break (exact > longest phrase > smallest normalized name), optional excluded (D1-B), floor rounding (7 of 9 → 77), no percentage when total is 0, non-Latin and accented ingredient and pantry names, independence from `in_stock` order (data-model.md Recipe coverage.total, .covered, .percent, .ingredients) in `crates/fond-core/src/pantry.rs` (`#[cfg(test)] mod tests`) (verified: `cargo test -p fond-core pantry` 7 passed)
- [x] T028 [P] [US2] Write FFI tests for `pantry_coverage`: displayed revision, `Changed` for a stale `expected_revision`, `Missing` for a deleted recipe, out-of-stock items and deleted items never match (FR-011) in `crates/fond-ffi/src/pantry.rs` (verified: `coverage_reads_the_displayed_revision_and_only_live_in_stock_items` and `a_recipe_with_no_ingredients_has_no_percentage` passed (in `crates/fond-ffi/tests/pantry.rs`))

### Implementation for User Story 2

- [x] T029 [US2] Implement `coverage(ingredients, in_stock)` per research R3 and contract vault-and-ffi.md (data-model.md Recipe coverage.percent absent when total is 0) in `crates/fond-core/src/pantry.rs` (verified: `cargo test -p fond-core pantry` 7 passed)
- [x] T030 [US2] Implement `pantry_coverage(recipe, expected_revision)` returning the revision it read (data-model.md Recipe coverage.revision: the displayed head, or `Changed` when it differs from `expected_revision`): read view and in-stock names in one handle job, parse and match outside it under the `cook.rs` panic guard (research R4) in `crates/fond-ffi/src/pantry.rs` (verified: FFI coverage tests passed)
- [x] T031 [US2] Add a coverage-during-relock case to `crates/fond-ffi/tests/lifecycle.rs` (SC-008) (verified: `relock_during_coverage_ends_cleanly` passed)
- [x] T032 [US2] Render mockups of the coverage section on the recipe screen (iPhone and Mac), show them to the maintainer, and STOP until one is chosen; record it in `specs/001-pantry/plan.md` Revisions (verified: three options and a states sheet rendered from real `fond-core` results on the samples; maintainer chose A "Inline need" on 2026-12-15; recorded in plan Revisions with `mockups/coverage-a-inline.png`)
- [x] T048 [US2] Read the Cooklang optional modifier (`@?name{}`, `Modifiers::OPT`) into `RecipeIngredient.optional` with a parser test, and confirm the projection and cook-mode DTOs carry it (plan Revisions, decision A) in `crates/fond-domain/src/parser.rs` (verified: `cargo test -p fond-domain --test domain_test optional` passed; `coverage_reads_the_displayed_revision_and_only_live_in_stock_items` now proves `@?chives{}` is excluded end to end; projection and cook DTOs already copy the flag)
- [x] T033 [US2] Show coverage on the recipe screen per the chosen mockup, refreshing when the pantry changes (FR-006, acceptance scenario 4) in `apple/FondApp/Sources/RecipeView.swift` (verified: `RecipeCoverageModel` in new `RecipeCoverage.swift`; captures `iphone-recipe-coverage-light/dark/ax` (`DesignSnapshotTests`) and `mac-recipe-coverage-light/dark` (`FondDesignCapture`) match mockup A; full `Fond` scheme 138 tests passed on macOS and the iOS Simulator; implementation review by gpt-6.2-sol ended with no blocking issues)
- [x] T034 [US2] Add app tests running the T027 cases through `FondVault.pantry_coverage` on macOS and iOS Simulator (FR-007, SC-003) in `apple/FondApp/Tests/FondTests/PantryTests.swift` (verified: `-only-testing:FondTests/PantryTests` 15 passed on macOS and the iOS Simulator (iPhone 17 Pro Max); the late-reply tests fail with the publication guard removed)

**Checkpoint**: User Stories 1 and 2 work independently

---

## Phase 5: User Story 3 - Update the pantry after cooking, only when confirmed (Priority: P3)

**Goal**: After cook mode, fond offers the matched items, none selected; only a confirmed, still-current
selection marks items out (D2-A).

**Independent Test**: Finish a cook with matched items; skip → unchanged; confirm one → only it changes; change
it first → offer reloads; recipe changed → no offer (quickstart §4 step 6).

### Tests for User Story 3

- [x] T035 [P] [US3] Write vault tests for `pantry_apply_update`: applies selected items in one batch; `Stale` writes nothing when any item's present/qty differs from what was seen or the item is deleted; qty `Keep | Set | Clear` (data-model.md Pantry item.present, Pantry item.qty) in `crates/fond-store/src/vault/pantry.rs` (verified: `a_reviewed_update_applies_in_one_change`, `a_stale_update_writes_nothing`, `an_update_naming_an_item_twice_is_refused` passed)

### Implementation for User Story 3

- [x] T036 [US3] Implement `pantry_apply_update(changes)` as compare-and-set per research R5 and the data-model.md state table in `crates/fond-store/src/vault/pantry.rs` (verified: same tests)
- [x] T037 [US3] Expose `pantry_apply_update` with `PantryChangeDto` and `PantryUpdateDto { Applied | Stale }` in `crates/fond-ffi/src/pantry.rs` (verified: `the_reviewed_update_applies_or_reports_stale` passed)
- [x] T038 [US3] Render mockups of the offer on `FinishScreen` (iPhone and Mac), show them to the maintainer, and STOP until one is chosen; record it in `specs/001-pantry/plan.md` Revisions (verified: three options and a states sheet rendered; maintainer chose A "Inline" on 2026-12-16; recorded in plan Revisions with `mockups/offer-a-inline.png`)
- [x] T039 [US3] Build the offer from `pantry_coverage` with the cook's revision, held in the cook session and dropped on skip, relock, or exit; no offer when nothing matched or the plan is `nil` in `apple/FondApp/Sources/CookSessionModel.swift` (verified: `CookSessionModel.preparePantryOffer` builds it from `pantryCoverage` with the cooked revision; dropped on end, start over, and relock; `CookSessionTests` offer tests passed on macOS and the iOS Simulator)
- [x] T040 [US3] Show the offer next to the log-cook button per the chosen mockup; reload on `Stale` in `apple/FondApp/Sources/CookModeView.swift` (verified: `PantryOfferSection` on `FinishScreen` above the log button; `iphone-cook-finish-pantry-light/dark/ax` captures match mockup A)
- [x] T041 [US3] Write app tests: offer lists matches unselected; skip; confirm one; stale reload; changed recipe shows no offer; cook-log offer unaffected (FR-008) in `apple/FondApp/Tests/FondTests/CookModeTests.swift` (verified: six offer tests in `CookSessionTests` passed on macOS and the iOS Simulator)
- [x] T042 [US3] Add relock-during-pantry-action and restore-during-pantry-action cases: restore replaces the library only after `drained()` (`VaultController.replaceLibrary`), the pending action fails with `Closed` or `Cancelled`, the restored vault has no partial pantry change, and any open post-cook offer is discarded (SC-008, research R5) in `apple/FondApp/Tests/FondTests/VaultControllerTests.swift` (verified: `testRelockDuringAPantryUpdateLeavesAllOrNothingAndDropsTheOffer` and `testRestoreDuringAPantryUpdateWaitsForItAndTheRestoredLibraryIsUntouched` passed on macOS and the iOS Simulator; the test files are `CookModeTests.swift` (`CookSessionTests`) and `VaultControllerTests.swift`; the post-cook offer was reviewed by gpt-6.2-sol over four rounds, ending with no blocking issues)

**Checkpoint**: All user stories work independently

---

## Phase 6: Polish & Cross-Cutting Concerns

- [x] T043 [P] Add pantry name, qty, unit, and par markers to the journey (FR-012, SC-006) in `apple/FondApp/Tests/FondTests/PlaintextAtRestTests.swift` (verified: the journey adds, edits (qty, unit, par), covers, applies a post-cook update, renames, deletes, and restores pantry items carrying the marker; `PlaintextAtRestTests` passed on macOS and the iOS Simulator, through backup and restore)
- [x] T044 [P] Add a 500-item pantry to the 3,000-recipe library and time list, coverage, and one action (SC-002) in `apple/FondApp/Tests/FondTests/LibraryPerformanceTests.swift` (verified: `LibraryPerformanceTests` passed on macOS and the iOS Simulator; warm medians: list 1.6–1.7 ms, coverage 0.7–0.8 ms, stock change 0.2–0.3 ms)
- [x] T045 [P] Note the typed pantry API and that the format is unchanged in `docs/vault-format-v1.md` (verified: `npx markdownlint-cli2@0.22 "**/*.md"` 0 errors)
- [x] T046 Run the repository checks: `cargo fmt --all --check`, `cargo clippy -- -D warnings`, `cargo test`, then `source apple/scripts/sqlcipher-env.sh` and `cargo clippy -p fond-store -p fond-ffi --features sqlcipher --all-targets -- -D warnings` and `cargo test -p fond-store -p fond-ffi --features sqlcipher`, then the `Fond` scheme tests on macOS and an iOS Simulator no other project is using (verified 2026-12-16: `cargo fmt --all --check` clean; gating clippy clean, `cargo test` 933 passed; SQLCipher clippy clean, 490 passed; `Fond` scheme 130 tests passed (1 skipped) on macOS and an iOS Simulator no other project used)
- [ ] T047 Run the manual walk-through on both owner devices ([quickstart.md](quickstart.md) §4, including N-09 timings and VoiceOver); record blocked steps as blocked (record results in [checklists/owner-walkthrough.md](checklists/owner-walkthrough.md))
- [x] T049 Run impeccable's finish review of the pantry screens against the direction contract in `.impeccable/surfaces/apple-fondapp-sources-pantryviews-swift.md`, with iPhone, iPad, and Mac captures; apply its fixes in `apple/FondApp/Sources/PantryViews.swift` (verified 2026-12-22: the review of fresh iPhone, iPad, and Mac captures returned `fix` with seven material fixes: Mac editor heading, a VoiceOver "Mark Out" action that did nothing, Out rows taller than In Stock rows, side-by-side wrapping at accessibility sizes, a red Remove Use-By Date, the Mac Recently Deleted chip, and an olive Mac Delete Item. All seven were applied; the verdict pass scored them resolved and returned `ship`, and its one minor note (an empty second line at accessibility sizes) was fixed too. The `Fond` scheme had 133 tests pass on macOS and the iOS Simulator; DESIGN.md gained a Pantry section)
- [x] T050 Capture the pantry Mac windows (`mac-pantry-light`, `mac-pantry-dark`) with the `FondDesignCapture` scheme (`TEST_RUNNER_FOND_DESIGN_OUT=1`) and review them in `apple/FondApp/Tests/FondDesignUITests/DesignCaptureUITests.swift` (verified 2026-12-16: `mac-pantry-light`, `mac-pantry-dark` captured with the `FondDesignCapture` scheme and match mockup B; on this Mac the app's "older copy isn't encrypted" notice, from the owner's own legacy folder, overlays the middle of the window)

---

## Dependencies & Execution Order

### Phase Dependencies

- **Setup (Phase 1)**: none
- **Foundational (Phase 2)**: after Setup; T007–T008 need T004 for the PD-1 rule; BLOCKS all stories
- **US1 (Phase 3)**: after Foundational
- **US2 (Phase 4)**: after Foundational; T030 reads in-stock names (T006) and is independent of US1's writes, though its app tests are easier with US1's screens
- **US3 (Phase 5)**: after US2 (the offer is built from `pantry_coverage`, T030) and US1's `pantry_set_present` semantics
- **Polish (Phase 6)**: after the stories in scope

### Within Each Story

- Tests first; they fail before implementation
- Vault → FFI → mockup gate → Swift model → views → app tests
- Mockup tasks (T022, T032, T038) are hard stops for maintainer choice

### Parallel Opportunities

- T002, T003, T004 in Setup; T007 (then T008, same file) alongside T005–T006
- US1: T009, T011, and T012 together (T010 after T009, same file); T020 and T021 alongside T023 once the vault API exists
- US2: T027 and T028 together; the core function (T029) can be built while US1's app work proceeds
- Polish: T043, T044, T045 together

## Parallel Example: User Story 1

```text
Task: "Vault tests for FR-001–FR-005, FR-009, FR-010 in crates/fond-store/src/vault/pantry.rs"
Task: "Single-device fixtures 01–09 in crates/fond-store/tests/fixtures/pantry-ops/"
Task: "Two-device fixtures 10–15 in crates/fond-store/tests/fixtures/pantry-ops/"
```

## Implementation Strategy

### MVP First (User Story 1)

1. Setup and Foundational
2. US1 through T019 (vault, fixtures, round-trips): the M1.5 sync gate
3. US1 FFI and app (T020–T026) after the mockup choice
4. **STOP and validate** with quickstart §1–§3 and §4 steps 1–4, 7

### Delivery as two PRs (plan "Delivery")

- **PR 1** (no app changes): T001–T002, T004–T019, T027, T029, T035–T036, T045, plus `cargo` checks from T046, and TV01 for the rows it proves
- **PR 2**: T003, T020–T026, T028, T030–T034, T037–T044, T046–T047, TV01 for the remaining rows, TV02 (changelog), TV03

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

- [ ] TV01 Fill the plan's Verification table with each command, result, and evidence in `specs/001-pantry/plan.md` (every automated row is filled; FR-013, FR-014, SC-001, SC-004, and the owner-device parts of SC-002 and SC-005 wait on T047)
- [x] TV02 Update directly related documentation and the changelog's Unreleased section (Added: pantry) in `CHANGELOG.md` (verified: CHANGELOG Unreleased gains Added "Pantry" and Changed "optional ingredients"; `docs/vault-format-v1.md` Pantry section; markdownlint 0 errors)
- [ ] TV03 Update the release contract or issue checklists only as far as the evidence supports (`docs/release-alpha.md`, #189 acceptance boxes, only with maintainer authorization for issue edits)
