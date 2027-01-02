# Implementation Plan: Paprika import

**Branch**: `007-paprika-import` | **Date**: 2027-01-02 | **Spec**: [spec.md](spec.md)

**Input**: Feature specification from `specs/007-paprika-import/spec.md` (Accepted 2027-01-02; D1–D4: A)

**Status**: Accepted

## Summary

Bring Paprika import (R-08, journey J7) to the iPhone + Mac app. The owner picks a `.paprikarecipes` file and sees
a preview, and fond imports each recipe as one vault change with its photos, rating, and notes. Recipes with
warnings wait in a device-local review queue that survives relock. Re-import is idempotent on every device through
the existing synced `paprika` source IDs.

The work:

- a streaming, bounded reader and a new lossless converter in `fond-import`;
- a vault module that writes a whole import in one batch, plus migration V004 for device-local review drafts;
- a derived ID for imported notes, so two devices converge (an ADR-025 amendment with a test vector);
- FFI objects like the folder import's;
- SwiftUI screens chosen from rendered mockups, and op-model fixtures.

The review queue is built so URL import (R-09) and capture import (R-10) can reuse it. Details and alternatives are
in [research.md](research.md).

## Technical Context

**Language/Version**: Rust 2024 edition (stable, as CI's `dtolnay/rust-toolchain@stable`); Swift / SwiftUI with Xcode 26

**Primary Dependencies**: existing workspace crates only: `zip` (9, deflate), `flate2`, `serde_json`, `base64`
(0.23, added to `fond-import` from the workspace), `rusqlite` with SQLCipher, `uniffi`, `fond-domain`; Apple ImageIO
and UniformTypeIdentifiers

**Storage**: the app's SQLCipher vault. Synced tables `recipes`, `recipe_revisions`, `sources`, `photos`,
`photo_assets`, `ratings`, `notes` at v1. New device-local `import_drafts` and `import_draft_photos` (V004)

**Testing**: `cargo test` (unit tests in modules, integration tests in `crates/*/tests`), XCTest app tests in
`apple/FondApp/Tests/FondTests`

**Target Platform**: iOS 26 and macOS 26, one multiplatform SwiftUI target (`com.kafkade.fond`)

**Project Type**: mobile and desktop app over a Rust core (Cargo workspace + XcodeGen project)

**Performance Goals**: preview of a 500-recipe export with photos < 10 s and import < 5 min on the owner's iPhone
(SC-002); each vault call < 100 ms on the N-09 baseline (one recipe per call)

**Constraints**: offline, no account, no network at all (N-03, N-13); no plaintext outside the vault (N-02); memory
bounded by one entry (≤ 64 MiB of JSON) plus one recipe's photos (≤ 24 MiB); FFI safety (N-08); one change ≤ 512 KiB
of ops (ADR-025 §6.1; photos travel as assets)

**Scale/Scope**: exports up to 10,000 entries and 4 GiB; 1 new reader and converter, 1 vault module, 1 migration, 2
FFI files, 4 new Swift files, 3 touched screens, 5 fixtures

No unknowns remain. Two format details wait on the owner's real export (quickstart step 0). Neither changes the
design.

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

| Gate (constitution / `AGENTS.md`) | Pre-design | Post-design | How the design meets it |
| --- | --- | --- | --- |
| I. `AGENTS.md` governs | Pass | Pass | No conflict between the Spec Kit templates and `AGENTS.md` found |
| II. Product truth and scope | Pass | Pass | Traces to R-08 (M1.5) and the entity matrix rows for sources and drafts; no document type, share sheet, or network |
| III. Approval gates | Pass | Pass | Spec and plan accepted and implementation authorized 2027-01-02 |
| IV. Evidence over claims | Pass | Pass | Every FR and SC has a command or procedure below; device steps are marked manual |
| V. Git and tracker boundaries | Pass | Pass | Agents stage and propose commits; no PR or issue change without the maintainer |
| VI. Specs are not releases | Pass | Pass | Changelog entry under `Unreleased`; no version bump |
| Local-first, no telemetry (1) | Pass | Pass | No network; photo URLs never fetched |
| Data ownership (2) | Pass | Pass | Imported recipes export with their source in the manifest; the export file is never changed |
| Security and privacy by default (3) | Pass | Pass | Drafts in SQLCipher; no temp files; errors and logs carry no recipe content; plaintext scan extended |
| Family-shared schema (4) | Pass | Pass | Notes and ratings personal (owner in the derived ID); recipes, sources, photos household |
| Cooklang-native (5) | Pass | Pass | Converted text parses back to the Paprika values; untouched recipes re-emit byte for byte; no IDs in text |
| iPhone + Mac first; logic in Rust (6, N-05) | Pass | Pass | Reading, conversion, classification, and writes in Rust; Swift holds the picker, image checks, and UI |
| Import as a superpower (7) | Pass | Pass | Idempotent by synced UID; lossless (FR-007); user edits never overwritten |
| Vault mutation rule (one `ops::Batch` per change) | Pass | Pass | Each recipe, and each draft save, is one batch (research R7) |
| Spec Kit layer (persisted data, FFI, sync ops) | Pass | Pass | This is the required spec; the V004 migration and note identity are recorded here and in the format docs |
| Sync protocol changes update vectors | — | Pass | The `note-source` derived ID gets a vector in `test-vectors/sync-v1/` and an ADR-025 amendment |
| Migrations: released steps never change | Pass | Pass | V004 is a new step with a new fingerprint |
| `PROJECTION_VERSION` | Pass | Pass | Parsing and projection unchanged; the golden test stays green |
| CI required context `CI` unchanged | Pass | Pass | No workflow change; new tests run in existing jobs |

No violations.

## Project Structure

### Documentation (this feature)

```text
specs/007-paprika-import/
├── spec.md
├── plan.md              # this file
├── research.md          # Phase 0
├── data-model.md        # Phase 1
├── quickstart.md        # Phase 1
├── contracts/
│   ├── vault-and-ffi.md
│   └── import-ops-fixtures.md
├── checklists/requirements.md
└── tasks.md             # /speckit-tasks (not created here)
```

### Source Code (repository root)

```text
crates/fond-import/
├── Cargo.toml                   # base64 from the workspace
├── src/paprika/mod.rs           # pub mod reader, app_convert
├── src/paprika/types.rs         # nutritional_info; photo fields read through RawPhotos
├── src/paprika/reader.rs        # NEW: ExportFile, Limits, fingerprints, scan, read
├── src/paprika/app_convert.rs   # NEW: convert() for the app, warnings, markup escaping, YAML metadata
└── tests/paprika_app_test.rs    # NEW: generated exports, round-trip through fond-domain, determinism
crates/fond-store/
├── vault-migrations/V004__import_drafts.sql   # NEW
├── src/vault/mod.rs             # VAULT_STEPS entry 4
├── src/vault/import.rs          # NEW: classify, one-batch import, drafts
├── src/vault/import/tests.rs    # NEW
├── src/vault/recipe.rs          # import_cook_with_photos shares the writer
├── src/vault/journal.rs         # rating and note writers usable inside a batch
├── src/vault/ids.rs             # note_source_id()
├── tests/migration_sets.rs      # V004 fingerprint
├── tests/sync_v1_vectors.rs     # note-source vector
├── tests/import_ops_model.rs    # NEW: fixtures 01-05
└── tests/fixtures/import-ops/*.json           # NEW
crates/fond-ffi/src/
├── lib.rs                       # mod paprika, import
├── paprika.rs                   # NEW: PaprikaExport object and DTOs
└── import.rs                    # NEW: FondVault classify, import, drafts
crates/fond-ffi/tests/
├── paprika.rs                   # NEW (SQLCipher-gated)
└── lifecycle.rs                 # relock during scan, import, and draft save
test-vectors/sync-v1/            # generate.py, vectors.json: note-source derived ID
apple/FondApp/
├── project.yml                  # imported type declarations for .paprikarecipes/.paprikarecipe
└── Sources/
    ├── PaprikaImportModel.swift     # NEW
    ├── PaprikaImportView.swift      # NEW
    ├── ImportReviewModel.swift      # NEW
    ├── ImportReviewViews.swift      # NEW
    ├── PhotoCodec.swift             # storable() moved here
    ├── FolderImportModel.swift      # uses PhotoCodec.storable
    ├── LibraryView.swift            # import menu, empty state, Review Imports destination
    ├── LibraryModel.swift           # owns the two models; draft count; relock
    ├── SettingsView.swift           # Import from Paprika
    └── DesignCapture.swift          # fixtures and scenes for captures
apple/README.md                  # design capture scene list
apple/FondApp/Tests/FondTests/
├── PaprikaImportTests.swift     # NEW
├── ImportReviewTests.swift      # NEW
└── PlaintextAtRestTests.swift, LibraryPerformanceTests.swift, VaultControllerTests.swift, DesignSnapshotTests.swift
docs/vault-format-v1.md          # drafts tables; note identity
docs/adr/025-sync-protocol-v1.md # amendment: note identity for imports
docs/export-format-v1.md         # note: drafts are never exported (format unchanged)
DESIGN.md                        # import and review screens after the finish review
CHANGELOG.md                     # Unreleased: Added Paprika import
```

**Structure Decision**: the existing workspace layout. The CLI's Paprika import (`crates/fond/src/main.rs`,
`paprika/convert.rs`, `paprika/parse.rs`) is not changed beyond the shared type gaining a field.

