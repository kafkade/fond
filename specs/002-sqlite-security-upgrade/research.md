# Research: Upgrade bundled SQLite and SQLCipher past CVE-2026-119375

Phase 0 for [plan.md](plan.md). Evidence was gathered on 2026-12-16 in a scratch copy of the workspace at
`/tmp/fond-219-scratch` (no repository files changed); commands and results are quoted.

## R1. Which bindings release, and does the migration runner allow it (D2: A)

- **Decision**: `rusqlite 0.42` (workspace `Cargo.toml`), resolved with `refinery-core 0.10.2`;
  `refinery` stays at `0.10` (0.10.0).
- **Evidence**: in the scratch copy, changing `rusqlite = "0.39"` to `"0.42"` and running
  `cargo update -p rusqlite` and `cargo update -p refinery-core` resolved `rusqlite 0.42.0`,
  `libsqlite3-sys 0.40.0`, `refinery 0.10.0`, `refinery-core 0.10.2`, and
  `sqlcipher-src 420.0.0+sqlcipher-4.20.0-sqlite-3.54.1-libtomcrypt-1.18.2`. `refinery-core 0.10.2` allows
  `rusqlite >= 0.23, <= 0.43` (upstream `rust-db/refinery#465`; docs.rs manifest). It needs Rust 1.92; local is
  1.100.1 and CI uses `dtolnay/rust-toolchain@stable` (`.github/workflows/validate.yml`).
- **Rationale**: the only release line that fixes both advisories (RUSTSEC-2026-0459 for the plain build,
  RUSTSEC-2026-0502 for SQLCipher); the migration runner no longer blocks it, so #219's "blocked" premise and the
  embedded-runner option are obsolete.
