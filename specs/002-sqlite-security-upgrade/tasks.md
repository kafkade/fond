---

description: "Tasks for 002-sqlite-security-upgrade"
---

# Tasks: Upgrade bundled SQLite and SQLCipher past CVE-2026-119375

**Input**: Design documents from `specs/002-sqlite-security-upgrade/`

**Prerequisites**: [plan.md](plan.md) (Accepted 2026-12-16), [spec.md](spec.md) (Accepted 2026-12-16),
[research.md](research.md), [data-model.md](data-model.md), [contracts/](contracts/), [quickstart.md](quickstart.md)

**Tests**: Included. The spec's FR-004–FR-007 and SC-003 name tests, and the plan's Verification table lists a test
for every FR and SC.

**Organization**: Tasks are grouped by user story. Both P1 stories are needed, and US2 (the guard) must land
first: the upgrade (US1) does not compile until the guard is reworked (research R2), and D3-A ships the guard as
PR 1.

**Authorization**: The plan is accepted; implementation is not yet authorized. Start only when the maintainer
says so (see `AGENTS.md`, "Spec-Driven Workflow").

## Format: `[ID] [P?] [Story] Description`

- **[P]**: Can run in parallel (different files, no dependencies)
- **[Story]**: Which user story this task belongs to (US1–US4)
- Paths are repository-relative. "R5" etc. refer to sections of [research.md](research.md).

## Phase 1: Setup (Shared Infrastructure)

**Purpose**: Record the "before" state the later checks compare against, on the current bindings (`rusqlite 0.39`)

- [x] T001 Run `LibraryPerformanceTests` on macOS on the current `main` build and record each warm median as the SC-005 "before" numbers in the plan's Verification table in `specs/002-sqlite-security-upgrade/plan.md` (verified 2026-12-16: `-only-testing:FondTests/LibraryPerformanceTests` passed on macOS; medians recorded in the SC-005 row)
- [x] T002 [P] Run `cargo audit` on the current `main` build and record the `libsqlite3-sys` advisory (RUSTSEC-2026-0459) as the FR-010 starting point in `specs/002-sqlite-security-upgrade/plan.md` (verified 2026-12-16: `cargo audit` on `main` reports RUSTSEC-2026-0459 for `libsqlite3-sys 0.37.0`; recorded in the FR-010 row)
- [x] T003 [P] Add an ignored test pair driven by `FOND_COMPAT_DIR`: `compat_fixture_write` creates a keyed vault with recipes, a photo, a note, a rating, a cook log, and pantry items, and writes a snapshot; `compat_fixture_read` opens that vault with the same key, restores the snapshot into a fresh vault, and compares every authored row. Run `compat_fixture_write` now, on `rusqlite 0.39`, into a folder outside the repository, in `crates/fond-store/tests/sqlcipher_vault.rs` (verified 2026-12-16: `compat_fixture_write` and `compat_fixture_read` pass on `rusqlite 0.39`; fixture in the session folder (`files/compat219`), engine then SQLCipher 4.10.0 on SQLite 3.50.4 on CommonCrypto)

---

## Phase 2: Foundational (Blocking Prerequisites)

No shared infrastructure beyond Phase 1. User Story 2 is the blocking story: User Story 1 cannot build until it is
done.

---

## Phase 3: User Story 2 - Rebuilding search never touches authored data (Priority: P1) 🎯 PR 1

**Goal**: The projection guard is installed once per vault and switched on only for each rebuild, refusing to
expiring every prepared statement on each switch so it is re-authorized (D1-A, ADR-026, plan Revisions 2026-12-16), with behavior identical on the current bindings.

**Independent Test**: on `rusqlite 0.39`, every guard case in research R5 passes and authored fingerprints are
unchanged (quickstart §1).

### Tests for User Story 2

- [x] T004 [US2] Write tests that a statement prepared before the rebuild and kept alive is re-authorized when it runs under the guard (a direct authored write and an insert into a projection table that fires an authored-writing trigger are both denied), and that a rebuild started while a statement is running fails with `StoreError::Database`, writes nothing, and leaves the mode Open (data-model.md Projection mode invariants; plan Revisions 2026-12-16) in `crates/fond-store/src/vault/tests.rs` (verified: `a_statement_prepared_before_the_guard_is_reauthorized_when_it_runs`, `a_rebuild_started_while_a_statement_runs_fails_and_writes_nothing` pass; both fail when the sentinel redefinition on entry is removed (mutation run))
- [x] T005 [US2] Write exit-path tests: after a cancelled rebuild, a rebuild failed by a trigger, and a panic inside the guarded scope (caught with `catch_unwind` in the test), the mode is Open and an authored write succeeds; a guard requested while one is active is refused (data-model.md Projection mode `ProjectionOnly` "Left by", at most one guard) in `crates/fond-store/src/vault/tests.rs` (verified: `the_guard_ends_on_every_exit_and_never_nests` passes)
- [x] T006 [US2] Write a restore test: a snapshot restore whose projection rebuild trips a trigger writing an authored table fails, and the target vault stays fresh (`require_fresh` passes afterwards) in `crates/fond-store/src/vault/tests.rs` (verified: `a_restore_whose_rebuild_trips_the_guard_leaves_the_target_fresh` passes)
- [x] T007 [US2] Write a test that statements prepared after the guard ends are unrestricted: writes to authored tables succeed immediately after a rebuild (FR-006, second half) in `crates/fond-store/src/vault/tests.rs` (verified: `statements_after_a_rebuild_are_unrestricted` passes)