**Delivery**: two PRs, as for grocery lists and meal planning. PR 1 covers the reader, converter, vault, migration,
note identity with its ADR amendment and vector, fixtures, FFI, and docs. PR 2 covers the app screens, app tests,
`DESIGN.md`, and the changelog. Screens start only after the maintainer picks from rendered mockups (research R9).

## Complexity Tracking

None.

## Architecture decisions

- **ADR-025 amendment (accepted with this plan, 2027-01-02)**: an imported note's identity is derived as
  `["note-source", namespace, key, owner]` (research R6). It is appended as a dated section, like the 2026-12-26
  amendment, with a derived-ID vector. No new ADR: it extends the existing pattern of derived IDs for imported
  recipes, sources, and ratings.
- **Confirmed by the maintainer with this plan**, because each is a behavior the spec left open:
  1. Photos from an import on two offline devices stay as two sets after sync, as for folder import (research R6).
  2. A recipe imported on two devices and then edited on one before sync shows as a conflict to resolve, as for
     folder import today; a derived first-revision ID is left for #195 (research R6).
  3. Paprika text that Cooklang would read as markup is changed minimally, and the recipe goes to review with a
     warning (research R4 rule 5).
  4. `paprika uid`, `paprika hash`, and `import source` are no longer written into the app's recipe text; the
     vault's source row and the export manifest hold the UID (research R4 rule 2).
  5. FR-012's "forgotten" means this device's library is replaced or deleted. Leaving sync keeps the drafts
     (research R5).