- **Alternatives**: `rusqlite 0.41` (fixes only the plain build; the app ships SQLCipher); patching the
  amalgamation (`[patch]`; last resort, rejected in the spec's Out of scope).

## R2. What the upgrade breaks

- **Decision**: only the projection guard needs code changes; everything else builds and passes unchanged.
- **Evidence** (scratch copy, the guard's two authorizer calls stubbed out):
  - `cargo check` for all eight active packages `--all-targets`: no errors (only the existing
    unused-dependency warnings).
  - `source apple/scripts/sqlcipher-env.sh` then `cargo check -p fond-store -p fond-ffi --features sqlcipher
    --all-targets`: no errors.
  - `cargo test -p fond-store -p fond-ffi --features sqlcipher`: 350 passed, 1 failed, the failure being
    `vault::tests::the_rebuild_guard_denies_writes_outside_the_projection` (expected: the guard was stubbed).
  - Plain `cargo test` of the active packages: 687 passed, 1 failed (the same guard test; the run stops at that
    crate, so later crates were not run in this check).
  - Unstubbed, the only errors are E0596 at `crates/fond-store/src/vault/projection.rs:268` and `:276`
    (`Connection::authorizer` takes `&mut self` since 0.41; the guard holds `&Connection`).
- **Other 0.41/0.42 changes checked** (research notes, source inspection): `column_names()`/`columns()`
  return iterators (unused in fond); `ZeroBlob` is `u64` (fond uses SQL `zeroblob(?)`); pragma-name
  validation (fond's `pragma_update` of `temp_store` in `crates/fond-store/src/db.rs` passes in the tests above);
  aggregate/window function `Send` bounds (no function registration in fond).

## R3. Engine versions and the Apple crypto provider

- **Decision**: keep `apple/scripts/sqlcipher-env.sh` and `apple/scripts/check-sqlcipher-linkage.sh`; update the
  env script's comment (0.40 now reruns its build script when the OpenSSL variables change); add version floors
  to the engine tests.
- **Evidence**: a scratch test printing `fond_store::probe_engine()` reported
  `sqlite=3.54.1 cipher=None` (plain) and `sqlite=3.54.1 cipher=Some("4.20.0 community")
  provider=Some("commoncrypto")` (sqlcipher feature, after sourcing the env script). `libsqlite3-sys 0.40.0`'s
  `build.rs` still selects CommonCrypto when host and target are Apple and no OpenSSL directory variables are
  set, and emits `rerun-if-env-changed` for them. `cargo audit` in the scratch copy reported no advisory for
  `libsqlite3-sys` or `sqlcipher-src`.
- **Not yet run**: `ARCHS=arm64 apple/build-xcframework.sh` and the linkage check on the upgraded graph; the app
  suites on the upgraded engine. These are implementation checks (plan Verification).

## R4. Installing the projection guard under the new bindings (D1: A)

- **Decision**: install one authorizer when the vault opens (`Vault::open_keyed`, where the connection is still
  owned mutably) whose callback reads a per-vault mode shared with the vault (`Arc<AtomicBool>`, off by default:
  allow everything). `ProjectionGuard` becomes an RAII toggle owned by the vault: on entry it flushes the
  statement cache, **fails closed** unless the connection has no live prepared statements, and switches the
  mode on; on drop it switches the mode off and flushes again. Nested guards are refused.
  `rebuild_projections_in` takes the vault (it is only called from `Vault::restore_snapshot`), not a bare
  connection.
- **Why the live-statement check is needed (FR-006)**: SQLite runs the authorizer only when a statement is
  prepared. Today the guard calls `sqlite3_set_authorizer`, and SQLite expires every prepared statement whenever
  a callback is installed (`libsqlite3-sys-0.37.0/sqlite3/sqlite3.c`, in `sqlite3_set_authorizer`:
  `if( db->xAuth ) sqlite3ExpirePreparedStatements(db, 1);`), so statements prepared earlier are re-prepared, and
  re-authorized, before they run again. Flipping a flag does not expire anything, so a statement prepared before
  the switch would run with its old authorization. The vault never keeps statements across calls (every vault
  query uses `prepare`/`query_row`/`execute`; `prepare_cached` appears only in the CLI's `repo.rs`), and the two
  guarded call sites hold none when the guard starts (`rebuild_projections`: right after
  `unchecked_transaction`; `restore_snapshot`: after `execute`/`query_row` calls that finalize their statements).
  The check turns that invariant into a runtime guarantee: after flushing the cache, `sqlite3_next_stmt(db,
  NULL)` must return NULL, or the rebuild fails with a database error (`StoreError::Database`, as a denied write does today) and nothing is
  written.
- **Safety of the raw call**: one `unsafe` block calling `rusqlite::ffi::sqlite3_next_stmt(conn.handle(),
  null_mut())`, read-only, on the connection's owner thread, with a `SAFETY:` comment, following the precedent
  in `crates/fond-store/src/cipher.rs` (`attach_key`, `sqlite3_key_v2`). No pointer is dereferenced.
- **Callback cost**: the authorizer runs once per statement prepare; in the off mode it returns `Allow`
  immediately. The N-09 performance test (3,000 recipes, 500 pantry items) measures any effect.
- **Alternatives**: (B) a mutable path through `Vault` and the FFI handle (`Ctx { db: &T }` in
  `crates/fond-ffi/src/handle.rs`), plus restructuring snapshot restore so the authorizer is installed before
  its `unchecked_transaction` (a `Transaction` dereferences only to `&Connection`); larger blast radius.
  (C) `RefCell<Connection>` inside `Vault`: every `conn()` caller changes, and nested borrows can panic at run
  time. (D) re-calling `sqlite3_set_authorizer` through raw FFI on each toggle to get SQLite's expiry: bypasses
  rusqlite's ownership of the boxed callback, so it could free or leak it; rejected.

**Revision (2026-12-16, implementation; see plan Revisions):** the live-statement check above is replaced.
FTS5 keeps prepared statements on its shadow tables (a probe listed six after a projection write and a search),
so it would refuse every rebuild. Each switch instead redefines a sentinel SQL function registered at open:
SQLite expires every prepared statement when a user function is redefined, or returns `SQLITE_BUSY` if one is
running (`sqlite3CreateFunc` in the amalgamation), which restores the re-authorization the old
`set_authorizer` call gave, with no `unsafe` code.

## R5. Tests that prove the new guard (SC-003)

- **Decision**: keep `the_rebuild_guard_denies_writes_outside_the_projection` (trigger write, ten denied
  statements, authored fingerprint) and add:
  - a statement prepared before the guard, kept alive, and run during it is re-authorized and denied when it
    writes an authored table (directly or through a trigger on a projection table);
  - a rebuild started while a statement is running fails and writes nothing;
  - the guard inside `restore_snapshot`: a restore whose projection rebuild would trip a trigger fails and
    leaves the target fresh;
  - exit paths: after a cancelled rebuild, an error, and a panic inside the guarded closure (caught in the
    test), the mode is off and ordinary writes succeed;
  - nesting: a guard requested while one is active is refused;
  - ordinary statements prepared after the guard ends are unrestricted (writes to authored tables succeed).
- **Rationale**: these map one-to-one to the spec's User Story 2 scenarios and FR-005–FR-007.

## R6. Delivery (D3: A)

- **Decision**: two PRs. PR 1 refactors the guard on `rusqlite 0.39` (the authorizer is installed once at open
  and toggled; `set_authorizer` still takes `&self` there, but the design no longer depends on it), with all
  R5 tests; behavior is identical. PR 2 upgrades `rusqlite`/`refinery-core`, adds the engine version floors,
  removes the Dependabot ignore, updates the env-script comment, and records the audit.
- **Rationale**: the security boundary changes in a PR whose only risk is that change; the upgrade PR is then
  mechanical and easy to bisect.