### Implementation for User Story 2

- [x] T008 [US2] Give `Vault` a shared projection mode (`Arc<AtomicBool>`, data-model.md Projection mode `Open` by default) and install the single authorizer in `Vault::open_keyed` and `Vault::open_in_memory_for_tests`, whose callback returns `Allow` when Open and applies `projection_only` otherwise, in `crates/fond-store/src/vault/mod.rs` (verified: `Vault.projection_only` set by `projection::install_authorizer` in both open paths; `cargo test -p fond-store --lib vault::` 113 passed)
- [x] T009 [US2] Replace `ProjectionGuard::install(&Connection)` with `Vault::projection_guard(&self)` per [contracts/projection-guard.md](contracts/projection-guard.md) (revised 2026-12-16): refuse when already active, flush the statement cache, switch the mode on, and redefine the sentinel SQL function registered at open (expiring every prepared statement; `SQLITE_BUSY` when one is running → switch back and fail); on `Drop` switch off, flush, and redefine again; keep `projection_only`'s rules unchanged; enable `rusqlite`'s `functions` feature; update `tests_support::guard` to take the vault, in `crates/fond-store/src/vault/projection.rs` and `crates/fond-store/Cargo.toml` (verified: `Vault::projection_guard` and `Drop` per the revised contract; `functions` feature enabled; no `unsafe`; `tests_support` removed)
- [x] T010 [US2] Change `rebuild_projections_in` to take the vault and the open transaction, take the guard at the same points as today (after `unchecked_transaction`, dropped after commit), and update its only caller in `restore_snapshot`, in `crates/fond-store/src/vault/projection.rs` and `crates/fond-store/src/vault/snapshot.rs` (verified: `rebuild_projections_in(self, &tx, …)` in `restore_snapshot`)
- [x] T011 [US2] Adapt `the_rebuild_guard_denies_writes_outside_the_projection` to the new helper without changing its cases, and make T004–T007 pass: `cargo test -p fond-store vault::`, then `source apple/scripts/sqlcipher-env.sh` and `cargo test -p fond-store -p fond-ffi --features sqlcipher`, and `cargo clippy` for both, in `crates/fond-store/src/vault/tests.rs` (verified 2026-12-16 on `rusqlite 0.39`: `cargo fmt --all --check` clean; gating clippy clean, `cargo test` 938 passed; SQLCipher clippy clean, `cargo test -p fond-store -p fond-ffi --features sqlcipher` 495 passed)
- [x] T012 [P] [US2] Describe the install-once guard and the statement expiry on each switch in the "Projections" section of `docs/vault-format-v1.md` (verified: `docs/vault-format-v1.md` Projections rewritten; markdownlint 0 issues)

**Checkpoint**: PR 1 is complete on `rusqlite 0.39`; the guard no longer depends on `set_authorizer` taking `&self`

---

## Phase 4: User Story 1 - The library runs on a database engine with no known vulnerability (Priority: P1) PR 2

**Goal**: `rusqlite 0.42` with SQLite 3.54.1 and SQLCipher 4.20.0 on CommonCrypto, with tests that fail below the
fixed versions.

**Independent Test**: engine tests report the fixed versions in both builds, and `cargo audit` lists neither
advisory (quickstart §2).

### Tests for User Story 1

