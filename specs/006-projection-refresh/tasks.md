---

description: "Tasks for 006-projection-refresh"
---

# Tasks: Refresh stored recipe data when the parser changes

**Input**: Design documents from `specs/006-projection-refresh/`

**Prerequisites**: [plan.md](plan.md) (Accepted 2026-12-31), [spec.md](spec.md) (Accepted 2026-12-31; FR-006 revised), [research.md](research.md), [data-model.md](data-model.md), [contracts/](contracts/), [quickstart.md](quickstart.md)

**Tests**: Included. The plan's Verification table names a check for every FR and SC. Within a story, write the tests
first and see them fail.

**Organization**: Tasks are grouped by user story. One PR (plan "Delivery").

**Authorization**: these tasks don't authorize implementation. It starts when the maintainer says so (see
`AGENTS.md`, "Spec-Driven Workflow").

## Format: `[ID] [P?] [Story] Description`

- **[P]**: can run in parallel (different files, no dependency on an unfinished task)
- **[Story]**: US1 (refresh after an update), US2 (unlock stays quick and safe), US3 (contributors can't forget)
- "Stale library" in tests: a vault with recipes whose `projection_version` key is removed (data-model.md
  `vault_meta.projection_version`) and, in `fond-store` tests, some projection rows altered with SQL, so a refresh
  visibly changes them.

## Phase 1: Setup

- [x] T001 Add `pub const PROJECTION_VERSION: u32 = 1` and the `projection_version` key name for data-model.md `vault_meta.projection_version`, with a doc comment saying to raise it whenever parsing or projection output changes (research R4), in `crates/fond-store/src/vault/projection.rs` (verified: `PROJECTION_VERSION` = 1 and `PROJECTION_VERSION_KEY` in projection.rs; status tests pass)

---

## Phase 2: Foundational (blocks all stories)

**Purpose**: Knowing whether a refresh is due

- [x] T002 Write tests for `Vault::projection_status`: a missing key with recipes is `Due`; a missing key with no recipe, after `mark_projection_current`, is `Current`; a lower key is `Due`; an equal key is `Current`; a higher key is `Newer`; a key that isn't a whole number is treated as missing (data-model.md `vault_meta.projection_version`, "Validation") in `crates/fond-store/src/vault/tests.rs` (verified: `projection_status_follows_the_recorded_version` passes)
- [x] T003 Implement `ProjectionStatus`, `Vault::projection_status`, and `Vault::mark_projection_current` per contracts/vault-and-ffi.md, reading and writing data-model.md `vault_meta.projection_version`, in `crates/fond-store/src/vault/projection.rs` and its re-exports in `crates/fond-store/src/vault/mod.rs` (after T001, T002) (verified: `cargo test -p fond-store --lib vault::` 150 passed)

**Checkpoint**: a vault can say whether its stored recipe data is current

---

## Phase 3: User Story 1 - Search and lists match the recipes after an update (Priority: P1) 🎯 MVP

**Goal**: a stale library is refreshed once, in steps, to exactly what a full rebuild gives, with nothing authored
changed

**Independent Test**: refresh a stale fixture library; its projection equals `rebuild_projections`' and every
non-projection table is unchanged; a second check finds it current (quickstart §1)

### Tests for User Story 1

- [x] T004 [P] [US1] Write tests for `Vault::refresh_step`: on a stale library, steps with a tiny budget each commit at least one recipe and continue after the last ID; the final step writes data-model.md `vault_meta.projection_version` = `PROJECTION_VERSION`; the projection tables then equal those after `rebuild_projections` (row by row, display slugs included); every non-projection table and the outbox are fingerprinted unchanged and no op is written (FR-004, SC-003); deleted recipes have no rows and unparseable ones keep their raw row (edge cases); an empty library needs no step (FR-001, FR-002); a step that fails (simulated by a failing statement) rolls back: its recipes' rows and the version are unchanged and the refresh is still due (spec edge case "The rebuild fails", FR-006) in `crates/fond-store/src/vault/tests.rs` (verified: `a_stepped_refresh_equals_a_full_rebuild_and_writes_nothing_authored`, `a_refresh_interrupted_between_steps_leaves_whole_recipes`, `an_empty_library_needs_no_refresh_step` pass)
- [x] T005 [US1] Write a test that a snapshot restore leaves data-model.md `vault_meta.projection_version` = `PROJECTION_VERSION`, and that an open-export import and a sync join, each into a fresh library, write it and leave no refresh due (FR-003, SC-005) in `crates/fond-store/src/vault/tests.rs` (after T004) (verified: `restore_and_import_leave_the_projection_current` and the join assertion in `sync_tests` pass)
- [x] T006 [P] [US1] Write FFI tests: `refresh_projections_if_due` on a new library returns `Current` and marks it; on a library with recipes and no key (created through the FFI before any check) returns `Refreshed` with the projected count, then `Current`; fixture searches after a refresh equal those after `rebuild_projections` (SC-001); a library with a higher key returns `Current` without changing it (FR-010) in new `crates/fond-ffi/tests/projection_refresh.rs` (SQLCipher-gated, as `tests/plan.rs`) (verified: `cargo test -p fond-ffi --features sqlcipher --test projection_refresh` passes)

### Implementation for User Story 1

- [x] T007 [US1] Implement `RefreshStep` and `Vault::refresh_step(after, budget)`: one transaction under the projection guard; `project_recipe` for recipes with ID greater than `after` in ID order until `budget` elapses (at least one) or none remain; `refresh_display_slugs`; on the last step drop the guard, then write data-model.md `vault_meta.projection_version`; commit (research R2, R4; contracts/vault-and-ffi.md) in `crates/fond-store/src/vault/projection.rs` (after T003, T004) (verified: as T004; a step now stops before a recipe that would pass the budget (Revisions, T015))
- [x] T008 [US1] Write data-model.md `vault_meta.projection_version` in the snapshot restore's transaction after its rebuild in `crates/fond-store/src/vault/snapshot.rs` (after T005) (verified: restore test passes)
- [x] T008a [US1] Write data-model.md `vault_meta.projection_version` in `import_open_export`'s transaction in `crates/fond-store/src/vault/export.rs` and in `sync_finish_join`'s transaction in `crates/fond-store/src/vault/join.rs` (after T005) (verified: import and join tests pass)
- [x] T009 [US1] Implement `ProjectionRefreshDto` and `FondVault::refresh_projections_if_due`: the status in one job; `Due`: `refresh_step` jobs with a 15 ms budget through `handle.run` until done; empty: `mark_projection_current`; `Newer`: `Current` (research R6; contracts/vault-and-ffi.md) in `crates/fond-ffi/src/vault.rs` (after T006, T007) (verified: FFI tests pass)
- [x] T010 [US1] Rebuild the bindings with `apple/build-xcframework.sh`; start the refresh on a tracked task at the end of `LibraryModel.attach(_:)`'s first load and call `reloadAll()` on `.refreshed`; ignore errors (the next unlock retries; FR-008, FR-011); count refreshes for tests in `apple/FondApp/Sources/LibraryModel.swift` (after T009) (verified: xcframework rebuilt; `ProjectionRefreshTests` pass on macOS)
- [x] T011 [US1] Write app tests: a library given recipes through the FFI before its first attach is refreshed after attach and its list and an active search reload; a second attach runs no refresh; a new library runs none; two library windows (two scenes on one `LibraryModel`) start one refresh, not two (spec edge case "Two windows") (FR-008, SC-005) in new `apple/FondApp/Tests/FondTests/ProjectionRefreshTests.swift` (after T010) (verified: `ProjectionRefreshTests` pass on macOS and the iPhone Air Simulator; two windows share the one `LibraryModel`, attached once per unlock, and later reloads start no refresh)

**Checkpoint**: after an update, stored data is refreshed once without the owner doing anything

---

## Phase 4: User Story 2 - Unlocking stays quick, and the library is never unusable (Priority: P2)

**Goal**: the refresh never holds up unlock or actions, and any interruption leaves whole recipes and the refresh due

**Independent Test**: with a refresh due on the N-09 library, list and search stay under 100 ms; relock between steps;
the next attach finishes the refresh (quickstart §2)

### Tests for User Story 2

- [x] T012 [P] [US2] Add FFI cases: invalidating the handle between steps ends the call with `Closed` or `Cancelled`, leaves every recipe's rows whole (each recipe's rows equal either the stale or the refreshed ones) and the refresh due, and a later call completes it (FR-006, SC-004); recipes edited, added, deleted, and restored between steps end equal to a full rebuild (FR-007) in `crates/fond-ffi/tests/projection_refresh.rs` and `crates/fond-ffi/tests/lifecycle.rs` (verified: `a_relock_between_steps_leaves_whole_recipes_and_the_refresh_due` (5 of 5 runs) and `edits_between_steps_end_equal_to_a_full_rebuild` pass; all in `projection_refresh.rs`)
- [x] T013 [P] [US2] Add app cases: relock while a refresh runs leaves a library that lists and searches, and the next attach completes the refresh; restoring a library while a refresh runs ends it, and the restored library is current; a refresh that fails shows no error, and the next attach retries it (FR-006, N-08) in `apple/FondApp/Tests/FondTests/ProjectionRefreshTests.swift` (verified: relock, restore, and failure cases pass on macOS and the Simulator)
- [x] T014 [P] [US2] Time the longest refresh step and a list, a search, and an edit made while a refresh runs on the N-09 library, each under the run's budget, and fail any single step over 25 ms (FR-005, SC-002), in `apple/FondApp/Tests/FondTests/LibraryPerformanceTests.swift` (verified: Mac list 35.5, search 35.6, edit 58.8 ms during the refresh; longest wait 24.7 ms under the 50 ms ceiling chosen in Revisions)

