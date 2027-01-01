# Feature Specification: Refresh stored recipe data when the parser changes

**Feature Branch**: `006-projection-refresh`

**Created**: 2026-12-31

**Status**: Accepted

**Input**: User description: "#265 fix(store): refresh stored recipe data when the parser changes. When an update changes how recipes are parsed, recipes already in the library keep the search text and structured rows from the old parser until each is edited. After an update that changes parsing, stored recipe data should be refreshed once, without the owner doing anything; authored rows are untouched, and relock during the refresh leaves the library usable."

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Search and lists match the recipes after an update (Priority: P1)

The owner updates fond. The new version reads recipes a little differently: for example, a note's `**` marks are
no longer part of its text (#260). Without doing anything, the owner finds that search, the recipe list, tags, and
everything else drawn from the stored recipe data agree with how this version reads each recipe, including recipes
nobody has touched since they were added.

**Why this priority**: search, lists, and tags are how the owner finds recipes (R-03). If they keep the old
reading, a search can miss a recipe or match text the recipe screen no longer shows, and nothing tells the owner
why. It is the whole point of the issue.

**Independent Test**: open a library whose stored recipe data was made by an earlier reading of the same recipes;
after the update's first unlock, search and lists give exactly what a freshly built library gives, and the recipe
text and everything the owner wrote are byte-for-byte unchanged.

**Acceptance Scenarios**:

1. **Given** a library whose stored data came from an earlier parser version, **When** the owner unlocks it with
   the new version, **Then** the stored data is rebuilt once and then matches a library built from scratch with
   the new version.
2. **Given** that the rebuild has finished, **When** the owner relaunches or unlocks again, **Then** no rebuild
   runs (until a later update changes parsing again).
3. **Given** any library, **When** the rebuild runs, **Then** no recipe text, revision, photo, note, rating, cook,
   pantry item, grocery item, meal plan entry, or sync state changes (they are authored or device state, not
   derived), and nothing is uploaded for sync.
4. **Given** a library already made by the current version (new, restored from a backup, or joined from another
   device), **When** it is unlocked, **Then** no rebuild runs.

---

### User Story 2 - Unlocking stays quick, and the library is never unusable (Priority: P2)

When a refresh is due, the owner can still unlock and use the library at once: the rebuild never holds up unlock
or makes the app look stuck. Locking the app, leaving it, or quitting during the refresh leaves the library exactly
as usable as before, and the refresh finishes at a later unlock.

**Why this priority**: unlocking and the library opening fast are the first things the owner does every time
(J1, N-09). A rebuild of a 3,000-recipe library takes noticeably longer than that budget, and the vault already
locks whenever fond leaves the screen, so an interrupted refresh is the normal case, not a corner case.

**Independent Test**: with a refresh due on a 3,000-recipe library, unlock: the library opens within the usual
time; lock part-way: the library reopens with its previous search and lists working; unlock again: the refresh
completes.

**Acceptance Scenarios**:

1. **Given** a refresh is due, **When** the owner unlocks, **Then** the library opens and can be browsed,
   searched, and edited in the usual time, per D2.
2. **Given** a refresh is running, **When** fond locks (leaves the screen, Lock fond, quits, or is terminated),
   **Then** the refresh stops without a partial result: search and lists stay as they were before it started, and
   the refresh is still due.
3. **Given** a refresh was interrupted, **When** the owner next unlocks, **Then** it runs again and completes.
4. **Given** the owner edits a recipe while a refresh is running, **When** both finish, **Then** the edited
   recipe's stored data matches its new text, and the edit is never lost or held up beyond the usual time.

---

### User Story 3 - Contributors can't forget to trigger a refresh (Priority: P3)

A contributor changes how recipes are parsed or what is drawn from them (a parser upgrade like #260, a new
searchable field, a change to how tags are read). The project's checks tell them, before the change is merged,
that existing libraries need a refresh, so no release ships with stale stored data.

**Why this priority**: the first two stories only work if the refresh is triggered whenever it's needed. #260
shipped without one because nothing flagged it.

**Independent Test**: change the parser's output for a fixture recipe without marking a refresh as due: the
project's checks fail and say what to do. Mark it: they pass.

**Acceptance Scenarios**:

1. **Given** a change that alters the stored data drawn from any fixture recipe, **When** the checks run without
   the refresh being marked as due, **Then** they fail with a message naming what to change.
2. **Given** a change that doesn't alter the stored data of any fixture recipe, **When** the checks run, **Then**
   nothing needs marking.

---

### Edge Cases

- **A library from a newer version** (the stored data says a later reading than this build knows): it is never
  rebuilt backwards and opens as today; the existing format-version refusal still applies to anything newer.
- **A library made before this feature** (no record of how its stored data was made): treated as due once.
- **An empty library**: nothing to rebuild; it is simply recorded as current.
- **A recipe the new version can't parse**: it is handled as today: it still appears in lists by its slug with the
  text shown raw, and the rest of the library is refreshed.
- **A recipe in conflict, or deleted (in Recently Deleted)**: handled as a normal rebuild handles it today (only
  visible recipes are drawn into search and lists).
- **Restore from a backup, open-export import, or joining sync**: these already build the stored data fresh, so
  the result is recorded as current and no second rebuild follows.
- **Two windows on iPad or Mac**: one vault, one rebuild; neither window starts a second one.
- **Sync arrives during a refresh** (once remote apply exists, #195): the incoming change and the refresh both
  finish, and the stored data matches the recipes afterwards.
- **The rebuild fails** for a reason other than cancellation (for example, the device is out of space): the
  library stays usable with its previous search and lists, the refresh stays due, and nothing about recipes
  appears in logs.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: The vault MUST record, on the device, which version of fond's reading of recipes produced its stored
  recipe data (search text, structured rows, tags, display names).
- **FR-002**: On unlock, if the recorded version is earlier than the version this build produces, or none is
  recorded and the library has recipes, the app MUST rebuild the stored recipe data once and then record the
  current version (per D1).
- **FR-003**: A library whose stored data was just built from scratch (a new library, a restored backup, an
  imported open export, or a library joined from sync) MUST be recorded as current, so no extra rebuild follows.
- **FR-004**: The rebuild MUST change only derived data. Recipe text and revisions, photos, notes, ratings, cooks,
  pantry, groceries, meal plans, settings, and sync state MUST be identical before and after; no sync op is
  written.
- **FR-005**: Unlocking MUST NOT wait for the rebuild: the library opens, and browse, search, and edits work, within
  the usual N-09 budget while a rebuild is due or running (per D2).
- **FR-006**: Each recipe's stored data MUST be replaced whole. Locking, quitting, termination, a replaced library,
  or a failure MUST leave every recipe with complete stored data from one reading or the other, and the refresh
  still due; the next unlock MUST run it again (revised 2026-12-31 with the plan, which splits the refresh into steps).
- **FR-007**: A recipe edited, added, deleted, or restored while a rebuild is running MUST end up with stored data
  that matches its current text, whichever finishes first.
- **FR-008**: When the rebuild finishes, open lists, tag counts, and a search in progress MUST show the refreshed
  results without the owner doing anything.
- **FR-009**: The project's checks MUST fail when a change alters the stored data drawn from the fixture recipes
  without marking a refresh as due, and the failure MUST say how to mark it (per D1).
- **FR-010**: A library recorded with a later version than this build knows MUST NOT be rebuilt, and opens as it
  does today.
- **FR-011**: Nothing about the refresh may write recipe content to logs, notifications, or crash reports, or keep
  it outside the vault (N-02).

### Key Entities *(include if feature involves data)*

- **Stored recipe data (projection)**: search text, structured ingredient, step, and cookware rows, tags, and
  display names, drawn from each visible recipe's displayed text. Derived, never authored, always rebuildable
  (ADR-024 D-04); device-local, never synced, never in backups.
- **Projection version**: a whole number naming fond's current reading of recipes. The build carries the current
  one; the vault records, on the device, the one its stored data was made with.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: After the first unlock with a version that changes parsing, search on a fixture library returns
  exactly the same results as on the same library built from scratch, in 100% of fixture queries.
- **SC-002**: With a refresh due on a 3,000-recipe library, unlock-to-usable time and every list and search action
  stay within N-09 (< 100 ms per action) on the owner's devices; the refresh itself finishes within 10 seconds of the
  library opening (research R1 measured about 0.3 s on a Mac; the limit leaves room for slower devices and
  interleaved work).
- **SC-003**: Across a refresh, every authored and device-state table is byte-for-byte unchanged (fingerprinted
  before and after), and no sync op is written.
- **SC-004**: Locking at any point during a refresh, then unlocking, leaves a library that searches correctly in
  100% of test runs, and the refresh completes on a later unlock.
- **SC-005**: A refresh runs exactly once per parser change: zero rebuilds on later unlocks, and on libraries that
  were restored, imported, joined, or newly created.
- **SC-006**: A change to the fixture recipes' stored data without marking a refresh fails the project's checks
  every time.

## Assumptions

- No kafkade app has real-world libraries yet, so the refresh matters today only for the owner's dogfood libraries
  and from now on for every update; nothing older needs special handling beyond "no version recorded: refresh once".
- The existing rebuild already builds stored data from authored rows only, under the projection guard
  (ADR-026), is cancellable between recipes, and rolls back on cancel; this feature decides when to run it and how
  the app knows it is due, and doesn't change how a rebuild works.
- The recorded version lives in the vault's existing device-local settings, which are never synced and never in
  backups or exports, beside the sync choice; no new table or migration is needed, but the vault format document
  gains a key.
- The CLI's home (`~/fond`) already has `fond reindex`, run by the owner, and isn't part of this feature.
- A full rebuild of 3,000 recipes took about 0.3 s on a Mac and the iOS Simulator (research R1), several times
  N-09's 100 ms for a single job; a physical iPhone is likely slower.

## Traceability *(mandatory)*

- **Release requirements**: R-03 (search, lists, and tags reflect the recipes), N-09 (responsiveness while a
  refresh is due), N-08 (cancellation on lock and restore), N-02 (no plaintext outside the vault). Journey J3.
- **Issue**: #265 (first case: #260, cooklang 0.24).
- **Related ADRs**: [ADR-024](../../docs/adr/024-iphone-mac-first-product-direction.md) D-04 (projections are
  rebuildable and never authored), [ADR-026](../../docs/adr/026-projection-guard-install-once.md) (the rebuild's
  guard).

## Current behavior and evidence *(mandatory)*

| Surface | Current behavior | Source |
| --- | --- | --- |
| Per-recipe projection | Every recipe mutation re-projects that recipe in its own transaction, so incremental projection equals a rebuild for recipes that change | `crates/fond-store/src/vault/projection.rs` (module docs); `docs/vault-format-v1.md` "Projections" |
| Full rebuild | `Vault::rebuild_projections` deletes every projection row and re-projects every visible recipe in one transaction, under the projection guard; cancellable between recipes and before commit; rolls back on cancel | `crates/fond-store/src/vault/projection.rs` (`rebuild_projections`) |
| Rebuild over FFI | `FondVault.rebuildProjections()` runs it on the vault handle; closing the vault cancels it and keeps the previous projection | `crates/fond-ffi/src/vault.rs` (`rebuild_projections`) |
| App | Nothing calls `rebuildProjections()`; stored data is refreshed only when a recipe changes, or by a snapshot restore | `apple/FondApp/Sources` (no caller); `crates/fond-store/src/vault/snapshot.rs` (restore rebuilds) |
| Version records | `vault_meta` holds the format and its version, and device-local keys (sync choice, enrollment, where the library came from); none records how projections were made | `crates/fond-store/src/vault/mod.rs` (`FORMAT_VERSION`, `vault_meta` keys); `docs/vault-format-v1.md` (device-local keys) |
| Parser | cooklang 0.24 (#260) changed how notes read; existing recipes' stored step text keeps the old marks until edited (found by reading the code, not reproduced on a device) | `Cargo.toml` (`cooklang = "0.24"`); #265 |
| Snapshots | `vault_meta` (except the owner) and projections are not in snapshots; restore rebuilds projections | `docs/snapshot-format-v1.md` ("Not included") |

## Data, security, and recovery *(mandatory)*

- **Persisted data and migrations**: one new device-local `vault_meta` key recording the projection version. No new
  table, no migration, and no change to the vault format version, snapshot, export, or sync formats; older builds
  ignore the key. `docs/vault-format-v1.md` documents it beside the other device-local keys. The version a build
  produces is a constant in the code, changed by hand with the parser or projection (D1).
- **Encryption, keys, and secrets**: unchanged. The key and the rebuilt data live only in the SQLCipher vault; the
  rebuild runs inside it and writes no temporary files.
- **Interruption and recovery**: the rebuild is one transaction that commits or rolls back whole (existing). The
  version is recorded in the same transaction as the rebuilt data, so a lock, termination, or failure before
  commit leaves both the old data and the old version, and the refresh runs again next unlock. Relock cancels it
  through the vault handle (N-08).
- **Privacy**: the refresh logs nothing about recipes; any error names the step, not content. No network.

## Out of scope

- Changing how a rebuild works, what it rebuilds, or the projection guard.
- A refresh for the CLI's home (`fond reindex` exists).
- Refreshing anything authored (recipe text is never rewritten) or other derived data (thumbnails, sync state).
- Rebuilding only the recipes a change affects; the whole projection is rebuilt.
- Progress UI or a manual rebuild control (D3-A).
- Testing a refresh against remote sync apply, which doesn't exist yet (#195); research R7 records why they
  interleave safely, and #195 adds the test.

## Decisions

### D1: How the app knows a refresh is due

- **Options**: A: a **projection version** constant in the shared core, raised by hand whenever parsing or
  projection output changes, recorded in the vault (device-local) after each full rebuild; a fixture test stores
  the projection of a set of recipes and fails when the output changes but the version didn't, saying "raise the
  projection version". B: refresh after **every app update** (record the app's build number on the device and
  rebuild when it changes). C: rebuild on **every unlock**.
- **Recommendation**: A. It refreshes exactly when the stored data could be wrong, and the fixture test makes it
  hard to forget (US3). B rebuilds needlessly after most updates and still misses a library moved between devices
  on the same build; C costs seconds of work on every unlock, which the vault does each time fond leaves the
  screen.
- **Status**: Decided (2026-12-31): option A

### D2: When the refresh runs

- **Options**: A: **in the background after unlock**: the library opens at once with its previous stored data,
  the rebuild runs on the vault handle, and lists and search update when it commits; a relock cancels it and the
  next unlock tries again. B: **during unlock**, holding the library behind a short "Updating your library…"
  screen until the rebuild finishes. C: **only when the owner asks**, from Settings.
- **Recommendation**: A. Unlock stays within N-09 and the refresh needs nothing from the owner (US2). The cost: for a
  few seconds after an update, search can show the old reading, which is exactly today's state, only shorter. B is
  simpler but adds seconds to the first unlock after an update and must survive relock mid-screen; C leaves search
  stale for owners who never look.
- **Status**: Decided (2026-12-31): option A

### D3: A manual "Rebuild Search" control

- **Options**: A: **none** in the alpha; the automatic refresh is the only path. B: a **Settings ▸ Library ▸
  Rebuild Search Index** button that runs the same rebuild, for support and dogfooding.
- **Recommendation**: A. With D1-A and its test, a manual control should never be needed, and every control needs
  copy, design, and tests; B can follow if dogfood finds a case the version misses.
- **Status**: Decided (2026-12-31): option A

## Approval

| Date | Gate | Decision |
| --- | --- | --- |
| 2026-12-31 | Spec | Accepted by the maintainer, with D1: A, D2: A, D3: A |
| 2026-12-31 | Spec revision (FR-006) | Accepted by the maintainer with the plan |
| 2026-12-31 | Spec revision (SC-002, assumptions, out of scope; from /speckit-analyze) | Accepted by the maintainer ("apply") |