- [x] T013 [P] [US1] Assert the plain build's `sqlite_version >= 3.54.0` (data-model.md Storage engine.sqlite_version) in `crates/fond-store/tests/cipher_guard.rs`. Evidence: fails on SQLite 3.51.3 before T017 ("SQLite 3.51.3 is affected by CVE-2026-119375 (#219)"), passes on 3.54.1.
- [x] T014 [P] [US1] Assert `cipher_version >= 4.20.0`, `sqlite_version >= 3.54.0`, and `cipher_provider == "commoncrypto"` (data-model.md Storage engine.cipher_version, Storage engine.sqlite_version, Storage engine.cipher_provider) in `crates/fond-store/tests/sqlcipher_vault.rs`. Evidence: `engine_is_sqlcipher_on_the_shipped_provider` passes on "4.20.0 community", SQLite 3.54.1, `commoncrypto`.
- [x] T015 [P] [US1] Add the same floors to `storage_engine_reports_the_linked_sqlite` (data-model.md Storage engine.sqlite_version, Storage engine.cipher_version, Storage engine.cipher_provider) in `crates/fond-ffi/tests/client.rs`. Evidence: included in the gating run (938 passed) and the SQLCipher run (495 passed).
- [x] T016 [P] [US1] Add the same floors to `AppStorageEngineTests` (data-model.md Storage engine.cipher_version, Storage engine.sqlite_version, Storage engine.cipher_provider) in `apple/FondApp/Tests/FondTests/LibraryModelTests.swift`. Evidence: `testTheEngineIsPastCVE2026119375` passes on macOS and the iOS Simulator.

### Implementation for User Story 1

- [x] T017 [US1] Set `rusqlite = { version = "0.42", … }` and run `cargo update -p rusqlite` and `cargo update -p refinery-core`; confirm `Cargo.lock` holds `rusqlite 0.42.x`, `libsqlite3-sys 0.40.x`, `refinery-core 0.10.2` or later, and `sqlcipher-src 420.x` (research R1), in `Cargo.toml` and `Cargo.lock`. Evidence: `Cargo.lock` holds rusqlite 0.42.0, libsqlite3-sys 0.40.0, refinery 0.10.0, refinery-core 0.10.2, sqlcipher-src 420.0.0+sqlcipher-4.20.0-sqlite-3.54.1.
- [x] T018 [US1] Run the gating checks and the SQLCipher checks from quickstart §2 and fix any break; expected none beyond the guard (research R2); keep T013–T015 green. Evidence: fmt clean; gating clippy clean, 938 passed; SQLCipher clippy clean, 495 passed; no source change needed beyond PR 1.
- [x] T019 [US1] Prove FR-004 by temporarily raising one floor in each of T013 and T014 above the linked version, seeing the test fail, and restoring it; record the output in the plan, in `crates/fond-store/tests/cipher_guard.rs` and `crates/fond-store/tests/sqlcipher_vault.rs`. Evidence: plan Verification FR-004 (3 raised floors each failed; restored and passing).
- [x] T020 [P] [US1] Update the comment that says changing the OpenSSL variables doesn't trigger a rebuild (`libsqlite3-sys 0.40` now reruns its build script on them, research R3) in `apple/scripts/sqlcipher-env.sh`. Evidence: libsqlite3-sys 0.40 `build.rs` `env()` prints `rerun-if-env-changed` for each OpenSSL variable and its target-prefixed form; comment rewritten.
- [x] T021 [US1] Run `ARCHS=arm64 apple/build-xcframework.sh` and confirm every slice prints "SQLCipher on CommonCrypto, no OpenSSL" (FR-003), then `xcodegen generate` in `apple/FondApp`; record the output. Evidence: "✓ arm64: SQLCipher on CommonCrypto, no OpenSSL" for ios, ios-sim, macos; `xcodegen generate` created the project.
- [x] T022 [US1] Run `cargo audit` and confirm neither RUSTSEC-2026-0459 nor RUSTSEC-2026-0502 appears and no ignore entries exist (FR-010); record the output in `specs/002-sqlite-security-upgrade/plan.md`. Evidence: plan Verification FR-010.

**Checkpoint**: the engine is fixed in both builds

---

## Phase 5: User Story 3 - Everything the owner already has keeps working (Priority: P2)

**Goal**: data from the current build opens and restores unchanged; all tests and timings hold.

**Independent Test**: quickstart §3 and §4.

- [x] T023 [US3] Run `compat_fixture_read` (T003) against the fixture written on `rusqlite 0.39`: the vault opens with its key, the snapshot restores, and every authored row matches (FR-008), in `crates/fond-store/tests/sqlcipher_vault.rs`. Evidence: `compat_fixture_read` passes on SQLCipher 4.20.0 against the fixture written on 4.10.0 / SQLite 3.50.4.
- [x] T024 [US3] Run `cargo test -p fond-store --test sync_v1_vectors`, the vault snapshot and export round-trip tests (`cargo test -p fond-store vault::`), and the CLI and dormant crates (`cargo clippy -p fond -p fond-web -p fond-voice -- -D warnings`, `cargo test -p fond -p fond-web -p fond-voice`) to cover both migration sets (FR-009). Evidence: sync_v1_vectors 9 passed; `vault::` 113 passed; fond, fond-web, fond-voice clippy clean, 219 tests passed.
- [x] T025 [US3] Run the `Fond` scheme on macOS and on an iOS Simulator no other project is using (quickstart §3), including `PlaintextAtRestTests` and `AppStorageEngineTests`. Evidence: `Fond` scheme 131 tests, 1 skipped, 0 failures on macOS and the iPhone 17 Pro Max Simulator; PlaintextAtRestTests and AppStorageEngineTests pass.
- [x] T026 [US3] Run `LibraryPerformanceTests` on the same Mac as T001 and compare each warm median: under 100 ms and at most 120% of the T001 number (SC-005); record both in `specs/002-sqlite-security-upgrade/plan.md`. Evidence: plan Verification SC-005 (largest ratio 114%, all < 100 ms).

