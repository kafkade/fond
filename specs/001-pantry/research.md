# Research: Pantry (001-pantry)

Phase 0 of [plan.md](plan.md). Each entry records a design question raised by the [spec](spec.md), what was
chosen, why, and what else was considered. Facts cite the code as of `main` at `f579789`.

## R1. Where pantry writes live: a typed vault module

- **Decision**: add `crates/fond-store/src/vault/pantry.rs` with typed methods on `Vault` (add, edit, set
  stock, delete, restore, rename, confirmed update, list). It builds on the existing `entity::validate` and
  `entity::write_put` helpers and one `ops::Batch` per action. The FFI never calls the generic `Vault::put`
  for pantry items.
- **Rationale**: the generic API can't meet FR-005, FR-010, or D3 atomically. `Vault::put` refuses a deleted
  item ("restore it first") and `restore_entity` commits its own batch (`vault/entity.rs`, `put` and
  `set_deleted`), so a re-add would be two changes; there is no rename at all because the ID follows the
  name. `write_put` already writes `set` and `unset` together and accepts `deleted` in the same put
  (`vault/entity.rs`, `write_put`), and `Batch` holds several ops in one transaction (`vault/ops.rs`), so
  one batch can carry a revive or a tombstone-plus-create. ADR-025 §6.2 allows `deleted: false` only as an
  explicit restore, which a re-add is. The journal module (`vault/journal.rs`) is the existing precedent for
  typed APIs over generic entities.
- **Alternatives**: call `put` and `restore_entity` from Swift in sequence (two changes, breaks FR-010 and
  leaves a half-done rename after a crash); widen the generic `put` to revive (changes semantics for every
  entity kind, beyond this feature).

## R2. Two different name normalizations

- **Decision**: identity uses ADR-025's `normalized_name` (`vault/ids.rs`: trim Unicode white space, full
  lowercase), unchanged. Coverage matching uses a separate, looser normalization in `fond-core` (R3). The
  stored `name` is the text as last typed for display.
- **Rationale**: identity is a protocol rule (§6.3) and must not drift; matching is a presentation heuristic
  that can improve without changing IDs.
- **Alternatives**: one normalization for both (either changes the protocol or makes matching too strict).

## R3. Coverage rule (D1: B) in the shared core

