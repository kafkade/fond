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

**Performance Goals**: no refresh step longer than about 15 ms of work (25 ms measured, with margin), so every list, search, and action stays within N-09's 100 ms while a refresh runs; the whole refresh of 3,000 recipes within a few seconds on the owner's devices (SC-002)

**Constraints**: offline (N-03); nothing outside SQLCipher (N-02); cancellation on lock and restore (N-08); no format, migration, or sync change; authored rows never written (ADR-024 D-04, ADR-026)

**Scale/Scope**: ≤ ~3,000 recipes; 1 constant, 3 vault methods, 1 FFI method, a change to snapshot restore, 1 golden-file test, a few lines in `LibraryModel`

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
| FR-001 | `cargo test -p fond-store vault::` (the key is written by the last step and by restore; read by status) | Pending | |
| FR-002 | Same: status `Due` for a missing key with recipes and for an older key; refresh writes the key | Pending | |
| FR-003 | Same: a new, empty library is marked current; restore writes the key; import and join leave it current | Pending | |
| FR-004 | Fingerprint every non-projection table and the outbox before and after a refresh (`vault::`; FFI test) | Pending | |
| FR-005 | `LibraryPerformanceTests`: longest step and list, search, and edit actions during a refresh on the N-09 library | Pending | |
| FR-006 | `cargo test -p fond-ffi --features sqlcipher --test projection_refresh`: relock between steps leaves whole recipes and the refresh due; `ProjectionRefreshTests` relock case | Pending | |
| FR-007 | FFI test: edit, add, delete, and restore recipes between steps; final rows equal a full rebuild | Pending | |
| FR-008 | `ProjectionRefreshTests`: the list and an active search show refreshed results after attach | Pending | |
| FR-009 | `cargo test -p fond-store --test projection_golden`, and a deliberate output change failing it | Pending | |
| FR-010 | `vault::`: a key above the constant is `Newer` and never refreshed | Pending | |
| FR-011 | Review: the refresh logs nothing; errors carry no text; `PlaintextAtRestTests` unchanged | Pending | |
| SC-001 | FFI test: after a refresh of a stale fixture library, every fixture query returns what a full rebuild returns | Pending | |
| SC-002 | `LibraryPerformanceTests` (Simulator, macOS); quickstart §3 on owner devices | Pending | |
| SC-003 | As FR-004 | Pending | |
| SC-004 | As FR-006, repeated across step boundaries | Pending | |
| SC-005 | `vault::` and `ProjectionRefreshTests`: a second attach, and restored, imported, joined, and new libraries, run no rebuild | Pending | |
| SC-006 | As FR-009 | Pending | |

## Revisions

- 2026-12-31 (planning; **accepted by the maintainer with the plan**): the refresh runs as small steps instead of one rebuild
  (research R1–R2). FR-006 should then read: "Each recipe's stored data MUST be replaced whole. Locking, quitting,
  termination, a replaced library, or a failure MUST leave every recipe with complete stored data from one reading
  or the other, and the refresh still due; the next unlock MUST run it again." SC-004 is unchanged. Recorded in the spec.

## Approval

| Date | Gate | Decision |
| --- | --- | --- |
| 2026-12-31 | Plan | Accepted by the maintainer, with the FR-006 revision |
