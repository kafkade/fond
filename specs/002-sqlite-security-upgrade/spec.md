# Feature Specification: Upgrade bundled SQLite and SQLCipher past CVE-2026-119375

**Feature Branch**: `002-sqlite-security-upgrade`

**Created**: 2026-12-16

**Status**: Accepted

**Input**: User description: "#219" (security(store): bundled SQLite/SQLCipher CVE-2026-119375; upgrade blocked by refinery's rusqlite cap)

## User Scenarios & Testing *(mandatory)*

### User Story 1 - The library runs on a database engine with no known vulnerability (Priority: P1)

The owner's encrypted library on iPhone and Mac, and the developer CLI's home, run on database engine versions
that are not affected by CVE-2026-119375, so a crafted database-and-journal pair can never make fond return
uninitialized memory. The owner sees no change in how fond works.

**Why this priority**: the release gate allows no open security issue (release contract, "Release is ready
when", item 5), and every other feature depends on the storage engine.

**Independent Test**: on each build (the app's encrypted build on iPhone and Mac, and the plain build used by
the CLI and tests), fond reports its engine versions, and they are at or above the fixed versions; the
dependency audit reports neither advisory.

**Acceptance Scenarios**:

1. **Given** the app's encrypted build on iPhone or Mac, **When** fond reports its storage engine, **Then** it
   reports SQLCipher 4.20.0 or later on SQLite 3.54.0 or later, using the Apple system crypto provider.
2. **Given** the plain build, **When** fond reports its storage engine, **Then** it reports SQLite 3.54.0 or later.
3. **Given** the dependency graph after the change, **When** the dependency audit runs, **Then** it reports
   neither RUSTSEC-2026-0459 nor RUSTSEC-2026-0502, with no ignore entries for them.

---

### User Story 2 - Rebuilding search never touches authored data (Priority: P1)

When fond rebuilds its search and browse projections, on its own or while restoring a backup, it can still
write only the projection rows: any attempt to change a recipe, photo, note, rating, cook log, pantry item,
or other authored row during the rebuild is refused and the rebuild fails without changing anything. The
upgrade changes how the engine lets fond install that restriction, so the restriction must be re-established,
not lost.

**Why this priority**: the restriction is a data-ownership safeguard (AGENTS.md principle 2: projections never
modify authored data). Losing it silently would be worse than the vulnerability.

**Independent Test**: the existing guard tests (a trigger that tries to write an authored table from a
projection insert, direct denied operations, and fingerprints of every non-projection table before and after a
rebuild) pass after the upgrade, for both the standalone rebuild and the rebuild inside a snapshot restore.

**Acceptance Scenarios**:

1. **Given** a vault with a trigger that would write an authored table when a projection row is inserted,
   **When** projections are rebuilt, **Then** the rebuild fails, nothing is written, and the previous projection
   is kept.
2. **Given** a snapshot restore in progress, **When** it rebuilds projections before committing, **Then** the same
   restriction applies, and a denied write fails the whole restore with nothing written.
3. **Given** a rebuild that is cancelled, fails, or ends by an internal error, **When** it ends, **Then** later
   ordinary writes (adding a recipe, editing a pantry item) work normally, and no write made after the rebuild
   ends runs under the restriction or bypasses it.
4. **Given** database statements that fond prepared before a rebuild started, **When** the rebuild runs, **Then**
   none of them can write outside the projection rows during it.

---

### User Story 3 - Everything the owner already has keeps working (Priority: P2)

Libraries, backups, and exports made before the upgrade open, restore, and read exactly as before, and the app
keeps its speed. Nothing on disk changes format.

**Why this priority**: the owner dogfoods real data; an engine upgrade must be invisible.

**Independent Test**: open a vault created by the current build with the upgraded build and compare every
row; restore a snapshot written by the current build; run the snapshot, export, and sync test vectors and the
responsiveness test.

**Acceptance Scenarios**:

1. **Given** a vault written by the current release, **When** the upgraded build opens it, **Then** it opens with
   the same key, needs no migration beyond the ones it already has, and every authored row reads back unchanged.
2. **Given** a snapshot written by the current release, **When** the upgraded build restores it, **Then** the
   restored library equals the original.
3. **Given** a library of 3,000 recipes, **When** the owner browses, searches, and opens recipes, **Then** every
   action still completes within the responsiveness budget (N-09).
4. **Given** the developer CLI's home, **When** the upgraded CLI opens it, **Then** its migrations apply as before.

---

### User Story 4 - Engine updates are proposed again (Priority: P3)

Automated dependency updates stop holding back the database bindings, so future engine fixes arrive as
ordinary update proposals instead of being silently skipped.

**Why this priority**: keeps the fix from going stale; low effort once stories 1–3 land.

**Independent Test**: the dependency-update configuration has no hold on the database bindings, and the
next scheduled update run can propose newer versions.

**Acceptance Scenarios**:

1. **Given** the change is complete, **When** the dependency-update configuration is read, **Then** it no longer
   ignores the database bindings, and the comment that explained the hold is gone.

---

### Edge Cases

- A rebuild is interrupted by relock or app termination: the transaction rolls back, the previous projection
  stays, and the next unlock writes normally.
- A rebuild is requested while another vault operation is queued: operations stay serialized on the vault's
  owner; the restriction covers only the rebuild.
- The encrypted build is produced on a machine where a crypto-library environment variable is set: the build
  must still use the Apple provider or fail its linkage check, never silently switch.
- A vault opened by an older build after the upgraded build has written to it: the on-disk format is unchanged,
  so it opens (no downgrade barrier is introduced).
- The engine's newer validation of setting names refuses a setting fond uses: opening must fail clearly in
  tests rather than at the owner's first launch.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: The plain build MUST bundle SQLite 3.54.0 or later.
- **FR-002**: The encrypted build MUST bundle SQLCipher 4.20.0 or later, built on SQLite 3.54.0 or later.
- **FR-003**: The encrypted build MUST keep using the Apple system crypto provider, with no other crypto
  library linked, on every Apple slice (iPhone, iPhone Simulator, Mac).
- **FR-004**: fond MUST report the linked engine versions and crypto provider, and tests MUST fail when they are
  below the versions in FR-001 and FR-002 or the provider differs from FR-003.
- **FR-005**: While projections are rebuilt (on their own or inside a snapshot restore), fond MUST refuse every
  write outside the projection rows, including writes made by triggers, schema changes, attaching other
  databases, temporary-schema writes, and settings other than the read-only one search needs.
- **FR-006**: No database statement prepared before a rebuild starts MUST be able to write outside the projection
  rows while the rebuild runs, and no statement prepared during it MUST keep the restriction afterwards.
- **FR-007**: The restriction MUST end on every exit from a rebuild (success, error, cancellation, or internal
  failure), and only the rebuild MUST run under it.
- **FR-008**: Vaults, snapshots, open exports, and sync records written by the current build MUST open, restore,
  or verify unchanged; their formats and versions MUST NOT change.
- **FR-009**: The vault's and the CLI home's schema migrations MUST keep applying with their existing history.
- **FR-010**: The dependency audit MUST report neither RUSTSEC-2026-0459 nor RUSTSEC-2026-0502 for the shipped
  dependency graph, with no ignore entries for them.
- **FR-011**: The dependency-update configuration MUST NOT hold back the database bindings once FR-001–FR-010 hold.
- **FR-012**: Browse, search, recipe, and pantry actions MUST stay within the responsiveness budget (N-09).

### Key Entities

- **Storage engine**: the database library fond links (SQLite, or SQLCipher on SQLite in the encrypted build)
  with its version and crypto provider, as fond reports them.
- **Projection restriction**: the rule, active only during a projection rebuild, that permits writes to
  projection rows and refuses all others.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: On iPhone and Mac, the app reports SQLCipher ≥ 4.20.0 on SQLite ≥ 3.54.0 with the Apple provider;
  the plain build reports SQLite ≥ 3.54.0.
- **SC-002**: The dependency audit finds 0 occurrences of RUSTSEC-2026-0459 and RUSTSEC-2026-0502.
- **SC-003**: Every projection-restriction case (trigger write, denied operations, earlier-prepared statements,
  cancel, error, restore) is refused, and the fingerprints of all non-projection tables are identical before and
  after each rebuild: 100% of cases.
- **SC-004**: 100% of existing tests pass, including the byte-exact snapshot and sync test vectors and the
  plaintext-at-rest scan.
- **SC-005**: The responsiveness measurements (N-09: 3,000 recipes, 500 pantry items) stay under 100 ms, with no
  measured action more than 20% slower than before the upgrade on the same machine.

## Assumptions

- The fix lands as a dependency upgrade of the database bindings to the release that bundles the fixed engines
  (research found that the migration runner's latest release accepts it), not as a patched copy of the engine.
- The migration runner stays; replacing it is not needed for this fix.
- The upgrade's only breaking change that affects fond is how the projection restriction is installed; any other
  break found while building is fixed within this feature if it is small, or raised for the plan.
- The toolchain used locally and in CI (Rust 1.100) meets the newer releases' minimum.
- Other advisories the audit currently reports (`ctutils`, `h2`, `quinn-proto`) are tracked by the dependency
  audit issue (#200), not this one.

## Traceability *(mandatory)*

- **Release requirements**: release gate item 5 ("No open `security` issue"); N-02 (no plaintext at rest,
  which relies on SQLCipher); N-08 (FFI safety: the rebuild stays on the vault's owner thread); N-09
  (responsiveness); R-14 (backup and restore must keep working).
- **Issue**: #219 (follow-up of #171; held back in #251)
- **Related ADRs**: [ADR-019](../../docs/adr/019-encryption-at-rest.md) (encryption at rest),
  [ADR-024](../../docs/adr/024-iphone-mac-first-product-direction.md) (product direction),
  [ADR-025](../../docs/adr/025-sync-protocol-v1.md) (sync vectors must stay byte-exact)

## Current behavior and evidence *(mandatory)*

| Surface | Current behavior | Source |
| --- | --- | --- |
| Engine versions | Plain build: SQLite 3.51.3. Encrypted build: SQLCipher 4.10.0 on SQLite 3.50.4. Both affected by CVE-2026-119375 (issue text; not re-measured here) | `Cargo.toml` (`rusqlite = "0.39"`), `Cargo.lock` (`libsqlite3-sys 0.37.0`), #219 |
| Audit | `cargo audit` (2026-12-16) reports RUSTSEC-2026-0459 for `libsqlite3-sys 0.37.0`, plus unrelated advisories for `ctutils`, `h2`, `quinn-proto` | local run on `main` at 47d6a7c |
| Migration runner | `refinery 0.10` is required; `refinery-core 0.10.1` resolved with `rusqlite 0.41.1` in #251, and research reports `refinery-core 0.10.2` accepts up to 0.43 (unverified by a build here) | `Cargo.toml:61`, #251, session research notes |
| Projection restriction | Installed as a SQLite authorizer on a shared connection for the length of a rebuild, standalone or inside snapshot restore; the statement cache is flushed on entry and exit | `crates/fond-store/src/vault/projection.rs` (`ProjectionGuard`, `rebuild_projections`, `rebuild_projections_in`), `crates/fond-store/src/vault/snapshot.rs` (`restore_snapshot`), `docs/vault-format-v1.md` (projection rules) |
| Why the upgrade broke | Newer bindings require exclusive access to the connection to install an authorizer; the vault exposes only shared access, and vault jobs reach it through a shared reference | #251 CI (E0596 at `projection.rs:268`, `:276`), `crates/fond-ffi/src/handle.rs` (`Ctx { db: &T }`) |
| Restriction tests | A malicious trigger and direct denied operations are refused; non-projection tables are fingerprinted around a rebuild | `crates/fond-store/src/vault/tests.rs` (`the_rebuild_guard_denies_writes_outside_the_projection`) |
| Engine report | `probe_engine` reports SQLite version, SQLCipher version, and provider; tests assert the provider is CommonCrypto in the encrypted build | `crates/fond-store/src/cipher.rs:186`, `crates/fond-store/tests/sqlcipher_vault.rs`, `crates/fond-ffi/tests/client.rs` (`storage_engine_reports_the_linked_sqlite`) |
| Apple build | The build sanitizes crypto-library environment variables and checks each slice links SQLCipher on CommonCrypto with no OpenSSL | `apple/scripts/sqlcipher-env.sh`, `apple/build-xcframework.sh`, `apple/scripts/check-sqlcipher-linkage.sh` |
| Hold on updates | Dependabot ignores `rusqlite >= 0.40` with a comment pointing here | `.github/dependabot.yml` |
| Exposure today | The app opens only vault files it wrote; R-02 imports `.cook` files, not databases (no legacy migration, release contract R-02); snapshots carry no raw journal files | `docs/release-alpha.md` (R-02), `docs/snapshot-format-v1.md` |

## Data, security, and recovery *(mandatory)*

- **Persisted data and migrations**: Unchanged. No format, schema, or version changes; existing vault and CLI
  migrations run with their existing history. Vaults, snapshots, exports, and sync records from the current
  build must read unchanged (FR-008), verified by the existing vectors and a cross-build open test.
- **Encryption, keys, and secrets**: The vault stays encrypted with SQLCipher on the Apple provider under the
  same device-local key; the upgrade must not change key derivation, page format, or provider. A build that
  would link another provider fails its linkage check rather than shipping (FR-003). No plaintext fallback.
- **Interruption and recovery**: A rebuild or restore interrupted by relock, termination, or failure rolls back
  and keeps the previous state; the projection restriction ends on every exit path (FR-007), so the next
  ordinary write is unaffected.
- **Privacy**: Unchanged. No new logs, network requests, or exported data; engine versions in reports and tests
  carry no user data.

## Out of scope

- Other advisories in the audit (`ctutils`, `h2`, `quinn-proto`): the dependency audit issue (#200).
- Replacing the migration runner with an embedded one.
- Patching the engine source or backporting the fix.
- Any change to the vault, snapshot, export, or sync formats.
- The CLI's features or behavior beyond keeping its migrations working.

## Decisions

### D1: How the projection restriction is installed under the new bindings

- **Options**: A: install the restriction once when the vault opens and switch it on only for the length of
  each rebuild; the vault and its jobs keep their shared access. B: give rebuilds exclusive access to the
  connection (a mutable path through the vault and its job runner), and restructure snapshot restore so the
  restriction is installed before its transaction starts. C: wrap the connection so shared holders can borrow
  it exclusively when needed.
- **Recommendation**: A. It keeps every existing call path, covers rebuilds inside a restore without
  restructuring it, and installs the restriction in one place. Its risk is the engine checking permissions when a
  statement is prepared rather than when it runs, so FR-006 is the condition of choosing it: the plan must show
  that statements prepared before the switch cannot write during a rebuild (for example by flushing cached
  statements on both transitions and testing it). B changes the vault's job runner and restore (larger blast
  radius); C changes every connection access and can fail at run time on nested borrows.
- **Status**: Decided (2026-12-16): option A

### D2: Which bindings release to target

- **Options**: A: the release that bundles both fixed engines (SQLite 3.54.1, SQLCipher 4.20.0), fixing both
  advisories at once. B: the earlier release that fixes the plain build only, then a second upgrade for SQLCipher.
- **Recommendation**: A. The app ships the encrypted build, so B leaves the shipped engine vulnerable; both
  releases need the same restriction change, so doing it once is cheaper.
- **Status**: Decided (2026-12-16): option A

### D3: How the change is delivered

- **Options**: A: two PRs: first the restriction change on the current bindings (behavior identical, all guard
  tests green), then the upgrade with the engine checks, the audit, and removing the update hold. B: one PR.
- **Recommendation**: A. The security boundary changes in a PR whose only risk is that change, reviewed on its
  own; the upgrade PR is then mechanical and easy to bisect.
- **Status**: Decided (2026-12-16): option A

## Approval

| Date | Gate | Decision |
| --- | --- | --- |
| 2026-12-16 | Spec | Accepted by the maintainer with D1: A, D2: A, D3: A. Planning not yet started |
