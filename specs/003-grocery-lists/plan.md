# Implementation Plan: Grocery lists (pantry-aware, aisle-grouped, checkable)

**Branch**: `grocery-list` (created by the maintainer; spec directory `specs/003-grocery-lists`) | **Date**: 2026-12-23 | **Spec**: [spec.md](spec.md)

**Input**: Feature specification from `specs/003-grocery-lists/spec.md` (Accepted 2026-12-23; D1–D5: A)

**Status**: Accepted

## Summary

Bring grocery lists (R-12, journey J8) to the iPhone + Mac app: one checkable list grouped by store aisle,
recipes added through a pantry-aware review, and an optional confirmed restock of the pantry when checked
items are cleared. The data, op shapes, snapshot columns, and export overlay already exist at v1, so nothing
persisted changes. The work is: aisle placement and line grouping in `fond-core`; a typed vault module that
makes every grocery action one transaction; FFI methods (including a review that reuses the card's scaling and
the pantry coverage rule); SwiftUI screens chosen from rendered mockups; and the M1.5 sync gate as op-model
fixtures on a reference model shared with the pantry. Adding a meal plan to the list is #191. Design details and
alternatives are in [research.md](research.md).

## Technical Context

**Language/Version**: Rust 2024 edition (stable, as CI's `dtolnay/rust-toolchain@stable`); Swift / SwiftUI with Xcode 26

**Primary Dependencies**: existing only: `rusqlite` with SQLCipher, `uniffi`, `fond-domain` (Cooklang parse), `fond-core` (scaling, quantities, pantry coverage); no new crates

**Storage**: the app's SQLCipher vault (`crates/fond-store/src/vault`), tables `grocery_lists` and `grocery_items` from `V001__vault_format_v1.sql`; no migration

**Testing**: `cargo test` (unit tests in modules, integration tests in `crates/*/tests`), XCTest app tests in `apple/FondApp/Tests/FondTests`

**Target Platform**: iOS 26 and macOS 26, one multiplatform SwiftUI target (`com.kafkade.fond`)

**Project Type**: mobile and desktop app over a Rust core (Cargo workspace + XcodeGen project)

**Performance Goals**: list, each item action, Add to Groceries for a 30-ingredient recipe, and Clear Checked < 100 ms with 300 items and 500 pantry items on the N-09 baseline library (SC-003)

**Constraints**: offline, no account (N-03); no plaintext outside the vault (N-02); FFI safety (N-08); no format or protocol change; deterministic aisles and lines across devices

**Scale/Scope**: ≤ ~300 grocery items, ≤ ~500 pantry items, ≤ ~3,000 recipes; 1 core module, 1 vault module, 1 FFI file, 1 Swift model, 1 new and 2 touched screens, 15 fixtures

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

| Gate (constitution / `AGENTS.md`) | Pre-design | Post-design | How the design meets it |
| --- | --- | --- | --- |
| I. `AGENTS.md` governs | Pass | Pass | No conflict between the Spec Kit templates and `AGENTS.md` found |
| II. Product truth and scope | Pass | Pass | Traces to R-12 (M1.5) minus the meal plan (#191), R-14, R-15, R-16/R-17 (M2); reads R-11 |
| III. Approval gates | Pass | Pass | Spec and plan accepted 2026-12-23; implementation needs its own authorization |
| IV. Evidence over claims | Pass | Pass | Every FR and SC has a command or procedure below; device steps marked manual |
| V. Git and tracker boundaries | Pass | Pass | Works on the maintainer's `grocery-list` branch; agents never commit, push the default branch, or change PRs or issues unasked (`AGENTS.md`, Git Policy) |
| VI. Specs are not releases | Pass | Pass | Changelog entry under `Unreleased` at implementation; no version bump |
| Local-first, data ownership, no telemetry | Pass | Pass | No network; data in the vault; export unchanged |
| Security and privacy by default | Pass | Pass | No new keys; nothing outside SQLCipher; errors name rules, not content; plaintext scan extended |
| Family-shared schema | Pass | Pass | Lists and items are household-scoped (existing schema) |
| Cooklang-native | Pass | Pass | The review only reads parsed text; never writes recipes |
| iPhone + Mac first; logic in Rust (N-05) | Pass | Pass | Aisles, lines, sums, review, and restock matching in Rust; Swift holds UI |
| Vault mutation rule (one `ops::Batch` per change) | Pass | Pass | Every action is one batch (data-model action table) |
| Persisted formats and protocol unchanged | Pass | Pass | No migration, field, or version change; one-list view needs no protocol change (research R2) |
| CI required context `CI` unchanged | Pass | Pass | No workflow change; new tests run in existing jobs |

No violations; Complexity Tracking is empty.

## Project Structure

### Documentation (this feature)

```text
specs/003-grocery-lists/
├── spec.md
├── plan.md              # this file
├── research.md          # Phase 0
├── data-model.md        # Phase 1
├── quickstart.md        # Phase 1
├── contracts/
│   ├── vault-and-ffi.md
│   └── grocery-ops-fixtures.md
├── checklists/
│   ├── requirements.md
│   └── owner-walkthrough.md   # T051
├── mockups/                   # T022, T034, T042
└── tasks.md             # /speckit-tasks (not created here)
```

### Source Code (repository root)

```text
crates/fond-core/src/
├── lib.rs                       # pub mod grocery
└── grocery.rs                   # NEW: aisles, aisle_for, lines (grouping and sums), unit tests
crates/fond-store/src/vault/
├── mod.rs                       # mod grocery; re-exports
├── grocery.rs                   # NEW: typed grocery API, one Batch per action
└── grocery/tests.rs             # NEW: behavior and op-shape tests
crates/fond-store/tests/
├── common/ops_model.rs          # NEW: reference §6.6 model moved out of pantry_ops_model.rs
├── pantry_ops_model.rs          # uses common/ops_model.rs; fixtures and assertions unchanged
├── grocery_ops_model.rs         # NEW: fixtures 01–15, permutations + duplicates
└── fixtures/grocery-ops/*.json  # NEW
crates/fond-ffi/src/
├── lib.rs                       # mod grocery
└── grocery.rs                   # NEW: FondVault grocery methods, grocery_review, DTOs
crates/fond-ffi/tests/
├── grocery.rs                   # NEW (SQLCipher-gated, as pantry.rs)
└── lifecycle.rs                 # grocery cases added
apple/FondApp/Sources/
├── GroceryModel.swift           # NEW
├── GroceryViews.swift           # NEW: list, editor, review sheet, restock sheet, Undo bar
├── LibraryView.swift            # Groceries destination (sidebar and compact toolbar)
├── RecipeView.swift             # Add to Groceries
└── DesignCapture.swift          # grocery fixture for design captures
apple/FondApp/Tests/FondTests/
├── GroceryTests.swift           # NEW
├── PlaintextAtRestTests.swift, LibraryPerformanceTests.swift, VaultControllerTests.swift, DesignSnapshotTests.swift  # grocery cases added
docs/vault-format-v1.md          # note the typed grocery API (format unchanged)
DESIGN.md                        # Groceries section after the finish review
CHANGELOG.md                     # Unreleased: Added grocery lists
```

**Structure Decision**: the existing workspace layout. Rust changes stay in the active crates (`fond-core`,
`fond-store`, `fond-ffi`), app changes in the one `FondApp` target. The CLI's `crates/fond-store/src/
grocery.rs` is not touched (research R3).

**Delivery**: two PRs. PR 1: `fond-core` grocery module, vault module, shared ops model and grocery fixtures,
docs. PR 2: FFI, app screens, app tests, changelog. UI tasks start only after the maintainer picks from
rendered mockups (research R9).

## Complexity Tracking

None.

## Architecture decisions

- No new ADR. [ADR-009](../../docs/adr/009-pantry-model.md) (accepted 2026-12-14) governs pantry-aware
  grocery generation and confirmed pantry changes; [ADR-025](../../docs/adr/025-sync-protocol-v1.md) is used
  as written (research R2 avoids a protocol change). [ADR-007](../../docs/adr/007-unit-conversion.md) stays
  Proposed: this feature converts no units and sums only equal units (research R4).
- No plan decision needs the maintainer beyond the spec's D1–D5 and the mockup choice during implementation.

## Data, security, and recovery design *(mandatory)*

- **Migrations and compatibility**: none. `grocery_lists`, `grocery_items`, their op shapes, snapshot v1
  columns, and export v1 overlay are unchanged; existing rows (written by tests or the generic API) are read as
  is, and unknown aisle text displays under Other without being rewritten. Older builds read everything this
  feature writes.
- **Failure and interruption handling**: each action is one `ops::Batch` (rows, op drafts, outbox, HLC) that
  commits or rolls back whole. FFI calls run on the vault handle; relock and replacement invalidate it and
  abandon queued work (N-08), so a call either finished before relock or fails with `Closed`/`Cancelled`.
  Clear with restock re-checks the pantry items inside its transaction and returns `Stale` without writing.
  The review, the restock sheet, and Undo IDs are in memory only and are dropped on relock or exit.
- **Security boundaries**: no new keys or secrets. Grocery text crosses the FFI only as DTO fields to the app's
  own UI; it never reaches logs, notifications, widgets, or the network except inside sync envelopes. Errors
  carry field and rule names only. Review parsing and scaling run under the existing panic guard.
- **Unchanged guarantees**: recipe text and revisions (the review only reads), pantry behavior except a
  confirmed restock, other entities, snapshot and export bytes for existing data, sync envelopes and
  enrollment, the pantry fixtures' results, the CLI home, and the required `CI` check.

## Verification *(mandatory)*

| Criterion | Command or procedure | Result | Evidence |
| --- | --- | --- | --- |
| FR-001 | `cargo test -p fond-store vault::grocery` (add with name only; quantity and unit kept as typed) | Pass (core) | `the_first_add_creates_the_list_and_later_adds_reuse_it` (2026-12-23) |
| FR-002 | `cargo test -p fond-core grocery` (aisle table, Other, determinism) and the move test in `vault::grocery` | Pass | `names_go_to_the_expected_aisle`, `line_actions_touch_only_seen_items_that_differ`, `GroceryTests` move (2026-12-23) |
| FR-003 | `cargo test -p fond-core grocery` (line order, In Cart) and `GroceryTests` list view | Pass | `items_group_by_name_and_checked_state_in_shop_order`; `testItemsGroupByAisleAndCombineAndCheckingMovesALineToTheCart` (2026-12-23) |
| FR-004 | `vault::grocery` check/uncheck tests; `GroceryTests` relaunch and relock; snapshot round trip | Pass | `testTheListAndCheckedStateSurviveRelaunchAndRelockForgetsThem`; snapshot round-trip test (2026-12-23) |
| FR-005 | `vault::grocery` edit, delete, clear, restore tests; `GroceryTests` Undo | Pass | `vault::grocery`; `testDeleteAndClearCanBeUndone` (2026-12-23) |
| FR-006 | `cargo test -p fond-core grocery` lines table (sums, side by side, checked split, recipes) | Pass (core) | `exact_quantities_in_one_unit_are_added_exactly`, `items_group_by_name_and_checked_state_in_shop_order` (2026-12-23) |
| FR-007 | `cargo test -p fond-ffi --features sqlcipher --test grocery` review cases; `GroceryTests` confirm and cancel | Pass | `crates/fond-ffi/tests/grocery.rs` review cases; `testTheReviewSelectsWhatThePantryLacksAndAddsOnlyWhatIsConfirmed` (2026-12-23) |
| FR-008 | Same fixture recipe and pantry through `pantry_coverage` and `grocery_review`: equal matches | Pass | review cases compared with `pantry_coverage` in `crates/fond-ffi/tests/grocery.rs` (2026-12-23) |
| FR-009 | `vault::grocery` remove-recipe test (hand-added and other recipes' items stay) | Pass (core) | `a_recipes_items_are_added_and_removed_together` (2026-12-23) |
| FR-010 | `vault::grocery` clear-with-restock, skip, and `Stale` tests; test that no other grocery action writes pantry ops | Pass | restock tests in `vault::grocery`; three restock-offer tests in `GroceryTests` (2026-12-23) |
| FR-011 | Shape tests: each action leaves one outbox entry with the expected ops (`vault::grocery`) | Pass | `the_api_writes_the_single_device_fixture_ops` (fixtures 01–09) (2026-12-23) |
| FR-012 | `cargo test -p fond-store vault::` export and snapshot tests with deleted grocery items | Pass | `grocery_items_round_trip_through_snapshots_and_open_exports` (2026-12-23) |
| FR-013 | `PlaintextAtRestTests.swift` grocery markers; review of error messages | Pass | `PlaintextAtRestTests` on macOS and iOS Simulator (2026-12-23) |
| FR-014 | Quickstart step 8 (airplane mode, no Apple Account) | Pending | |
| FR-015 | VoiceOver and Dynamic Type pass on grocery screens (quickstart step 11, both devices) | Pending | |
| FR-016 | `Fond` scheme tests on macOS and iOS Simulator (CI `apple` job) | Pass (local) | 143 passed on macOS, 144 on iOS Simulator, 0 failed; CI runs on the pull request (2026-12-23) |
| FR-017 | `cargo test -p fond-store --test grocery_ops_model` (fixtures 01–15) | Pass | 15 fixtures passed (2026-12-23) |
| FR-018 | `cargo test -p fond-ffi --features sqlcipher --test lifecycle` grocery cases; `VaultControllerTests` relock and restore during a grocery action | Pass | `tests/lifecycle.rs` grocery cases; two `VaultControllerTests` grocery cases (2026-12-23) |
| SC-001 | Quickstart steps 1–2 timed by hand | Pending | |
| SC-002 | Quickstart step 4 timed by hand (12-ingredient recipe) | Pending | |
| SC-003 | `LibraryPerformanceTests.swift` grocery cases (Simulator, macOS) and quickstart step 10 on owner devices | Pass (Simulator, macOS) | slowest warm median 7.2 ms (clear 150 items, Simulator), measured at the FFI; owner devices pending (2026-12-23) |
| SC-004 | `cargo test -p fond-core grocery` aisle table; FFI review fixture; `GroceryTests` on both platforms | Pass | aisle table, FFI review fixture, and `GroceryTests` on both platforms (2026-12-23) |
| SC-005 | `cargo test -p fond-core grocery` lines table | Pass (core) | `exact_quantities_in_one_unit_are_added_exactly`, `anything_inexact_is_listed_side_by_side_as_typed` (2026-12-23) |
| SC-006 | Snapshot and open-export round-trip tests with grocery rows (`vault::` tests) and quickstart step 9 | Pass (automated) | round-trip test above; owner-device step pending (2026-12-23) |
| SC-007 | `PlaintextAtRestTests.swift` with name, quantity, and unit markers | Pass | `PlaintextAtRestTests` with name, quantity, and unit markers (2026-12-23) |
| SC-008 | `cargo test -p fond-store --test grocery_ops_model` (all permutations and duplicates) | Pass | every permutation and duplicate delivery, up to 720 orders per fixture (2026-12-23) |
| SC-009 | `cargo test -p fond-ffi --features sqlcipher --test lifecycle` and `VaultControllerTests.swift` | Pass | as FR-018 (2026-12-23) |
| SC-010 | FR-010 tests plus dogfood review | Pending | |

## Revisions

- **Approved 2026-12-23 (T014; proposed the same day):** sums are exact fractions
  written by `fond_core::grocery`, not by `quantity::format_quantity` (research R4). That function rounds to the
  nearest kitchen fraction, so 1.1 kg + 0.25 kg would read "1 1/3 kg" and 1/5 + 1/5 "5/12", which SC-005 and D2-A
  rule out. A sum is a decimal when any part was typed as one ("1.35 kg"), otherwise a mixed fraction ("1 1/2").
  "1,000" is treated as ambiguous and never summed.
- 2026-12-23 (T013, within the spec's "the plan may refine its rules"): the aisle rule is a phrase table where the
  longest phrase wins, then the rightmost, instead of the CLI's ordered keyword checks. The CLI's order puts "garlic
  cloves" in spices, "corn tortillas" and "orange juice" in produce, and "frozen peas" in produce.
- 2026-12-23 (structure only): `fond-store` now depends on `fond-core` for the aisle, name, and pantry-matching
  rules (no cycle; no new external crate). `normalized_name` moved to `fond_core::name` and is re-exported, so
  identity and grouping share one definition; the ADR-025 derived-ID vectors still pass.
- 2026-12-23 (contract details): `grocery_delete`, `grocery_remove_recipe`, and a clear return the IDs removed, for
  Undo; restock candidates are listed once per pantry item with the checked items that match it. Fixture 13's
  concurrent write is an uncheck, because clear only removes checked items.
- 2026-12-23 (T022, maintainer's choice; rendering accepted the same day): the list is mockup A, "Aisle walk", by
  default, and on iPhone a **Store Mode** toggle in the toolbar switches it to mockup D (bigger rows and aisle
  heads, "3 in cart" and Clear in a bar at the bottom). The Mac has only A and no toggle. iPad
  behaves like the Mac; the toggle is remembered on the device until it's turned off, as a setting (never synced,
  no list content); both modes show the same list and actions. Mockups:
  [list](mockups/groceries-list.png), [Store Mode](mockups/groceries-store-mode.png),
  [states](mockups/groceries-states.png).
- 2026-12-23 (T034, maintainer chose mockup A "Sorted sheet"): Add to Groceries is a borderless olive button beside
  the Ingredients heading, as Add Note is beside Notes. It opens a sheet with Cancel and "Add 2" (the number
  selected), the recipe and its servings, then To Buy (selected), In Your Pantry (unselected, "as Rice" when the
  pantry name differs), and Optional (unselected), each with its count. A row already to buy says "Already on your
  list" and keeps its selection. With an empty pantry everything but optional items is selected; when the pantry
  covers everything, nothing is, and Add is disabled until a row is chosen. After adding, the recipe shows "2 items
  added." with Show List. Mockups: [button](mockups/add-entry.png), [sheet](mockups/add-a-sorted-sheet.png),
  [states](mockups/add-states.png).
- 2026-12-23 (T042, maintainer chose mockup A "Sheet when you clear"): when a checked item matches an out-of-stock
  pantry item, Clear opens "Back in stock?" ("These are out in your pantry. Select what you bought."), a half-height
  sheet on iPhone and a small sheet on Mac and iPad, listing the pantry items with none selected. Its one button
  reads **Clear**, or **Clear and Restock 2** with the number selected. Dismissing the sheet clears without
  restocking (spec US3 scenario 2), so there is no Cancel. The list then shows "5 items cleared." with Undo, which
  brings back the grocery items and not the restock (research R6). With no match, Clear runs at once. Mockups:
  [iPhone](mockups/restock-a-sheet.png), [Mac](mockups/restock-a-mac.png).
- 2026-12-23 (implementation): the list's DTOs carry each recipe's title, so `GroceryView` gained `titles`. The item
  editor shows one row per stored amount, as drawn; choosing one opens Edit Item with its name, quantity, and unit,
  saved in one transaction, and Remove when the line has others. Messages count list rows, not stored amounts. The
  Add alert takes an optional quantity and unit. At compact width, Show List opens the list as a sheet with Done.
- 2026-12-23 (T049 finish review): the Store Mode bar and Undo notice are solid instead of glass, so list text never
  shows through; Store Mode rows are 56 pt as drawn; More is a menu with Remove Recipe at the trailing edge; Store
  Mode is hidden while the list is empty.

## Approval

| Date | Gate | Decision |
| --- | --- | --- |
| 2026-12-23 | Plan | Accepted by the maintainer ("accept plan") |
| 2026-12-23 | Implementation | Authorized by the maintainer (ran `/speckit-implement`) |
| 2026-12-23 | Revisions (exact sums and the plan as revised) | Accepted by the maintainer ("approve plan and exact sums") |
