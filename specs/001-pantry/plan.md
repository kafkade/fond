# Implementation Plan: Pantry (presence-first, confirmed deduction)

**Branch**: `001-pantry` (spec directory only; no branch is created) | **Date**: 2026-12-14 | **Spec**: [spec.md](spec.md)

**Input**: Feature specification from `specs/001-pantry/spec.md` (Accepted 2026-12-14; D1: B, D2: A, D3: A)

**Status**: Accepted

## Summary

Bring the pantry (R-11, journey J8) to the iPhone + Mac app. The data, op shape, snapshot columns, and export
overlay already exist at v1, so nothing persisted changes. The work is: a typed vault module that makes every
pantry action (including re-add of a deleted name and rename) one transaction; a deterministic coverage rule
in `fond-core` (D1-B); a compare-and-set post-cook update (D2-A); FFI methods and SwiftUI screens; and the
M1.5 sync gate as op-model fixtures checked in every delivery order by a test-only reference model. Design
details and alternatives are in [research.md](research.md).

## Technical Context

**Language/Version**: Rust 2024 edition (stable, as CI's `dtolnay/rust-toolchain@stable`); Swift / SwiftUI with Xcode 26

**Primary Dependencies**: existing only: `rusqlite` with SQLCipher, `uniffi`, `fond-domain` (Cooklang parse), `fond-core`; no new crates

**Storage**: the app's SQLCipher vault (`crates/fond-store/src/vault`), table `pantry_items` from `V001__vault_format_v1.sql`; no migration

**Testing**: `cargo test` (unit tests in modules, integration tests in `crates/*/tests`), XCTest app tests in `apple/FondApp/Tests/FondTests`

**Target Platform**: iOS 26 and macOS 26, one multiplatform SwiftUI target (`com.kafkade.fond`)

**Project Type**: mobile and desktop app over a Rust core (Cargo workspace + XcodeGen project)

**Performance Goals**: pantry list, coverage, and each pantry action < 100 ms with 500 items on the N-09 baseline library (SC-002)

**Constraints**: offline, no account (N-03); no plaintext outside the vault (N-02); FFI safety (N-08); no format change; deterministic coverage across devices

**Scale/Scope**: ≤ ~500 pantry items, ≤ ~3,000 recipes; 1 vault module, 1 core module, 1 FFI file, 1 Swift model and 3 touched screens, 15 fixtures

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

| Gate (constitution / `AGENTS.md`) | Pre-design | Post-design | How the design meets it |
| --- | --- | --- | --- |
| I. `AGENTS.md` governs | Pass | Pass | No conflict between the Spec Kit templates and `AGENTS.md` found |
| II. Product truth and scope | Pass | Pass | Traces to R-11 (M1.5), R-14, R-15, R-16/R-17 (M2); "what can I cook" stays out |
| III. Approval gates | Pass | Pass | Spec and plan accepted 2026-12-14; PD-1 decided; implementation needs its own authorization |
| IV. Evidence over claims | Pass | Pass | Every FR and SC has a command or procedure below; device steps marked manual |
| V. Git and tracker boundaries | Pass | Pass | No branch, commit, PR, or issue change |
| VI. Specs are not releases | Pass | Pass | Changelog entry under `Unreleased` at implementation; no version bump |
| Local-first, data ownership, no telemetry | Pass | Pass | No network; data in the vault; export unchanged |
| Security and privacy by default | Pass | Pass | No new keys; nothing outside SQLCipher; errors name rules, not content; plaintext scan extended |
| Family-shared schema | Pass | Pass | Pantry is household-scoped (existing schema) |
| Cooklang-native | Pass | Pass | Coverage only reads parsed text; never writes recipes |
| iPhone + Mac first; logic in Rust (N-05) | Pass | Pass | Coverage and all rules in Rust; Swift holds UI |
| Vault mutation rule (one `ops::Batch` per change) | Pass | Pass | Every action is one batch (data-model state table) |
| Persisted formats unchanged | Pass | Pass | No migration, no field, no version change |
| CI required context `CI` unchanged | Pass | Pass | No workflow change; new tests run in existing jobs |

No violations; Complexity Tracking is empty.

## Project Structure

### Documentation (this feature)

```text
specs/001-pantry/
├── spec.md
├── plan.md              # this file
├── research.md          # Phase 0
├── data-model.md        # Phase 1
├── quickstart.md        # Phase 1
├── contracts/
│   ├── vault-and-ffi.md
│   └── pantry-ops-fixtures.md
├── checklists/requirements.md
└── tasks.md             # /speckit-tasks (not created here)
```

### Source Code (repository root)

```text
crates/fond-core/src/
├── lib.rs                       # pub mod pantry
└── pantry.rs                    # NEW: coverage rule (D1-B), pure, with unit tests
crates/fond-store/src/vault/
├── mod.rs                       # mod pantry; re-exports
└── pantry.rs                    # NEW: typed pantry API, one Batch per action, shape tests
crates/fond-store/tests/
├── pantry_ops_model.rs          # NEW: reference §6.6 field model, permutations + duplicates
└── fixtures/pantry-ops/*.json   # NEW: fixtures 01–15
crates/fond-ffi/src/
├── lib.rs                       # mod pantry
└── pantry.rs                    # NEW: FondVault pantry methods, pantry_coverage, DTOs, tests
crates/fond-ffi/tests/lifecycle.rs   # pantry cases added
apple/FondApp/Sources/
├── PantryModel.swift            # NEW
├── PantryViews.swift            # NEW: list, editor, recently deleted
├── LibraryView.swift            # Pantry destination (sidebar and compact toolbar)
├── RecipeView.swift             # coverage section
└── CookModeView.swift           # offer on FinishScreen
apple/FondApp/Tests/FondTests/
├── PantryTests.swift            # NEW
├── CookModeTests.swift, PlaintextAtRestTests.swift, LibraryPerformanceTests.swift  # pantry cases added
docs/vault-format-v1.md          # note the typed pantry API (format unchanged)
docs/adr/025-sync-protocol-v1.md # §6.6 equal-HLC tie-break by op id (PD-1)
CHANGELOG.md                     # Unreleased: Added pantry
```

**Structure Decision**: the existing workspace layout. Rust changes stay in the active crates (`fond-core`,
`fond-store`, `fond-ffi`), app changes in the one `FondApp` target. The CLI's `crates/fond-store/src/
pantry.rs` is not touched (research R3).

**Delivery**: two PRs. PR 1: `fond-core` coverage, vault module, fixtures and reference model, docs. PR 2:
FFI, app screens, app tests, changelog. UI tasks start only after the maintainer picks from rendered mockups
(research R8).

## Complexity Tracking

None.

## Architecture decisions

- No new ADR. [ADR-009](../../docs/adr/009-pantry-model.md) (presence-first, confirmed deduction) governs;
  the maintainer accepted it on 2026-12-14 with this plan.
- **PD-1 (decided 2026-12-14: op `id`): equal HLCs.** ADR-025 §6.6 doesn't order concurrent writes with equal `(w, c)`.
  Recommendation: order them by op `id` as lowercase text, higher wins, and add that sentence to ADR-025
  §6.6 (research R7). Options: op `id` (recommended); stream ID (one device always wins ties); leave
  undefined (fixture 15 can't state a result). Fixtures 01–14 don't depend on it.

## Data, security, and recovery design *(mandatory)*

- **Migrations and compatibility**: none. `pantry_items`, the `pantry_item` op shape, snapshot v1 columns,
  and export v1 overlay are unchanged; existing rows (including those written by tests or the generic API)
  are read as is. Older builds read everything this feature writes.
- **Failure and interruption handling**: each action is one `ops::Batch` (rows, op drafts, outbox, HLC) that
  commits or rolls back whole. FFI calls run on the vault handle; relock and replacement invalidate it and
  abandon queued work (N-08), so a call either finished before relock or fails with `Closed`/`Cancelled`.
  The post-cook update re-checks shown values inside its transaction and returns `Stale` without writing;
  the offer is in-memory only and is dropped on relock or exit.
- **Security boundaries**: no new keys or secrets. Pantry text crosses the FFI only as DTO fields to the
  app's own UI; it never reaches logs, notifications, or the network except inside sync envelopes. Errors
  carry field and rule names only. Coverage parsing runs under the existing panic guard.
- **Unchanged guarantees**: recipe text and revisions (coverage only reads), other entities, snapshot and
  export bytes for existing data, sync envelopes and enrollment, the CLI home, and the required `CI` check.

## Verification *(mandatory)*

| Criterion | Command or procedure | Result | Evidence |
| --- | --- | --- | --- |
| FR-001 | `cargo test -p fond-store vault::pantry::tests::add_creates_in_stock_with_name_only` | Pass | `vault::pantry::tests::add_creates_in_stock_with_name_only` (2026-12-14) |
| FR-002 | `cargo test -p fond-store vault::pantry::tests::names_equal_after_normalization_are_one_item` | Pass | `names_equal_after_normalization_are_one_item` |
| FR-003 | `cargo test -p fond-store vault::pantry::tests::stock_changes_keep_details` | Pass | `stock_changes_keep_details` |
| FR-004 | `cargo test -p fond-store vault::pantry::tests::details_set_change_clear_and_invalid_expiry` | Pass | `details_set_change_clear_and_invalid_expiry` |
| FR-005 | `cargo test -p fond-store vault::pantry::tests::readd_revives_in_one_batch_and_restore_keeps_details`, then `PantryTests` on macOS and the iOS Simulator | Pass | `readd_revives_in_one_batch_and_restore_keeps_details`; `testDuplicateNamesAreOneItemAndReAddingADeletedNameRevivesIt` and `testDetailsAndUseByDateSaveAndRestoreKeepsThem` passed (2026-12-22); the Recently Deleted screen (`PantryDeletedList`) is in the iPhone, iPad, and Mac captures (T049) |
| FR-006 | `cargo test -p fond-core pantry` (D1-B cases, tie-break, rounding, empty total) and the recipe screen | Pass | `cargo test -p fond-core pantry` 7 passed; optional ingredients are read since T048; recipe screen per mockup A (T033), `PantryTests` `testShownCoverageFollowsThePantry` (scenario 4) passed on macOS and the iOS Simulator |
| FR-007 | Same fixture inputs through `fond-core` and `FondVault.pantry_coverage` on macOS and iOS Simulator (`PantryTests.swift`) | Pass | `testCoverageFollowsTheSharedRule` (the T027 table) passed on macOS and the iOS Simulator (2026-12-15) |
| FR-008 | `CookModeTests.swift`: offer lists matches unselected; skip, confirm one, stale reload, changed recipe → no offer | Pass | `CookSessionTests` offer tests (list unselected, skip, confirm one with what's left, stale reload, no match, changed recipe, relock) passed on macOS and the iOS Simulator (2026-12-16) |
| FR-009 | `cargo test -p fond-store vault::pantry::tests::cooking_logging_importing_never_touch_pantry` | Pass | `cooking_logging_importing_never_touch_pantry` |
| FR-010 | Shape tests: each action leaves one outbox entry with the expected ops (`vault::pantry::tests`) | Pass | `each_action_is_one_change`, `the_api_writes_the_single_device_fixture_ops` |
| FR-011 | `cargo test -p fond-store vault::` export and snapshot tests with a deleted pantry item | Pass | `pantry_items_round_trip_through_snapshots_and_open_exports`; FFI coverage ignores deleted items |
| FR-012 | `PlaintextAtRestTests.swift` pantry markers; review of error messages | Pass (markers) | `testNoJourneyLeavesAuthoredContentReadableInTheContainer` with pantry name, qty, unit, par passed on macOS and the iOS Simulator; error messages name fields and rules (`entity::validate`) |
| FR-013 | Quickstart step 7 (airplane mode, no Apple Account) | Pending | |
| FR-014 | VoiceOver and Dynamic Type pass on Pantry screens (manual, both devices) | Pending (devices) | Accessibility-size captures (`iphone-pantry-ax`, `ipad-pantry-ax`) show the details stacked under the name after T049; each row has one working VoiceOver action (Mark Out or Back in Stock); stock is named in the section headers, not by colour. On-device VoiceOver and Dynamic Type pass is T047 |
| FR-015 | `Fond` scheme tests on macOS and iOS Simulator (CI `apple` job) | Pass | 130 tests passed (1 skipped) on macOS and the iOS Simulator (2026-12-16); CI passed on #252 and #253; after T049, 133 passed on macOS and the iOS Simulator (2026-12-22) |
| FR-016 | `cargo test -p fond-store --test pantry_ops_model` (fixtures 01–15) | Pass | `cargo test -p fond-store --test pantry_ops_model` 3 passed (15 fixtures) |
| FR-017 | `cargo test -p fond-ffi --features sqlcipher --test lifecycle` pantry cases | Pass | `lifecycle` 14 passed; app cases `VaultControllerTests` relock and restore during a pantry update passed on macOS and the iOS Simulator |
| SC-001 | Quickstart step 1 timed by hand during dogfood | Pending | |
| SC-002 | `LibraryPerformanceTests.swift` pantry cases (Simulator/macOS) and quickstart step 9 on owner devices | Pass (Simulator, macOS) | 500 items: list 1.6–1.7 ms, coverage 0.7–0.8 ms, one action 0.2–0.3 ms; owner devices pending (T047) |
| SC-003 | `cargo test -p fond-core pantry` fixture table, and `PantryTests.swift` on both platforms | Pass | `fond-core` table, FFI tests, and `PantryTests` on macOS and the iOS Simulator |
| SC-004 | FR-009 test plus dogfood log review | Pending | |
| SC-005 | Snapshot and open-export round-trip tests with pantry rows (`vault::` tests) and quickstart step 8 | Pass (automated) | round-trip test above; owner-device step pending (T047) |
| SC-006 | `PlaintextAtRestTests.swift` with name, qty, unit, and par markers | Pass | journey passed on macOS and the iOS Simulator (2026-12-16) |
| SC-007 | `cargo test -p fond-store --test pantry_ops_model` (all permutations and duplicates) | Pass | fixture 09 alone: 40,320 delivery orders checked |
| SC-008 | `cargo test -p fond-ffi --features sqlcipher --test lifecycle` and `VaultControllerTests.swift` relock during a pantry action | Pass | three lifecycle tests; `testRelockDuringAPantryUpdateLeavesAllOrNothingAndDropsTheOffer`, `testRestoreDuringAPantryUpdateWaitsForItAndTheRestoredLibraryIsUntouched` |

## Revisions

- 2026-12-14 (implementation, location only): the FFI pantry tests are an integration test,
  `crates/fond-ffi/tests/pantry.rs` (SQLCipher-gated), because a vault opens only with SQLCipher; the vault
  tests are `crates/fond-store/src/vault/pantry/tests.rs`, the `pantry` module's test file.
- **Approved 2026-12-14 (maintainer chose A), was proposed the same day:** `fond-domain`'s parser sets every ingredient's
  `optional` to `false` (`crates/fond-domain/src/parser.rs`, `RecipeIngredient` construction), although the
  `cooklang` crate reports the optional modifier (`@?name{}`, `Modifiers::OPT`). D1-B's "optional
  ingredients don't count" therefore never applies to real recipes. Options: (A) read the modifier in
  `fond-domain`, which also changes the `optional` flag in the recipe projection (`proj_ingredients`) and in
  cook-mode DTOs, with a parser test; (B) leave it and note that coverage counts every ingredient until the
  parser change ships separately. Recommendation: A, as its own small task before the coverage UI (T033),
  since recipes written with `@?` should not show their garnishes as missing. Tracked as T048.
- 2026-12-14 (T022, maintainer chose mockup B "Need first"): the Pantry list leads with an Out section (each
  row shows its par as "need …" and a one-tap Back in Stock action), then In Stock with quantities and use-by
  dates in secondary text; Recently Deleted is a row at the end of the list. No checkmarks anywhere in the
  pantry (they read as a finished to-do and are kept for grocery lists, #190). Adjustments agreed with the
  choice: in-stock rows mark out by swipe and context menu ("Mark Out"); the Out section is hidden when empty;
  use-by dates never change colour. The editor (In Stock switch, Quantity, Unit, Par Level, Use By, Rename,
  Delete Item) is shared by all options. Mockup: [mockups/pantry-b-need.png](mockups/pantry-b-need.png).
- 2026-12-15 (T032, maintainer chose mockup A "Inline need"): the Ingredients heading is followed by a summary,
  "5 of 7 in stock · 71%", with a thin olive meter; each missing non-optional row carries an outlined "need"
  tag before its quantity; a covered row whose pantry item has a different name shows "from Rice" under the
  ingredient; an optional row adds "· in stock" when matched and never says "need". No checkmarks; ember is
  not used. VoiceOver reads the summary as one element and adds "in your pantry as …" or "not in your
  pantry" to each row. When no ingredient counts (none, or only optional ones) there is no summary. Nothing
  shows until a result for the displayed revision lands. Empty pantry: the summary stays ("0 of 4 in stock ·
  0%") with the line "Your pantry is empty. Add what you have in Pantry to see what's in stock." Confirmed
  by the maintainer on 2026-12-16 (option A, the treatment that keeps FR-006 unchanged; hiding coverage while
  the pantry is empty was the alternative). The line is plain text, not a link, because the recipe screen has no route
  to Pantry at compact width. Mockups:
  [mockups/coverage-a-inline.png](mockups/coverage-a-inline.png),
  [mockups/coverage-states.png](mockups/coverage-states.png).
- 2026-12-15 (T033 design, from review by gpt-6.2-sol, four plan rounds and three implementation rounds, ending
  with no blocking issues): how the recipe screen keeps coverage current and consistent.
  - Coverage loads in `RecipeCoverageModel` (`apple/FondApp/Sources/RecipeCoverage.swift`), not in the view.
    Each request remembers the session, recipe, displayed revision, and the library and pantry change
    tokens; a reply is shown only if none of them changed, no newer request started, and the reply's
    revision is the displayed one. The screen asks the model for coverage of the recipe and revision it shows,
    so a result for another revision is never rendered. `Changed`, `Missing`, errors, and relock clear it.
  - `PantryModel.changeToken` advances when a pantry write commits in the live session (not only when the list
    reloads, since a failed reload is silent), when a reload lands, and on relock. Library-wide changes (a
    sync join, restore) arrive through `LibraryModel.changeToken`; the model reloads on either.
  - Coverage and scaling each read the recipe separately, so the per-row marks are used only when the
    coverage ingredients equal the displayed ones in count and, per position, name and optional flag. A
    scaling reply whose ingredients differ from the displayed revision (an edit landed while it ran) is not
    shown, nor are its notes; the unscaled rows are shown until the rescale for the new text lands.
    Pinning `scale_recipe` to a revision was considered and rejected: coverage doesn't depend on it, and it
    would change the `fond-ffi` surface.
- 2026-12-15 (T033, a change to existing scaling, found in review): before this, editing a recipe kept the
  servings control where it was and kept the old scaling result until the cook touched the control. Now an
  edit drops the old result and rescales the new text, quietly, to the choice that carries over
  (`ScaleMemory.Choice.afterEdit`): the cook's saved choice, converted to the edited recipe's mode (its
  serving count when it now has one, the saved multiplier when it doesn't), or the edited recipe unscaled
  when nothing was saved. Without this, an edit from 4 to 6 servings would rescale the new text back to 4,
  and a saved multiplier on a recipe that gains a serving count would scale it to 1 serving. Tested in
  `PantryTests.testAnEditKeepsTheSavedScaleOrTakesTheNewServings`.
- 2026-12-16 (T038, maintainer chose mockup A "Inline"): the finish screen shows "Ran out of anything?" between
  the timers and the buttons, listing the in-stock pantry items that covered the cooked version, in recipe
  order, each with its quantity; nothing is selected. Each item has a "Used up" control that becomes a filled
  "Out" (text, not colour, carries the state); a marked item with a quantity gets an optional "Left" field.
  "Mark N Out" applies the selected items as one change (D2-A): out of stock, with the typed quantity if any.
  On `Stale`, nothing is saved and the list is read again with "Your pantry changed while this was open, so
  nothing was saved. Here it is again; check and mark out again." After saving, one line replaces the offer
  ("Garlic is marked out in your pantry, with 2 cloves left."). No offer when nothing matched or the recipe
  changed during the cook; logging the cook is unaffected. The offer belongs to the library session it was
  built in: relock, restore, or replace drops it, and a late apply in an ended session writes nothing. Review
  (gpt-6.2-sol, four rounds, no blocking issues) added: a restored library never gets the old cook's offer,
  even with the same recipe and pantry IDs (the vault controller signals a replace, and the cook stops
  offering until a new cook begins); a reply for a plan that has since changed is dropped; the "changed"
  notice stays even when nothing is left to offer; a failed save keeps the offer and says to try again.
  Mockups: [mockups/offer-a-inline.png](mockups/offer-a-inline.png),
  [mockups/offer-states.png](mockups/offer-states.png).
- 2026-12-14 (after `/speckit-analyze`, wording only, no design change): the source tree also touches
  `apple/FondApp/Sources/CookSessionModel.swift` (the post-cook offer lives in the cook session, research R5)
  and `crates/fond-store/src/vault/tests.rs` (snapshot and export round-trips with pantry rows, SC-005).

## Approval

| Date | Gate | Decision |
| --- | --- | --- |
| 2026-12-14 | Plan | Accepted by the maintainer; PD-1: op `id`; ADR-009 accepted. Implementation not yet authorized |
| 2026-12-14 | Implementation | Authorized by the maintainer (ran `/speckit-implement`); UI tasks still wait on the mockup gates (T022, T032, T038) |