### Implementation for User Story 2

- [x] T015 [US2] If T012–T014 fail, fix the cause without changing the design, or, if a step can't stay within budget, stop and propose a smaller budget or another split for the plan's Revisions; tick this task only when T012–T014 pass, in `crates/fond-store/src/vault/projection.rs`, `crates/fond-ffi/src/vault.rs`, or `apple/FondApp/Sources/LibraryModel.swift` (after T012–T014) (verified: the 25 ms ceiling couldn't hold (WAL checkpoints); the maintainer chose option A, recorded in plan Revisions; T012–T014 pass)

**Checkpoint**: the refresh is invisible apart from search updating

---

## Phase 5: User Story 3 - Contributors can't forget to trigger a refresh (Priority: P3)

**Goal**: a change to stored output without raising the version fails the checks, saying what to do

**Independent Test**: change one projected field and run the golden test: it fails and names `PROJECTION_VERSION`;
revert: it passes (quickstart §1)

- [x] T016 [US3] Write the golden-file test: project the lossless Cooklang fixtures, the bundled samples, and a few recipes with notes, links, sections, and tags into a fresh vault; read every projection table in a stable order; compare with `golden.json` and its recorded version, failing with research R5's two messages; regenerate when `FOND_UPDATE_PROJECTION_GOLDEN=1` in new `crates/fond-store/tests/projection_golden.rs` (verified: SQLCipher-gated like `vault_keyed.rs`, so run with `--features sqlcipher`)
- [x] T017 [US3] Generate the first golden file at `PROJECTION_VERSION` 1 in new `crates/fond-store/tests/fixtures/projection/golden.json`, then check the test catches a change: alter one projected field in `project_recipe`, see it fail with the version message, and revert (FR-009, SC-006) (after T016) (verified: an altered `description` failed with the raise message, version 2 failed with the regenerate message; both reverted)

**Checkpoint**: the next parser change can't ship stale stored data unnoticed

---

## Phase 6: Polish & Cross-Cutting Concerns

- [x] T018 [P] Document data-model.md `vault_meta.projection_version` beside the other device-local keys, the refresh in steps, `PROJECTION_VERSION`, and the golden test, stating that the format is unchanged, in `docs/vault-format-v1.md` (verified: Markdown lint 0 issues)
- [x] T019 Run the checks: `cargo fmt --all --check`; `cargo clippy` and `cargo test` on the active crates; `source apple/scripts/sqlcipher-env.sh` and the SQLCipher clippy and tests; `cargo test -p fond-store --test sync_v1_vectors`; Markdown lint; `apple/build-xcframework.sh`; and the `Fond` scheme on macOS and an iOS Simulator no other project is using; record totals in `specs/006-projection-refresh/plan.md` (verified: totals recorded in plan.md under Verification)
- [ ] T020 Prepare the owner check from [quickstart.md](quickstart.md) §3 (a test build with `PROJECTION_VERSION` raised, on both devices) in new `specs/006-projection-refresh/checklists/owner-check.md`, then record the owner's results; record blocked steps as blocked (prepared: `checklists/owner-check.md`; results are the owner's)

