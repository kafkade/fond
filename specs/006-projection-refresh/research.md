# Research: Refresh stored recipe data when the parser changes (006)

Phase 0 of [plan.md](plan.md). Each entry records a design question raised by the [spec](spec.md), what was
chosen, why, and what else was considered. Facts cite the code on `main` at c926d3f and later.

## R1. How long a full rebuild takes

- **Measured (2026-12-31)**: `FondVault.rebuildProjections()` on the N-09 library (3,000 recipes, SQLCipher), three
  runs each, inside `LibraryPerformanceTests` (a temporary timing, since removed): **macOS 271–304 ms**, **iOS
  Simulator 315–394 ms** (both on an M-series Mac). A physical iPhone is likely slower; T-tasks measure it on the
  owner's devices.
- **Consequence**: the rebuild is cheap in total (well inside the spec's "within a minute", SC-002), but as **one job**
  it is three or more times N-09's 100 ms.

## R2. Why the refresh must be split into steps

- **Fact**: each open vault has one owner thread that runs every call in order (`crates/fond-ffi/src/handle.rs`,
  `DbHandle::run`). `Vault::rebuild_projections` is one transaction in one job.
- **Consequence**: started right after unlock, a one-job rebuild would hold the first list, search, and any edit
  for 0.3–1 s, which FR-005 (N-09) rules out, whichever thread starts it.
- **Decision**: refresh in **steps**. Each step is its own job and its own transaction: it re-projects the next
  recipes in ID order until about **15 ms** of work has been done, reassigns display slugs, and commits. Calls from
  the screens queue between steps, so none waits more than one step.
- **Alternatives**:
  - One job after the first list has loaded: still blocks any action for the rebuild's length.
  - Rebuild into shadow projection tables and swap at the end: all or nothing for the whole library, but new
    tables mean a vault migration, a format change, and twice the FTS work; rejected for a once-per-update refresh
    of derived data.
  - A second read connection for the screens: the vault's design is one connection per handle (N-08); rejected.

## R3. What "all or nothing" means once the refresh is split (spec revision)

- The spec's FR-006 says the rebuild is all or nothing and an interruption leaves the previous stored data. With
  steps, each **recipe's** rows are replaced whole in a committed step, but an interruption can leave some recipes
  refreshed and the rest not.
- That intermediate state is consistent: every recipe's rows are complete and match one reading of its text, which is
  exactly the state a library is in today after some recipes have been edited since a parser change. Searching it is
  correct for every refreshed recipe and as before for the rest.
- **Proposed revision** (for the maintainer, see plan Revisions): FR-006 becomes "each recipe's stored data is
  replaced whole; locking, quitting, termination, a replaced library, or a failure leaves every recipe with complete
  data from either reading, and the refresh still due; the next unlock runs it again from the start".
- The next unlock restarts from the first recipe rather than resuming: the whole refresh is well under a second of
  work, and a resume point would be one more piece of stored state.

## R4. How the app knows a refresh is due (D1-A)

- **Decision**: a constant `PROJECTION_VERSION` in `fond-store`'s projection module (starting at **1**), and a
  device-local `vault_meta` key, `projection_version`, holding the version the stored data was made with.
- **Due** when the key is missing and the library has any recipe, or when the key is lower than the constant.
  **Not due** when the key equals or exceeds the constant (FR-010: never backwards), or when the key is missing and the
  library has no recipe (a new library; the key is then written and no rebuild runs).
- **Written**: by the last refresh step (in its transaction, after the projection guard is dropped, because the
  guard denies writes outside the projection tables); by a snapshot restore (which already rebuilds every projection
  in its transaction); by an open-export import (`import_open_export`) and a sync join (`sync_finish_join`), each in
  its transaction, because each fills a fresh library whose recipes this build just projected; and for an empty
  library at the due check.
- **Why this covers FR-003**: a new library is empty at its first unlock, so it is marked current; an open-export
  import and a sync join fill a fresh library and mark it current themselves, since they may finish before any unlock
  checks it; a restore rebuilds and marks it.
- **Alternatives**: a hash of the parser crate's version (misses projection-code changes, and changes for parser bumps
  that don't change output); a per-recipe version column (a migration).

## R5. Catching a forgotten version raise (US3, FR-009)

- **Decision**: a golden-file test in `fond-store`. It projects a fixed set of recipes (the lossless Cooklang
  fixtures and the bundled samples, plus a few with notes, links, sections, and tags) into a fresh vault, reads every
  projection table in a stable order, and compares the result with `tests/fixtures/projection/golden.json`, which also
  records the `PROJECTION_VERSION` it was made with.
  - Output differs and the version is the same: fail with "The stored recipe data changed: raise
    `PROJECTION_VERSION` in `crates/fond-store/src/vault/projection.rs`, then regenerate the golden file with
    `FOND_UPDATE_PROJECTION_GOLDEN=1 cargo test -p fond-store --test projection_golden`."
  - The version changed but the golden file wasn't regenerated: fail and say to regenerate it.
- **Rationale**: the test fails exactly when a change would leave existing libraries stale, and the golden file's diff
  shows reviewers what changed. Its first golden file records version 1 on today's parser (cooklang 0.24).
- **Alternatives**: comparing against a list of parser crate versions (misses projection changes); review discipline
  alone (how #260 shipped stale).

## R6. Where the refresh starts, and when screens update (D2-A, FR-008)

- **Decision**: the FFI exposes one call, `refresh_projections_if_due()`, which loops over steps, each through
  `handle.run`, and returns `Current` (nothing to do), `Refreshed { projected, parse_errors }`, or fails with
  `Closed`/`Cancelled` when the vault closes or is replaced mid-way. The app calls it on a tracked background task
  right after `LibraryModel.attach`'s first load. On `Refreshed`, it calls `reloadAll()`, which reloads lists, tags,
  counts, an active search, the grocery list, and the plan.
- **Rationale**: the loop lives in Rust (N-05), and each step is an ordinary queued job, so relock's
  `invalidate()` abandons the rest (N-08) and edits interleave (FR-007). One window or two, `LibraryModel` owns the
  session, so one refresh runs.
- **Edits during a refresh** (FR-007): an edit re-projects its recipe in its own job with the same parser, so the
  result is the same whichever runs first; a step later re-projecting an edited recipe writes the same rows.

## R7. Concurrent sync, restore, and lock

- **Restore**: `VaultController.replaceLibrary` closes the old handle after `drained()`; the refresh's next step fails
  with `Closed` and stops. The restored library is marked current by the restore.
- **Join and remote apply**: apply runs as vault jobs too; each re-projects what it touches, so interleaving is safe.
- **Lock**: as N-08; the next unlock starts again.

## R8. Privacy and errors

- The refresh writes only projection rows and one `vault_meta` key, logs nothing, and maps errors to existing
  `FondError` variants that name the step, never recipe text (FR-011). A refresh that fails for another reason leaves
  the library usable and the refresh due; the app doesn't show an error for it (the owner can't act on it), and the
  next unlock retries.
