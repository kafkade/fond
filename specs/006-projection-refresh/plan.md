# Implementation Plan: Refresh stored recipe data when the parser changes

**Branch**: `006-projection-refresh` | **Date**: 2026-12-31 | **Spec**: [spec.md](spec.md)

**Input**: Feature specification from `specs/006-projection-refresh/spec.md` (Accepted 2026-12-31; D1–D3: A)

**Status**: Accepted

## Summary

After an update that changes how recipes are read, refresh every recipe's stored data (search text, structured rows,
tags, display names) once, in the background, without the owner doing anything (#265). A constant projection version
in the code, recorded device-locally in the vault after a full refresh, says when one is due (D1-A); a golden-file test
fails when the stored output changes without raising it (US3). Measured on the N-09 library, a full rebuild takes
about 0.3 s, too long for one job on the vault's single worker, so the refresh runs as small steps of about 15 ms that
the screens' own calls queue between (D2-A, research R1–R2). Nothing authored changes, no format or migration
changes, and no new screen (D3-A). Splitting the refresh changes what FR-006's "all or nothing" can mean; a revision is
proposed below for the maintainer.

## Technical Context

**Language/Version**: Rust 2024 edition (stable, as CI's `dtolnay/rust-toolchain@stable`); Swift / SwiftUI with Xcode 26

**Primary Dependencies**: existing only: `rusqlite` with SQLCipher, `uniffi`, `fond-domain` (Cooklang parse); no new crates

**Storage**: the app's SQLCipher vault; projection tables from `V001__vault_format_v1.sql`; one new device-local `vault_meta` key; no migration

**Testing**: `cargo test` (unit tests in modules, a golden-file integration test in `crates/fond-store/tests`), SQLCipher-gated FFI tests, XCTest app tests in `apple/FondApp/Tests/FondTests`

**Target Platform**: iOS 26 and macOS 26, one multiplatform SwiftUI target (`com.kafkade.fond`)

**Project Type**: mobile and desktop app over a Rust core (Cargo workspace + XcodeGen project)

**Performance Goals**: each refresh step stops after about 15 ms of work, and the test fails any step over 50 ms (Revisions, T015), so every list, search, and action stays within N-09's 100 ms while a refresh runs; the whole refresh of 3,000 recipes within 10 seconds on the owner's devices (SC-002)

**Constraints**: offline (N-03); nothing outside SQLCipher (N-02); cancellation on lock and restore (N-08); no format, migration, or sync change; authored rows never written (ADR-024 D-04, ADR-026)

**Scale/Scope**: ≤ ~3,000 recipes; 1 constant, 3 vault methods, 1 FFI method, changes to snapshot restore, open-export import, and sync join, 1 golden-file test, a few lines in `LibraryModel`

No unknowns remain; research R1–R8 resolves each design question.

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

| Gate (constitution / `AGENTS.md`) | Pre-design | Post-design | How the design meets it |
| --- | --- | --- | --- |
| I. `AGENTS.md` governs | Pass | Pass | No conflict between the Spec Kit templates and `AGENTS.md` found |
| II. Product truth and scope | Pass | Pass | Traces to R-03, N-02, N-08, N-09; journey J3 |
| III. Approval gates | Pass | Pass | Spec accepted 2026-12-31 with D1–D3: A; this plan waits for acceptance, and implementation for its own authorization |
| IV. Evidence over claims | Pass | Pass | Every FR and SC has a command or procedure below; device steps marked manual |
| V. Git and tracker boundaries | Pass | Pass | Spec Kit created the branch; agents never commit, push the default branch, or change PRs or issues unasked |
| VI. Specs are not releases | Pass | Pass | A changelog entry under `Unreleased` at implementation; no version bump |
| Local-first, data ownership, no telemetry | Pass | Pass | No network; derived data only |
| Security and privacy by default | Pass | Pass | Nothing outside SQLCipher; no logs of content; errors name steps, not text |
| Cooklang-native | Pass | Pass | Recipe text is only read; the refresh never writes it |
| iPhone + Mac first; logic in Rust (N-05) | Pass | Pass | Status, steps, and the loop in Rust; Swift starts it and reloads |
| Vault mutation rule (one `ops::Batch` per change) | Pass | Pass | The refresh writes no authored row or op, so it isn't a mutation; it writes projections under the guard, as `rebuild_projections` does |
| Persisted formats and protocol unchanged | Pass | Pass | One device-local key, documented beside the others; no migration or version change |
| CI required context `CI` unchanged | Pass | Pass | No workflow change; new tests run in existing jobs |

No violations; Complexity Tracking is empty.

## Project Structure

### Documentation (this feature)

```text
specs/006-projection-refresh/
├── spec.md
├── plan.md              # this file
├── research.md          # Phase 0
├── data-model.md        # Phase 1
├── quickstart.md        # Phase 1
├── contracts/
│   └── vault-and-ffi.md
├── checklists/requirements.md
└── tasks.md             # /speckit-tasks (not created here)
```

### Source Code (repository root)

```text
crates/fond-store/src/vault/
├── projection.rs                    # PROJECTION_VERSION, projection_status, refresh_step, mark_projection_current
├── tests.rs                         # status, steps, never backwards, fingerprints unchanged
└── snapshot.rs                      # restore writes projection_version
crates/fond-store/tests/
├── projection_golden.rs             # NEW: golden-file test (research R5)
└── fixtures/projection/golden.json  # NEW
crates/fond-ffi/src/
└── vault.rs                         # refresh_projections_if_due, ProjectionRefreshDto
crates/fond-ffi/tests/
└── projection_refresh.rs            # NEW (SQLCipher-gated): loop, relock between steps, edits interleaved
apple/FondApp/Sources/
└── LibraryModel.swift               # start the refresh after attach; reload when it finishes
apple/FondApp/Tests/FondTests/
├── ProjectionRefreshTests.swift     # NEW
└── LibraryPerformanceTests.swift    # longest step and list actions during a refresh
docs/vault-format-v1.md              # the projection_version key and the refresh
CHANGELOG.md                         # Unreleased: Fixed
```

**Structure Decision**: the existing workspace layout. The CLI's `fond reindex` is untouched.

**Delivery**: one PR. The Rust work (constant, status, steps, golden test, restore, FFI) comes first, then the app's
call and tests.

## Complexity Tracking

None.

## Architecture decisions

- No new ADR. The refresh reuses the projection functions and the guard of
  [ADR-026](../../docs/adr/026-projection-guard-install-once.md) as they are; projections stay derived and rebuildable
  ([ADR-024](../../docs/adr/024-iphone-mac-first-product-direction.md) D-04).
- **Split into steps (research R2)**, because the vault has one worker thread and a full rebuild measured 0.3 s on
  this Mac. This is the plan's one consequential choice beyond D1–D3, and it changes FR-006's wording (see Revisions).

## Data, security, and recovery design *(mandatory)*

- **Migrations and compatibility**: none. One device-local `vault_meta` key, `projection_version`; older builds ignore
  it. A library without it refreshes once if it has recipes. Snapshot, export, and sync formats are unchanged; the key
  is never in them.
- **Failure and interruption handling**: each step is one transaction that commits whole recipes or nothing; the key is
  written only by the last step, after its guard drops, in the same transaction. Relock or replacement invalidates the
  handle, so the next step fails with `Closed`/`Cancelled` and the rest is abandoned (N-08); the next unlock restarts
  the refresh from the first recipe. A failure leaves the library usable and the refresh due.
- **Security boundaries**: no new keys or secrets; nothing leaves the vault. Every step runs under the
  projection-only authorizer, so a step can't write an authored row even by mistake; tests fingerprint every
  non-projection table before and after.
- **Unchanged guarantees**: recipe text and revisions, photos, the journal, pantry, groceries, plan, settings, sync
  state; `rebuild_projections` and incremental projection on edits; the required `CI` check.

## Verification *(mandatory)*

| Criterion | Command or procedure | Result | Evidence |
| --- | --- | --- | --- |
| FR-001 | `cargo test -p fond-store vault::` (the key is written by the last step and by restore; read by status) | Pass | `projection_status_follows_the_recorded_version`, `a_stepped_refresh_equals_a_full_rebuild_and_writes_nothing_authored`, `restore_and_import_leave_the_projection_current` (2026-12-31) |
| FR-002 | Same: status `Due` for a missing key with recipes and for an older key; refresh writes the key | Pass | Status `Due` for a missing key, `0`, and non-numbers; the last step writes `1` (same tests) |
| FR-003 | Same: a new, empty library is marked current; restore writes the key; import and join leave it current | Pass | `a_new_library_is_current_and_marked` (FFI); `restore_and_import_leave_the_projection_current`; the join assertion in `a_clean_vault_joins_with_exactly_the_creators_library` |
| FR-004 | Fingerprint every non-projection table and the outbox before and after a refresh (`vault::`; FFI test) | Pass | `authored_fingerprint` (key aside), outbox length, and op drafts unchanged across a stepped refresh |
| FR-005 | `LibraryPerformanceTests`: longest step and list, search, and edit actions during a refresh on the N-09 library | Pass | Mac: list 35.5 ms, search 35.6 ms, edit 58.8 ms during the refresh; longest wait 24.7 ms (ceiling 50 ms, Revisions); iPhone Air Simulator: passed |
| FR-006 | `cargo test -p fond-ffi --features sqlcipher --test projection_refresh`: relock between steps leaves whole recipes and the refresh due; `ProjectionRefreshTests` relock case | Pass | `a_relock_between_steps_leaves_whole_recipes_and_the_refresh_due` (5 of 5 runs); `a_refresh_interrupted_between_steps_leaves_whole_recipes`; `testARelockDuringARefreshLeavesAUsableLibraryAndTheNextUnlockFinishesIt`, `testRestoringDuringARefreshEndsItAndTheRestoredLibraryIsCurrent` |
| FR-007 | FFI test: edit, add, delete, and restore recipes between steps; final rows equal a full rebuild | Pass | `edits_between_steps_end_equal_to_a_full_rebuild`: list rows equal; search hits equal as sets (equal-scoring hits come in storage order, which any edit changes) |
| FR-008 | `ProjectionRefreshTests`: the list and an active search show refreshed results after attach | Pass | `testAStaleLibraryIsRefreshedOnceAndReloads`; `testAFailedRefreshShowsNothingAndTheNextUnlockRetries` |
| FR-009 | `cargo test -p fond-store --test projection_golden`, and a deliberate output change failing it | Pass | `cargo test -p fond-store --features sqlcipher --test projection_golden` passes; altering `description` failed with the raise message, and `PROJECTION_VERSION = 2` failed with the regenerate message; both reverted |
| FR-010 | `vault::`: a key above the constant is `Newer` and never refreshed | Pass | Status `Newer` for `2`; `a_library_made_by_a_newer_build_is_left_alone` keeps the key `99` and its rows |
| FR-011 | Review: the refresh logs nothing; errors carry no text; `PlaintextAtRestTests` unchanged | Pass | Review: no logging added in Rust or Swift; errors are the existing `Cancelled`/`Closed` with no text; `PlaintextAtRestTests` pass unchanged |
| SC-001 | FFI test: after a refresh of a stale fixture library, every fixture query returns what a full rebuild returns | Pass | `a_stale_library_is_refreshed_once` (FFI): searches equal those before staleness and after `rebuild_projections` |
| SC-002 | `LibraryPerformanceTests` (Simulator, macOS); quickstart §3 on owner devices | Pass (tests); owner devices pending | Mac refresh of 3,000 recipes 431–475 ms; `LibraryPerformanceTests` passed on macOS and the iPhone Air Simulator; quickstart §3 is T020 |
| SC-003 | As FR-004 | Pass | As FR-004 |
| SC-004 | As FR-006, repeated across step boundaries | Pass | As FR-006: interrupted after two steps (store) and mid-run (FFI, app), then completed |
| SC-005 | `vault::` and `ProjectionRefreshTests`: a second attach, and restored, imported, joined, and new libraries, run no rebuild | Pass | `testAStaleLibraryIsRefreshedOnceAndReloads` (second attach), `testANewLibraryRunsNoRefresh`, restore/import/join tests |
| SC-006 | As FR-009 | Pass | As FR-009 |

Checks for T019 (2026-12-31): `cargo fmt --all --check` passed; `cargo clippy` on the active crates (`-D warnings`)
and `--all-targets` on `fond-store` and `fond-ffi`, plain and with SQLCipher, passed; `cargo test` on the active
crates: 996 passed, 1 ignored; with `--features fond-ffi/sqlcipher`: 1,057 passed, 3 ignored; `sync_v1_vectors`: 9
passed; Markdown lint of the changed files: 0 issues; `ARCHS=arm64 apple/build-xcframework.sh` built; `Fond` scheme on
macOS and the iPhone Air Simulator: 172 tests, 1 skipped, 0 failures each. (`cargo clippy --all-targets` on every
active crate also flags an existing `needless_range_loop` in `fond-timeline`'s tests, which CI doesn't lint and this
feature doesn't touch.)

## Revisions

- 2026-12-31 (planning; **accepted by the maintainer with the plan**): the refresh runs as small steps instead of one rebuild
  (research R1–R2). FR-006 should then read: "Each recipe's stored data MUST be replaced whole. Locking, quitting,
  termination, a replaced library, or a failure MUST leave every recipe with complete stored data from one reading
  or the other, and the refresh still due; the next unlock MUST run it again." SC-004 is unchanged. Recorded in the spec.

- 2026-12-31 (/speckit-analyze; **accepted by the maintainer, "apply"**): an open-export import and a sync join also
  write `projection_version`, each in its own transaction, because each fills a fresh library that may never pass an
  empty due check before it has recipes (research R4, data-model.md, contracts; new task T008a). SC-002's limit for
  the whole refresh is 10 seconds; the step budget reads "about 15 ms, failing any step over 25 ms".
- 2026-12-31 (implementation, T015; **chosen by the maintainer, option A**): the per-step ceiling is 50 ms, not 25 ms.
  Measured on the encrypted 3,000-recipe library on the Mac: a step with the 15 ms budget takes about 19 ms (display
  slugs and the commit add about 4 ms), and every 5–7 steps a commit runs a WAL checkpoint that takes a step to
  24–35 ms whatever the budget (a 10 ms budget still reached 35 ms). The longest wait of an app call was 26–29 ms.
  The budget stays 15 ms; a step now stops before a recipe that would run past it (the slowest recipe so far). The
  user-facing limit is unchanged and met: a list, a search, and an edit made during a refresh took 36, 34, and
  57 ms, and the whole refresh 462 ms. Rejected: an 8 ms budget (checkpoint spikes don't shrink with the step, so it
  could flake on slower devices) and reassigning display slugs only on the last step (saves 2–3 ms, not the spikes).
- 2026-12-31 (implementation, T016): a vault opens only keyed outside `fond-store`, so the golden test is
  SQLCipher-gated like `vault_keyed.rs` and runs as `cargo test -p fond-store --features sqlcipher --test
  projection_golden` (CI runs it in the Mac job). It reads `apple/SampleData/recipes`, so `.github/scripts/plan-ci.sh`
  now runs the Mac Rust job for changes there (`docs/ci-jobs.md`); no job is renamed and the required `CI` check is
  unchanged. Tests set up with recipes written before the unlock's check now wait for it
  (`VaultControllerTests.finishedCookWithAnOffer`), because the refresh's reload makes an open cook plan read again.

## Approval

| Date | Gate | Decision |
| --- | --- | --- |
| 2026-12-31 | Plan | Accepted by the maintainer, with the FR-006 revision |
| 2026-12-31 | Implementation | Authorized by the maintainer (ran `/speckit-implement`) |
