# Implementation Plan: Upgrade bundled SQLite and SQLCipher past CVE-2026-119375

**Branch**: `002-sqlite-security-upgrade` | **Date**: 2026-12-16 | **Spec**: [spec.md](spec.md)

**Input**: Feature specification from `specs/002-sqlite-security-upgrade/spec.md` (Accepted 2026-12-16; D1: A,
D2: A, D3: A)

## Summary

Upgrade the database bindings to `rusqlite 0.42` (with `refinery-core 0.10.2`), which bundles SQLite 3.54.1 and
SQLCipher 4.20.0 and fixes RUSTSEC-2026-0459 and RUSTSEC-2026-0502. The only code the upgrade breaks is the
projection guard; per D1-A it is reworked so one authorizer is installed when the vault opens and a per-vault
mode switches it to projection-only for each rebuild, refusing to switch while any prepared statement exists
(this replaces SQLite's statement expiry that the old design relied on). Delivered as two PRs (D3-A): the guard
refactor on the current bindings, then the upgrade. Research ran the upgrade in a scratch copy: it resolves and
builds; with the guard stubbed every other test passes; the engine reports SQLite 3.54.1 and SQLCipher 4.20.0 on
CommonCrypto ([research.md](research.md)).

## Technical Context

**Language/Version**: Rust 1.100 (stable; `refinery-core 0.10.2` needs ≥ 1.92); Swift 5.9 app only for tests

**Primary Dependencies**: `rusqlite` 0.39 → 0.42 (`bundled`, `column_decltype`, `bundled-sqlcipher` via the
`sqlcipher` feature), `libsqlite3-sys` 0.37 → 0.40, `refinery` 0.10 with `refinery-core` 0.10.1 → 0.10.2

**Storage**: SQLCipher vault (app), SQLite (CLI home); no schema or format change

**Testing**: `cargo test` (active crates; `--features sqlcipher` for `fond-store`, `fond-ffi`),
`cargo test -p fond-store --test sync_v1_vectors`, `cargo audit`, `apple/build-xcframework.sh` linkage checks,
`Fond` scheme XCTest on macOS and the iOS Simulator

**Target Platform**: iOS 26, macOS 26 (app); macOS and Linux (CLI and CI)

**Project Type**: Cargo workspace (library crates + FFI) consumed by a SwiftUI app

**Performance Goals**: N-09 unchanged: list, search, recipe, and pantry actions < 100 ms with 3,000 recipes and
500 pantry items; no measured action more than 20% slower than before (SC-005)

**Constraints**: no plaintext fallback; CommonCrypto only on Apple; no format change; the projection guard stays
a hard boundary; the `fond-ffi` UniFFI surface is unchanged

**Scale/Scope**: `crates/fond-store` (guard, open path, restore call, tests), workspace manifests, Apple build
script comment, Dependabot config, docs

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

| Principle (`AGENTS.md`) | Check | Result |
| --- | --- | --- |
| Local-first | No network, account, or telemetry added | Pass |
| Data ownership | Projections still never modify authored rows; the guard is kept and tested more strictly | Pass |
| Security and privacy | Engine CVE fixed; SQLCipher on CommonCrypto verified per slice; no plaintext fallback; one read-only FFI call documented | Pass |
| Family-shared | No schema change | Pass |
| Cooklang-native | Round-trip tests unchanged and run | Pass |
| iPhone + Mac first | App consumes the same FFI; dormant crates untouched beyond compiling | Pass |
| Spec-driven workflow | Spec and plan accepted; ADR-026 accepted | Pass |
| Git policy | No commits or branches by agents | Pass |
| CI / infrastructure | No job renamed, added, or removed; required check `CI` unchanged | Pass |

Re-check after Phase 1: unchanged; no violations, so Complexity Tracking is empty.

## Project Structure

### Documentation (this feature)

```text
specs/002-sqlite-security-upgrade/
├── spec.md
├── plan.md              # This file
├── research.md          # Phase 0
├── data-model.md        # Phase 1 (runtime state only)
├── quickstart.md        # Phase 1
├── contracts/
│   └── projection-guard.md
└── checklists/requirements.md
```

### Source Code (repository root)

```text
Cargo.toml                                   # PR 2: rusqlite 0.42
Cargo.lock                                   # PR 2: rusqlite, libsqlite3-sys, refinery-core, sqlcipher-src
.github/dependabot.yml                       # PR 2: remove the rusqlite ignore
apple/scripts/sqlcipher-env.sh               # PR 2: comment (0.40 reruns on OPENSSL_* changes)
crates/fond-store/src/vault/mod.rs           # PR 1: Vault holds the mode; open_keyed installs the authorizer
crates/fond-store/src/vault/projection.rs    # PR 1: ProjectionGuard toggles the mode; live-statement check
crates/fond-store/src/vault/snapshot.rs      # PR 1: rebuild_projections_in takes the vault
crates/fond-store/src/vault/tests.rs         # PR 1: guard tests (research R5)
crates/fond-store/tests/sqlcipher_vault.rs   # PR 2: SQLCipher ≥ 4.20.0, SQLite ≥ 3.54.0 floors
crates/fond-store/tests/cipher_guard.rs      # PR 2: plain SQLite ≥ 3.54.0 floor
crates/fond-ffi/tests/client.rs              # PR 2: storage_engine floors
apple/FondApp/Tests/FondTests/LibraryModelTests.swift   # PR 2: AppStorageEngineTests floors
docs/vault-format-v1.md                      # PR 1: projection guard description
docs/adr/026-projection-guard-install-once.md            # Accepted
CHANGELOG.md                                 # PR 2: Security entry
```

**Structure Decision**: all code changes are in `fond-store`; `fond-ffi` changes only in tests; the app changes
only in tests.

## Complexity Tracking

None.

## Architecture decisions

- [ADR-026](../../docs/adr/026-projection-guard-install-once.md) (Accepted): install the projection authorizer
  once per vault and toggle it per rebuild, expiring every prepared statement on each switch (Revisions) and
  refusing to switch while any statement is running.

## Data, security, and recovery design *(mandatory)*

- **Migrations and compatibility**: Unchanged formats. Existing vault and CLI migrations run under
  `refinery-core 0.10.2` with their existing history tables (`vault_schema_history`, refinery's default for the
  CLI); `cargo test` covers both migration sets, and quickstart §4 opens a vault and restores a snapshot written
  by the current build. Rollback is reverting PR 2: the on-disk format is unchanged, so an older build still
  opens a vault the newer one wrote.
- **Failure and interruption handling**: the guard's mode is in memory and reset by `Drop` on every exit,
  including unwinding (FFI jobs catch panics); the rebuild's transaction rolls back on error or cancel exactly as
  today. If a prepared statement is live when a rebuild starts, the rebuild fails before changing anything. On
  relock or termination the vault is reopened with the mode off.
- **Security boundaries**: the authorizer rule set is unchanged; the boundary's correctness now rests on the
  live-statement check (research R4) instead of SQLite's expiry, proven by the R5 tests. SQLCipher stays on
  CommonCrypto: `sqlcipher-env.sh` sanitizes OpenSSL variables and `check-sqlcipher-linkage.sh` fails any slice
  that links OpenSSL; the device key path (`sqlite3_key_v2`) is unchanged. No key, secret, or recipe content
  crosses a new boundary; the new FFI call reads a pointer and never dereferences it.
- **Unchanged guarantees**: vault, snapshot (`FONDSNP1`), open export, and sync (`FSE1`, `test-vectors/sync-v1`)
  bytes; the `fond-ffi` UniFFI surface; plaintext-at-rest behavior (N-02); the CLI's behavior.

## Verification *(mandatory)*

| Criterion | Command or procedure | Result | Evidence |
| --- | --- | --- | --- |
| FR-001 | `cargo test -p fond-store --test cipher_guard` asserts plain `sqlite_version >= 3.54.0` | Pass | 2026-12-16, `rusqlite 0.42.0`: linked SQLite 3.54.1; `guard_and_probe_report_plain_sqlite` passes (failed on 3.51.3 before the bump) |
| FR-002 | `cargo test -p fond-store --features sqlcipher --test sqlcipher_vault` asserts SQLCipher ≥ 4.20.0 on SQLite ≥ 3.54.0 | Pass | `engine_is_sqlcipher_on_the_shipped_provider` passes: "4.20.0 community" on SQLite 3.54.1, provider `commoncrypto` |
| FR-003 | `ARCHS=arm64 apple/build-xcframework.sh` (linkage check per slice) and `AppStorageEngineTests` on macOS and the iOS Simulator | Pass | xcframework: "✓ arm64: SQLCipher on CommonCrypto, no OpenSSL" for ios, ios-sim, and macos; `AppStorageEngineTests` (2 tests, including `testTheEngineIsPastCVE2026119375`) pass on macOS and the iPhone 17 Pro Max Simulator |
| FR-004 | The engine tests above fail below the floors (checked by temporarily raising a floor) | Pass | raising the plain floor to 3.99.0 failed with "SQLite 3.54.1 is affected by CVE-2026-119375 (#219)"; SQLCipher floors at 4.99.0 and 3.99.0 failed with "SQLCipher 4.20.0 community is affected…" and "SQLCipher's SQLite 3.54.1 is affected…"; all restored and passing |
| FR-005 | `cargo test -p fond-store vault::tests::the_rebuild_guard_denies_writes_outside_the_projection` and the restore-trigger test | Pass (0.39, 0.42) | both pass on 0.42 as well; `a_restore_whose_rebuild_trips_the_guard_leaves_the_target_fresh` |
| FR-006 | New tests (revised): a statement prepared before the guard and kept alive is re-authorized when it runs under it; a rebuild started while a statement runs fails and writes nothing | Pass (0.39, 0.42) | `a_statement_prepared_before_the_guard_is_reauthorized_when_it_runs`, `a_rebuild_started_while_a_statement_runs_fails_and_writes_nothing`, `statements_after_a_rebuild_are_unrestricted`; both of the first two fail without the sentinel redefinition |
| FR-007 | New tests: after cancel, error, and a caught panic the mode is off and an authored write succeeds; a nested guard is refused | Pass (0.39, 0.42) | `the_guard_ends_on_every_exit_and_never_nests` |
| FR-008 | `cargo test -p fond-store vault::` (snapshot and export round-trips), `cargo test -p fond-store --test sync_v1_vectors`, quickstart §4 | Pass | `compat_fixture_read` opens the vault written by SQLCipher 4.10.0 on SQLite 3.50.4 with its key, restores the snapshot, and matches every authored row; `vault::` 113 passed; `sync_v1_vectors` 9 passed |
| FR-009 | `cargo test` (vault and CLI migration tests) with `refinery-core 0.10.2` | Pass | `refinery-core 0.10.2`: gating `cargo test` 938 passed, SQLCipher 495 passed, `cargo test -p fond -p fond-web -p fond-voice` 219 passed; their clippy clean |
| FR-010 | `cargo audit` lists neither RUSTSEC-2026-0459 nor RUSTSEC-2026-0502; no ignore entries in `.cargo/audit.toml` (none exist) | Pass | Before (2026-12-16, `main`): RUSTSEC-2026-0459 for `libsqlite3-sys 0.37.0`. After: no SQLite advisory, neither ID listed; the only change against HEAD's `Cargo.lock` is RUSTSEC-2026-0459 removed (24 other advisories, all in unrelated crates and unchanged); no `.cargo/audit.toml` |
| FR-011 | `.github/dependabot.yml` has no `rusqlite` ignore | Pass | the `rusqlite >= 0.40` ignore and its comment are removed |
| FR-012 | `LibraryPerformanceTests` on macOS and the iOS Simulator | Pass | every warm median < 100 ms on macOS (largest list all 34.9 ms) and the iOS Simulator (largest list all 34.5 ms) |
| SC-001 | FR-001–FR-003 evidence on the app slices | Pass | FR-001–FR-003 rows |
| SC-002 | `cargo audit` output | Pass | FR-010 row |
| SC-003 | All R5 guard cases pass and authored fingerprints match | Pass | FR-005–FR-008 rows |
| SC-004 | Full gating `cargo test`, SQLCipher tests, sync vectors, and the `Fond` scheme on macOS and the iOS Simulator | Pass | FR-008 and FR-009 rows; `Fond` scheme: 131 tests, 1 skipped (iPhone-only design snapshots), 0 failures on macOS and on the iPhone 17 Pro Max Simulator |
| SC-005 | `LibraryPerformanceTests` warm medians before (PR 1 base) and after (PR 2) on the same Mac, each < 100 ms and ≤ 120% of before | Pass | Before (macOS, `rusqlite 0.39`, ms): list all 34.2, list by tag 11.1, list tags 0.2, search common 10.6, search common in tag 14.9, search rare 1.4, recipe detail 0.2, history 2.4, scale 0.1, thumbnail 0.3, pantry list 1.7, coverage 0.7, pantry action 0.2; reference workload 13.1. After (same Mac, `rusqlite 0.42`): 34.9, 12.0, 0.1, 10.6, 15.2, 1.5, 0.2, 2.4, 0.1, 0.2, 1.8, 0.8, 0.2; reference 13.5. Largest ratio is coverage at 114% (0.7 → 0.8 ms), all within 120% |

## Revisions

- **Accepted 2026-12-16 (implementation, T009; approved by the maintainer); D1-A unchanged:** the planned
  fail-closed check ("no prepared statement exists", `sqlite3_next_stmt`) cannot work: FTS5 keeps its own prepared
  statements on the `proj_fts_*` shadow tables after every projection write or search (a probe listed six of them
  after `populate` and a search), so every rebuild would be refused. Those cached statements are exactly what the
  guard must re-authorize: a statement prepared in the open mode carries any trigger it fires, compiled in at
  prepare time. The old guard got this from `sqlite3_set_authorizer`, which expires every prepared statement.
  Revision: on each switch (on and off) the guard flushes the statement cache, sets the mode, and redefines a
  sentinel SQL function registered at open (`Connection::create_scalar_function`, `&self` in 0.39 through 0.42).
  SQLite expires every prepared statement when an existing user function is redefined, or returns `SQLITE_BUSY`
  if any statement is mid-execution (amalgamation `sqlite3CreateFunc`: "If a function is being overridden ...
  and there are active VMs, then return SQLITE_BUSY ... allow the operation to continue but invalidate all
  precompiled statements"), so every statement is re-authorized under the new mode before it runs again, and a
  rebuild started while a statement is running fails closed with nothing written. No `unsafe` code is needed.
  The `fond-store` `rusqlite` features gain `functions`. ADR-026, research R4, the contract, and the data model
  are updated to match.

## Approval

| Date | Gate | Decision |
| --- | --- | --- |
| 2026-12-16 | Plan | Accepted by the maintainer. ADR-026 stays Proposed (not stated). Implementation not yet authorized |
| 2026-12-16 | Implementation | Authorized by the maintainer ("implement #219") |
| 2026-12-16 | Revision (sentinel guard) and ADR-026 | Accepted by the maintainer ("approve ADR-026 revision") |