## Data, security, and recovery design *(mandatory)*

- **Migrations and compatibility**: V004 adds two device-local tables and no column to existing tables.
  `FORMAT_VERSION` stays 1, as with V002 and V003. A build without V004 refuses a vault migrated past its last
  step, which is acceptable because no real libraries exist yet. Snapshot, export, and sync formats are unchanged,
  apart from the note identity rule: older builds accept a derived note ID, because no receiver checks a note ID's
  version. Projections are unchanged.
- **Failure and interruption handling**:
  - Each recipe import and each draft save is one batch that commits or rolls back whole.
  - Relock invalidates the handle and abandons queued work (N-08), so a call either finished first or fails with
    `Closed` or `Cancelled`.
  - A scan on the caller's thread stops at the next entry when cancelled.
  - The preview is in memory and dropped on relock. Drafts persist.
  - A file changed after the preview gives `ChangedSincePreview` per entry, and nothing is written for it.
  - A file that becomes unreadable mid-import ends the loop with a message; finished recipes stay.
- **Security boundaries**:
  - No new keys or secrets.
  - The export file is read in place through its security scope and `NSFileCoordinator`; nothing is copied.
  - Recipe text, photos, and notes cross the FFI only as fields for the app's own UI.
  - Errors carry rule names, counts, and entry indexes, never titles or text.
  - ZIP entry names are never used as paths, and decompression is bounded.