- **Decision**: a new pure module `crates/fond-core/src/pantry.rs` exposing `coverage(ingredients, pantry)`.
  It is ported from the CLI's `find_pantry_match` and `normalize_for_matching` (`crates/fond-store/src/
  pantry.rs`) with these changes, all required by the spec's D1 and FR-006:
  - prep words ("diced", "minced", …) are removed as whole words, not substrings;
  - the candidate set is the in-stock items, sorted by normalized name before matching;
  - tie-break: an exact match beats a phrase match; then the longest matching phrase (in words); then the
    smallest normalized name;
  - optional ingredients are reported but excluded from `total` and never "missing";
  - `percent = floor(covered × 100 / total)`; when `total = 0`, no percentage is reported.
- **Rationale**: N-05 puts domain logic in Rust; a pure function is deterministic across devices (FR-007,
  SC-003) and testable without a vault. `fond-core` holds shared domain logic and already depends on
  `fond-domain`.
- **CLI**: the CLI's `PantryStore` keeps its own rule. It is the unreleased developer tool on its own home
  (OD-1); switching it would change its output under D1-B and is outside R-11. A follow-up can point it at
  `fond-core` if the maintainer wants one rule everywhere.
- **Alternatives**: compute coverage in SQL over `proj_ingredients` (ties coverage to the projection, can't
  bind to a cooked revision, and puts matching logic in SQL); keep it in `fond-store` (it doesn't depend on
  `fond-core`, and coverage isn't storage).

## R4. Which recipe text coverage reads

- **Decision**: `fond-ffi` reads the recipe view (`displayed_rev`, `text`, `slug`) and the in-stock pantry
  names in one handle job, then parses with `fond_domain::parse_cook` and runs `fond_core::pantry::coverage`
  outside the handle, inside the same panic guard `cook_plan` uses (`crates/fond-ffi/src/cook.rs`,
  `guarded`). An optional `expected_revision` returns `Changed` on mismatch, exactly like `cook_plan`.
- **Rationale**: the displayed revision is the one the app shows (edge case "unresolved text conflicts").
  Binding to `expected_revision` gives the post-cook offer the cooked version for free: cook mode fixes
  `revision` when cooking starts (`CookSessionModel.swift`) and falls back to `FinishScreen(plan: nil)` when
  the recipe changed, in which case no offer is shown (spec User Story 3, scenario 5). Parsing outside the
  handle keeps the vault free for other work (N-08).
- **Alternatives**: read `proj_ingredients` (no revision binding); parse inside the handle job (holds the
  database for CPU work).

## R5. The confirmed post-cook update (D2: A) and stale offers

- **Decision**: the offer is built from a coverage call with the cook's `expected_revision`. Each listed item
  carries the `present` and `qty` values the owner saw. `Vault::pantry_apply_update(changes)` checks, inside
  its transaction, that every changed item still exists, is live, and still has the values the owner saw; if
  any differs, nothing is written and the call returns `Stale`, and the app reloads the offer for review.
  Otherwise each selected item gets one `put` (`present: false`, and `qty` set or unset when the owner typed
  one), all in one batch. Marking an item in stock later restores stock state only (D2-A wording).
- **Vault replacement**: the offer lives in the cook session, which belongs to the unlocked library session.
  Relock invalidates the FFI handle before `onLock` (`VaultController.lock()`, `FondVault.invalidate()`), and
  restore or replace goes through relock (`replaceLibrary`), so a pending offer can never reach another vault:
  its calls fail with `Closed` and the offer is discarded.
- **Rationale**: compare-and-set on the shown values is the simplest correct guard; it needs no version
  column and matches what the owner reviewed (FR-008).
- **Alternatives**: last-writer-wins without a check (applies to changed items without review, violates
  FR-008); per-item version numbers (format change).

## R6. Op-model fixtures before remote apply exists (FR-016, SC-007)

- **Decision**: two parts.
  1. **Fixture files** in `crates/fond-store/tests/fixtures/pantry-ops/` (JSON, format in
     [contracts/pantry-ops-fixtures.md](contracts/pantry-ops-fixtures.md)): each lists batches as ADR-025
     §6.1 bodies (stream, seq, frontier, ops) and the expected merged state per `eid`: visible field values,
     `deleted`, and conflict rows `(eid, field, op id)`.
  2. **A test-only reference evaluator** in `crates/fond-store/tests/pantry_ops_model.rs` that implements
     only §6.6's field rules (maximal writes by happened-before from §6.1; highest HLC order wins; other
     maximal writes are conflict rows). It applies every causally-closed permutation of the batches, plus a
     duplicate delivery of each batch, and asserts the expected state every time.
  3. **Shape tests** in `vault/pantry.rs` tests that drive the real typed API and assert that its outbox ops
     equal the fixtures' single-device ops (entity, eid, set, unset). This binds the fixtures to the code.
- **Rationale**: ADR-025 §6.6 assigns the production merge to #195 and asks it to ship executable fixtures;
  release-alpha M1.5 asks each household entity to arrive with op-model fixtures. Fixtures plus a small
  reference model satisfy SC-007 now and become #195's acceptance input for pantry later. The evaluator is
  test code, not a second merge engine.
- **Honest limit**: permuting delivery through a reference model shows the expected results are
  well-defined and order-independent; it does not prove #195's apply. That proof is #195's (FR-016 says so).
- **Alternatives**: wait for #195 (misses the M1.5 gate); build pantry apply in production now (that is
  #195's scope and needs the whole inbox pipeline).

## R7. Equal HLCs on two devices (gap in ADR-025)

- **Finding**: §6.6 picks "the maximal write with the highest HLC order", and `Hlc` orders by `(w, c)`
  (`vault/hlc.rs`), but ADR-025 doesn't say how two concurrent writes with equal `(w, c)` from different
  streams are ordered. Two offline devices can produce that.
- **Decision (PD-1, approved 2026-12-14)**: order equal HLCs by op `id` (UUIDv7, compared as lowercase
  text), higher wins. The fixtures include one equal-HLC case. Because this clarifies the protocol, it needs
  the maintainer's approval and a one-line amendment to ADR-025 §6.6 (and the reference for #195).
- **Alternatives**: stream ID as tie-break (equally deterministic, but one device would always win ties);
  leave undefined (fixtures can't state an expected result).

## R8. App placement (iPhone and Mac)

- **Decision (structure only)**: Pantry is a destination beside All Recipes in the library sidebar (regular
  width) and in the compact toolbar where tags and Settings already live (`LibraryView.swift`,
  `LibrarySidebar`); coverage is a section on the recipe screen; the post-cook offer sits on `FinishScreen`
  next to the log-cook button; deleted items appear in a "Recently Deleted" section of the Pantry screen
  rather than the recipe-only Recently Deleted view.
- **Visual design**: layouts, copy, and states are decided from rendered mockups shown to the maintainer
  before the UI tasks start (maintainer preference for visual decisions), captured with the existing design
  snapshot tooling (`DesignSnapshotTests.swift`, `FondDesignCapture` scheme).
- **Alternatives**: a separate tab bar (the app has no tab bar today); pantry inside Settings (hides a daily
  tool).

## R9. Performance (SC-002)

- **Decision**: pantry list is one indexed-by-PK scan of `pantry_items` (≤ 500 live rows); no schema change.
  Coverage parses one recipe and matches against ≤ 500 names. Extend `LibraryPerformanceTests.swift`
  (3,000-recipe library) with a 500-item pantry and time list, coverage, and one action on macOS and the iOS
  Simulator; owner-device timing is a manual step in [quickstart.md](quickstart.md).
- **Alternatives**: a name index or cached coverage (premature; adds derived state to keep consistent).

## R10. Privacy and lifecycle checks (SC-006, SC-008)

- **Decision**: add pantry markers (name, qty, unit, par) to the journey in `PlaintextAtRestTests.swift`;
  add FFI lifecycle tests in `crates/fond-ffi/tests/lifecycle.rs` that invalidate the handle during a pantry
  write and a coverage call and check no partial batch and `Closed`/`Cancelled` outcomes; error messages name
  fields and rules, never values (`entity::validate` already does this).