---

## Dependencies & Execution Order

```text
Setup (T001) → Foundational (T002–T003) → US1 (T004–T011) → US2 (T012–T015)
                                         └→ US3 (T016–T017) can run after T001, alongside US1
US1–US3 → Polish (T018–T020) → Verification (TV01–TV03)
```

- **US1** needs the status (Phase 2). **US2** tests the loop US1 builds. **US3** needs only the constant (T001) and
  projection as it is today.
- Tasks that share a file run in order: `vault/projection.rs`, `vault/tests.rs`, `fond-ffi/src/vault.rs`,
  `tests/projection_refresh.rs`, `ProjectionRefreshTests.swift`.

## Parallel Opportunities

```text
US1 tests:    T004 (vault tests) | T006 (FFI tests); T005 after T004 (same file); T008a after T005
US2 tests:    T012 (FFI) | T013 (app) | T014 (performance)
Alongside:    T016–T017 (golden) | T018 (docs)
```

## Implementation Strategy

1. **MVP**: Phases 1–3. A stale library is refreshed after unlock, in steps, with nothing authored changed.
2. **Then** US2's interruption and timing checks, which may tune the step budget.
3. **Then** US3's golden test, so the next parser change raises the version.
4. One PR for all of it (plan "Delivery").

## Notes

- Don't commit, branch, or open PRs: the maintainer commits (`AGENTS.md`, "Git Policy").
- `rebuild_projections` stays as it is: tests compare the refresh with it.

## Completion rules

- Tick a task only after its check passes, and note the evidence on the task
  line, for example `- [x] T012 … (verified: cargo test -p core passed)`.
- If the implementation contradicts the plan, stop and propose a revision for
  the plan's "Revisions" section instead of changing the design silently.
- Follow the repository's Git policy. Never commit: when a phase of tasks is
  done, stage it and propose a commit as `/speckit-git-commit` describes.

## Phase 7: Verification and documentation

- [x] TV01 Fill the plan's Verification table with each command, result, and evidence in `specs/006-projection-refresh/plan.md` (verified: no row Pending)
- [x] TV02 Update directly related documentation and the changelog's Unreleased section (Fixed: search reflects parser changes) in `CHANGELOG.md` (verified: CHANGELOG Unreleased › Fixed; Markdown lint 0 issues)
- [ ] TV03 Update the release contract or issue checklists only as far as the evidence supports, and only with maintainer authorization (#265)