- **Unchanged guarantees**: existing recipe text and revisions, folder import's behavior, the CLI's Paprika import,
  snapshot and export bytes for existing data, sync envelopes and enrollment, the other entities' fixture results,
  `PROJECTION_VERSION`, and the required `CI` check.

## Verification *(mandatory)*

| Criterion | Command or procedure | Result | Evidence |
| --- | --- | --- | --- |
| FR-001 | `PaprikaImportTests` (pick and import on macOS and iOS Simulator with no network use); quickstart step 5.1 | Pending | |
| FR-002 | `cargo test -p fond-store vault::import` (every status); `--test paprika` (scan groups); `PaprikaImportTests` preview counts | Pending | |
| FR-003 | `vault::import` (same name refused unless allowed; a later item in the file); `PaprikaImportTests` include-as-copy | Pending | |
| FR-004 | `vault::import` (one outbox entry with recipe, source, photos, rating, note; failure writes nothing); fixture 01 shape test | Pass (Rust) | `an_import_writes_recipe_source_photos_rating_and_note_as_one_change`, `a_failure_part_way_writes_nothing`, `the_api_writes_the_fixture_ops` (2027-01-02) |
| FR-005 | `vault::import` (re-import after edit and after delete writes nothing; a source row from another device counts) | Pass (Rust) | `re_import_after_an_edit_or_a_delete_writes_nothing`, `a_source_row_from_another_device_counts_as_imported`, `reimport_recognizes_imported_and_deleted_recipes_and_writes_nothing` (2027-01-02) |
| FR-006 | `cargo test -p fond-store --test import_ops_model` (fixtures 01–05); `--test sync_v1_vectors` | Pass | `import_ops_model` fixtures 01–05 in every delivery order; `imported_note_ids_match_the_note_source_vector` (2027-01-02) |
| FR-007 | `cargo test -p fond-import paprika` (every field from research R1 found in text, rating, or note) | Pass (automated) | `paprika_app_test` field round-trip cases (2027-01-02); final after T004 |
| FR-008 | `cargo test -p fond-import paprika` (sections kept; every ingredient line present; unreadable lines keep full text) | Pass (automated) | `paprika_app_test` `sections_kept_and_every_ingredient_line_present` (2027-01-02) |
| FR-009 | `cargo test -p fond-import paprika` (each warning); `PaprikaImportTests` (a photo rejected by ImageIO adds a warning) | Pending | |
| FR-010 | `vault::import` and `ImportReviewTests` (clean recipes saved, warned ones queued; edit, save, discard) | Pending | |
| FR-011 | `vault::import` (save a draft whose source arrived meanwhile: draft removed, nothing written) | Pass (Rust) | `a_draft_whose_source_arrived_meanwhile_is_removed_and_nothing_is_written`, `saving_a_draft_imported_meanwhile_removes_it_and_writes_nothing` (2027-01-02) |
| FR-012 | `vault::import` (drafts not in ops, snapshots, exports, `is_populated`; kept across reopen); `VaultControllerTests` (kept across relock) | Pending | |
| FR-013 | `cargo test -p fond-import paprika` (photo limits; no network code path); `PaprikaImportTests` (downsizing, 24 MiB cap) | Pending | |
| FR-014 | `--test lifecycle` and `VaultControllerTests` (relock mid-import keeps whole recipes); `PaprikaImportTests` Stop then re-import | Pending | |
| FR-015 | `PlaintextAtRestTests` with Paprika markers; review: no file writes in the reader; summary text | Pending | |
| FR-016 | `cargo test -p fond-import paprika` (wrong kind, over limits, `../` and absolute entry names, gzip bomb) | Pass | `paprika_app_test` reader cases, including the gzip bomb and `../` entry names (2027-01-02) |
| FR-017 | `PaprikaImportTests` (summary counts and lists) | Pending | |
| FR-018 | `vault::` export round-trip with imported recipes; `PaprikaImportTests` (search finds an imported word) | Pending | |
| FR-019 | VoiceOver and Dynamic Type pass (quickstart step 5.9, both devices); captures at accessibility sizes | Pending | |
| SC-001 | Quickstart steps 5.1–5.3 on the owner's export: summary counts add up to the file's recipe count | Pending | |
| SC-002 | `LibraryPerformanceTests` 500-recipe export (macOS, iOS Simulator); quickstart steps 5.1 and 5.3 timed on the owner's iPhone | Pending | |
| SC-003 | `vault::import` re-import test; quickstart step 5.7 | Pending | |
| SC-004 | `--test import_ops_model` fixture 02 in every delivery order; devices in M2 | Pass (fixtures) | `import_ops_model` fixture 02 in every delivery order; devices in M2 (2027-01-02) |
| SC-005 | `cargo test -p fond-import paprika` round-trip of every field; quickstart step 5.4 | Pass (automated) | `paprika_app_test` round-trip of every field (2027-01-02); owner step pending |
| SC-006 | `PlaintextAtRestTests` after importing a marked fixture, drafts included | Pending | |
| SC-007 | `vault::` round-trip: imported recipes re-emit byte-identical and survive export and import into a clean vault | Pass (Rust) | `paprika_app_test` lossless re-emit; `imported_recipes_round_trip_through_snapshots_and_open_exports_without_drafts` (2027-01-02) |