**Checkpoint**: PR 2's checks are green

---

## Phase 6: User Story 4 - Engine updates are proposed again (Priority: P3)

**Goal**: Dependabot proposes database-binding updates again.

**Independent Test**: the config has no `rusqlite` ignore.

- [x] T027 [US4] Remove the `rusqlite >= 0.40` ignore and its comment (FR-011) from `.github/dependabot.yml`. Evidence: `.github/dependabot.yml` has no `ignore` block.

---

## Phase 7: Polish & Cross-Cutting Concerns

- [x] T028 [P] Add a Security entry to the Unreleased section ("The app and the developer CLI now bundle SQLite 3.54.1 and SQLCipher 4.20.0, fixing CVE-2026-119375", #219) in `CHANGELOG.md`. Evidence: `CHANGELOG.md` Unreleased ▸ Security, first entry.
- [x] T029 Run `cargo fmt --all --check`, gating `cargo clippy -- -D warnings`, the SQLCipher clippy, and `npx markdownlint-cli2 "**/*.md"`; fix what they report. Evidence: fmt clean, both clippy runs clean (T018), markdownlint 0 issues in 113 files.

---

## Dependencies & Execution Order

### Phase Dependencies

- **Setup (Phase 1)**: none; T001–T003 must run on `rusqlite 0.39`, before T017
- **US2 (Phase 3)**: after Setup; blocks US1
- **US1 (Phase 4)**: after US2 (the upgrade doesn't compile until the guard is reworked)
- **US3 (Phase 5)**: after US1; T023 needs T003's fixture, T026 needs T001's numbers
- **US4 (Phase 6)**: after US1–US3 (FR-011 applies once FR-001–FR-010 hold)
- **Polish (Phase 7)**: after the stories

### Within Each Story

- Tests first; they fail before implementation (T004–T007 fail on today's guard only where they test new rules,
  like re-authorizing an earlier statement and nesting)
- `fond-store` tests use the vault's own test file, so T004–T007 run in ID order

### Parallel Opportunities

- Setup: T002 and T003 alongside T001
- US2: T012 (docs) alongside T008–T011
- US1: T013–T016 together; T020 alongside T017–T019

## Parallel Example: User Story 1

```text
Task: "Plain SQLite floor in crates/fond-store/tests/cipher_guard.rs"
Task: "SQLCipher floors in crates/fond-store/tests/sqlcipher_vault.rs"
Task: "FFI floors in crates/fond-ffi/tests/client.rs"
Task: "App floors in apple/FondApp/Tests/FondTests/LibraryModelTests.swift"
```

## Implementation Strategy

### Delivery as two PRs (D3-A)

- **PR 1** (behavior identical, `rusqlite 0.39`): T003 (fixture test, written but run only against the old build),
  T004–T012, the US2 rows of TV01
- **PR 2** (the upgrade): T013–T029, TV01 remaining rows, TV02, TV03
- T001 and T002 run before PR 1 and their numbers travel in the plan

### MVP

PR 1 alone changes nothing visible and is safe to merge; PR 2 closes #219.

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

## Phase 8: Verification and documentation

- [x] TV01 Fill the plan's Verification table with each command, result, and evidence in `specs/002-sqlite-security-upgrade/plan.md`. Evidence: every row in the plan Verification table is filled.
- [x] TV02 Update directly related documentation and the changelog's Unreleased section (T012, T020, T028) in `docs/vault-format-v1.md`, `apple/scripts/sqlcipher-env.sh`, and `CHANGELOG.md`. Evidence: `docs/vault-format-v1.md` (T012), `apple/scripts/sqlcipher-env.sh` (T020), `CHANGELOG.md` (T028).
- [x] TV03 Update the release contract or issue checklists only as far as the evidence supports (#219's acceptance boxes and its stale "blocked by refinery" text, only with maintainer authorization for issue edits). Evidence: 2026-12-16, with the maintainer's authorization, #219's title and stale refinery blocker are updated and a Plan and Status section added; its acceptance boxes stay unticked until the upgrade merges (verified only on the local tree); no release-contract change needed