## Revisions

- 2027-01-02 (from `/speckit-analyze`, accepted by the maintainer: "do it for all issues"): a second recipe in the
  file with an earlier recipe's name is "same name", left out by default (F1, option a, matching folder import and
  D4); FR-002 names the "waiting for review" group (F3); FR-012 reads "replaced or deleted on this device" (F2);
  the spec lists the markup edge case (A1); `add_import_draft` stores `allow_same_name` and `save_import_draft`
  uses it (U1); T045 also measures peak memory (C1); T028 covers a file that becomes unreadable mid-import (C2);
  `too_long` comes from the vault's classification (I1); `apple/README.md` joins the file list (I2).
- 2027-01-02 (PR 1, found while building; **for the maintainer's review**):
  - **Directions**: each non-blank line of Paprika's directions is one step (research R4 said paragraphs split by
    blank lines). Paprika keeps one step per line, as other importers read it; splitting by paragraph would have
    made a whole recipe one step in cook mode. T004's real export confirms it.
  - **Notes over 32 KiB**: the vault's note limit is 32 KiB, so an entry whose notes are longer is listed as "can't
    import: too large" in the preview rather than failing at import. Nothing is dropped silently.
  - **Markup**: escaped with Cooklang's backslash (`\@`), which reads back as the original character, instead of
    inserting a space (research R4 rule 5); the step text shows exactly what Paprika said.
  - **Warnings**: an ingredient line with no amount ("salt to taste") isn't warned about, only one whose amount
    can't be read ("2 - 3 eggs"); the web photo link warning shows only when no photo from the file was kept, so
    ordinary web-saved recipes don't all go to review.
  - **Export**: sources travel in the open export's `overlay.json`, where the format already keeps them, not in
    `manifest.json` (FR-018's "manifest" means the export's ID and source records).
  - **Interfaces**: `NewImport` has a `title` (drafts need one); `Read::Entry` carries the UID; scan items carry
    the ZIP entry name for messages; draft times cross the FFI as Unix seconds; the reader skips macOS `__MACOSX/`
    and `._` entries; more than 10,000 entries truncates the scan (flagged) rather than refusing the file.

## Approval

| Date | Gate | Decision |
| --- | --- | --- |
| 2027-01-02 | Plan | Accepted by the maintainer ("accept"), including the ADR-025 note-identity amendment and the five behaviors under Architecture decisions |
| 2027-01-02 | Implementation | Authorized by the maintainer (ran `/speckit-implement`) |
