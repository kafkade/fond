---

description: "Tasks for 007-paprika-import"
---

# Tasks: Paprika import

**Input**: Design documents from `specs/007-paprika-import/`

**Prerequisites**: [plan.md](plan.md) (Accepted 2027-01-02), [spec.md](spec.md) (Accepted 2027-01-02), [research.md](research.md), [data-model.md](data-model.md), [contracts/](contracts/), [quickstart.md](quickstart.md)

**Tests**: Included. The plan's Verification table names a check for every FR and SC, and the contracts require
op-model fixtures (FR-006). Within a story, write the tests first and see them fail.

**Organization**: Tasks are grouped by user story. Each task is tagged **(PR 1)** or **(PR 2)** by section, following
the plan's delivery: PR 1 is the reader, converter, vault, migration, note identity, fixtures, FFI, and docs; PR 2 is
the app, app tests, `DESIGN.md`, and the changelog.

**Authorization**: these tasks don't authorize implementation. It starts when the maintainer says so, on branch
`007-paprika-import`.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: can run in parallel (different files, no dependency on an unfinished task)
- **[Story]**: US1 (bring the library in), US2 (review recipes that need a look), US3 (import again without duplicates)

## Phase 1: Setup

**Purpose**: Empty modules and dependencies, so later tasks touch separate files

- [x] T001 [P] Add `base64.workspace = true` and empty modules `reader` and `app_convert` (contract: [vault-and-ffi.md](contracts/vault-and-ffi.md)) in `crates/fond-import/Cargo.toml`, `crates/fond-import/src/paprika/mod.rs`, new `crates/fond-import/src/paprika/reader.rs`, and new `crates/fond-import/src/paprika/app_convert.rs` (PR 1) (verified 2027-01-02: modules compile; `cargo test -p fond-import` passed)
- [x] T002 [P] Add `mod import;` with its test module and re-exports in `crates/fond-store/src/vault/mod.rs`, new `crates/fond-store/src/vault/import.rs`, and new `crates/fond-store/src/vault/import/tests.rs` (PR 1) (verified 2027-01-02: `vault::import` module and tests compile and pass)
- [x] T003 [P] Add `mod paprika;` and `mod import;` in `crates/fond-ffi/src/lib.rs`, new `crates/fond-ffi/src/paprika.rs`, and new `crates/fond-ffi/src/import.rs` (PR 1) (verified 2027-01-02: `fond-ffi` builds with `paprika` and `import` modules)

---

## Phase 2: Foundational (blocks all stories)

**Purpose**: Reading and converting an export, the drafts tables, the note identity, shared writers, and the fixture
test that every story uses

- [ ] T004 Owner check: run [quickstart.md](quickstart.md) §0 on a small real export; record in [research.md](research.md) R1 whether trashed recipes appear and the gallery objects' keys, and revise the plan if either changes the design (maintainer; blocks T008 being final, not T005–T007)
- [x] T005 [P] Write reader tests with exports generated in test code (JSON → gzip → ZIP, research R11; no binary fixtures): kind from first bytes for `.paprikarecipes` and `.paprikarecipe`; a renamed or non-export file refused; subfolders read; directories and non-recipe entries skipped and counted; a corrupt, truncated, or non-JSON entry becomes that item's problem while the rest read; over-limit file, entry count, and gunzip size (a gzip bomb stops at the limit); `../` and absolute entry names never touch the file system; a changed entry gives `ChangedSincePreview`; cancel stops at the next entry (FR-016, FR-014) in new `crates/fond-import/tests/paprika_app_test.rs` (PR 1) (verified 2027-01-02: `paprika_app_test` reader cases, including `a_gzip_bomb_stops_at_the_limit`; 31 passed)
- [x] T006 Implement `ExportFile`, `Limits`, `scan` without conversion, and `read` (research R2; data-model.md `PaprikaEntry.index`, `PaprikaEntry.fingerprint`, `PaprikaEntry.uid`, `PaprikaEntry.name`), and in `types.rs` add `nutritional_info` and read `photo_data` and `photos[].data` only through a new `RawPhotos`, so `extra` never holds photo strings (research R1), in `crates/fond-import/src/paprika/reader.rs` and `crates/fond-import/src/paprika/types.rs` (after T005) (verified 2027-01-02: `cargo test -p fond-import` 94 + 31 + 14 + 12 passed)
- [x] T007 [P] Write converter tests: every field in research R1's table reaches metadata, rating, or note and parses back through `fond-domain` to the Paprika value, including multi-line, quoted, and colon-bearing values (FR-007, SC-005); ingredient and direction sections kept and every ingredient line present, unreadable lines with their full text and a warning (FR-008); each markup case in research R4 rule 5 adds no ingredient, cookware, or timer and adds a warning; each warning in R4 rule 7 (FR-009); no `paprika uid`, `paprika hash`, or `import source` in the text; rating 0 gives none; a blank note gives none; main photo first, identical images kept once, more than 8 photos warns; photo URLs named in a warning; the same entry converts to identical bytes twice (R4 rule 6); the emitted text re-emits byte-identical through `fond-domain` (SC-007), in `crates/fond-import/tests/paprika_app_test.rs` (PR 1) (verified 2027-01-02: `paprika_app_test` converter cases parse back through `fond-domain` and cooklang; see plan Revisions for the one-step-per-line rule)
- [x] T008 Implement `convert` (research R4; data-model.md `Converted.title`, `Converted.slug`, `Converted.text`, `Converted.warnings`, `Converted.rating`, `Converted.note`, `Converted.photos`) in `crates/fond-import/src/paprika/app_convert.rs` (after T007; final after T004) (verified 2027-01-02: `cargo test -p fond-import --test paprika_app_test` 31 passed; final after T004)
- [x] T009 Make `scan` convert each entry into a `ScanItem` with its warnings and problem (research R3; data-model.md `PreviewItem.index`, `PreviewItem.fingerprint`, `PreviewItem.uid`, `PreviewItem.title`, `PreviewItem.slug`, `PreviewItem.warnings`, `PreviewItem.photo_count`, `PreviewItem.text_json_len`, `PreviewItem.reason`, and the duplicate-UID rule under `PreviewItem`) in `crates/fond-import/src/paprika/reader.rs` (after T006, T008) (verified 2027-01-02: scan items carry warnings, photo counts, text lengths, and problems; `paprika_app_test` passed)
- [x] T010 [P] Confirm the CLI's Paprika import is unchanged: `cargo test -p fond-import --test paprika_import_test` and the CLI's Paprika cases in `crates/fond/tests/cli_test.rs` pass without edits (PR 1, after T006) (verified 2027-01-02: `paprika_import_test` 14 passed and `cargo test -p fond --test cli_test` 150 passed; one line added to `crates/fond/src/main.rs` for the new field)
- [x] T011 [P] Add migration `V004__import_drafts.sql` with `import_drafts` and `import_draft_photos` (data-model.md `import_drafts.id`, `import_drafts.namespace`, `import_drafts.key`, `import_drafts.title`, `import_drafts.slug`, `import_drafts.allow_same_name`, `import_drafts.text`, `import_drafts.warnings`, `import_drafts.rating`, `import_drafts.note`, `import_drafts.label`, `import_drafts.created_at`, `import_draft_photos.draft`, `import_draft_photos.pos`, `import_draft_photos.bytes`), step 4 in `VAULT_STEPS`, and its fingerprint, in new `crates/fond-store/vault-migrations/V004__import_drafts.sql`, `crates/fond-store/src/vault/mod.rs`, and `crates/fond-store/tests/migration_sets.rs`; `FORMAT_VERSION` stays 1 (PR 1) (verified 2027-01-02: `--test migration_sets` 2 passed (step 4 fingerprint `0xa07a_76a1_8779_4df4`); `FORMAT_VERSION` 1)
- [x] T012 [P] Add the `note-source` derived ID (research R6; data-model.md "Synced entities" `note`): `note_source_id(source, owner)` in `crates/fond-store/src/vault/ids.rs`, a vector in `test-vectors/sync-v1/generate.py` and regenerated `test-vectors/sync-v1/vectors.json`, its check in `crates/fond-store/tests/sync_v1_vectors.rs`, and the dated amendment to §6.3's `note` identity in `docs/adr/025-sync-protocol-v1.md` (PR 1) (verified 2027-01-02: `sync_v1_vectors::imported_note_ids_match_the_note_source_vector`; `vectors.json` diff is only the added vector; ADR-025 amendment added)
- [x] T013 [P] Split the rating and note writers so they can run inside a caller's `ops::Batch`; `set_rating` and `add_note` keep their behavior (`cargo test -p fond-store vault::` journal tests pass unchanged) in `crates/fond-store/src/vault/journal.rs` (PR 1) (verified 2027-01-02: `rate_in` and `note_in`; journal tests unchanged and passing)
- [x] T014 Extract the shared import writer (source check, same-name check, photo limits, recipe, source, photos) from `import_cook_with_photos`, which keeps its behavior, in `crates/fond-store/src/vault/recipe.rs` (PR 1, after T002) (verified 2027-01-02: `import_photos_in` shared; folder import tests unchanged and passing)
- [x] T015 [P] Write the fixture test: the fields in [import-ops-fixtures.md](contracts/import-ops-fixtures.md), every permutation and duplicate, and the byte-identical `rev` text check for the two-device fixtures, in new `crates/fond-store/tests/import_ops_model.rs` (PR 1; it fails until T017 and T037 add the fixtures) (verified 2027-01-02: `--test import_ops_model` 2 passed with all five fixtures)

**Checkpoint**: an export can be read and converted, drafts have a home, and imported notes have a derived ID

---

## Phase 3: User Story 1 - Bring the Paprika library in (Priority: P1) 🎯 MVP

**Goal**: Pick an export, see the preview, and import it: clean recipes into the library, warned ones into the queue

**Independent Test**: import a generated 50-recipe export (photos, categories, ratings, notes, no-UID, broken entry,
oversized photo) into an empty vault in airplane mode; the preview counts match; the library holds the expected
recipes, photos, tags, ratings, and notes; the summary lists every recipe not imported, with its reason

### Vault and FFI (PR 1)

- [x] T016 [US1] Write vault tests: `classify_imports` gives `New`, `SameName` (library, or an earlier recipe in the file, left out by default), `TooLong`, and `WaitingForReview`; `import_with_extras` writes recipe, source, photos, rating, and note as one outbox entry; a taken slug writes nothing unless allowed; photo count and size limits refuse before writing; a failure part-way writes nothing; `add_import_draft` adds one draft per source, keeps `allow_same_name`, and reports `AlreadyWaiting` and `Existing` (FR-002, FR-003, FR-004, FR-010, FR-013, FR-014) in `crates/fond-store/src/vault/import/tests.rs` (after T002) (verified 2027-01-02: `classify_gives_every_status_in_order`, `an_import_writes_recipe_source_photos_rating_and_note_as_one_change`, `a_taken_slug_writes_nothing_unless_a_copy_is_allowed`, `limits_refuse_before_anything_is_written`, `a_failure_part_way_writes_nothing`, `drafts_are_one_per_source_keep_their_choice_and_write_no_ops`)
- [x] T017 [P] [US1] Write fixtures 01, 02, and 05 per [import-ops-fixtures.md](contracts/import-ops-fixtures.md) in `crates/fond-store/tests/fixtures/import-ops/` (after T015) (verified 2027-01-02: fixtures 01, 02, 05 pass in every delivery order)
- [x] T018 [US1] Implement `classify_imports`, `import_with_extras`, and `add_import_draft` (contract [vault-and-ffi.md](contracts/vault-and-ffi.md); data-model.md `PreviewItem.status`, `import_drafts.allow_same_name` passed by `add_import_draft`, the other draft columns cited in T011, and "Synced entities" for identities) in `crates/fond-store/src/vault/import.rs` (after T011–T014, T016) (verified 2027-01-02: `cargo test -p fond-store` 473 passed)
- [x] T019 [US1] Assert that the ops of an import with photos, rating, and note, and of one with neither, equal fixtures 01 and 05 apart from random IDs, assets, and clocks, with derived IDs exact (FR-004) in `crates/fond-store/src/vault/import/tests.rs` (after T017, T018) (verified 2027-01-02: `the_api_writes_the_fixture_ops`)
- [x] T020 [P] [US1] Test that imported recipes survive a snapshot restore and an open export and import into a clean vault with identical bytes, IDs, photos, rating, note, and the source in the manifest, and that drafts are in neither (FR-012, FR-018, SC-007) in `crates/fond-store/src/vault/tests.rs` (after T018) (verified 2027-01-02: `imported_recipes_round_trip_through_snapshots_and_open_exports_without_drafts` (the source travels in the export overlay; see plan Revisions))
- [x] T021 [US1] Expose `PaprikaExport` (`open`, `scan`, `read`) with its DTOs under the panic guard, following `src/folder.rs`, and test scan groups, errors without recipe text, cancel, and `ChangedSincePreview`, in `crates/fond-ffi/src/paprika.rs` and new `crates/fond-ffi/tests/paprika.rs` (after T009) (verified 2027-01-02: `--test paprika` `scan_groups_new_needs_review_and_cant_import`, `errors_never_carry_recipe_text`, `cancel_stops_the_scan_and_the_export_stays_usable`, `a_rewritten_export_is_changed_since_preview`, `a_single_recipe_file_reads_as_entry_zero`)
- [x] T022 [US1] Expose `classify_paprika` and `import_paprika_recipe` (reader warnings plus the app's extra warnings: none → `Created`, some → `Queued`), following `src/vault.rs`'s `import_cook_recipe`, with tests, in `crates/fond-ffi/src/import.rs` and `crates/fond-ffi/tests/paprika.rs` (after T018, T021) (verified 2027-01-02: `a_clean_recipe_imports_with_photos_rating_and_note`, `a_warned_recipe_is_queued_for_review`, `a_taken_name_is_skipped_unless_a_copy_is_allowed`, `a_blank_uid_is_refused`)

### App (PR 2)

- [ ] T023 [US1] Render mockups of the import on iPhone and Mac (where Import from Paprika sits, the preview with its groups and Needs review, progress with Stop, the summary with the plaintext reminder, and errors), at least two directions, using the frontend-design and impeccable skills; the maintainer chooses; save to `specs/007-paprika-import/mockups/` and record the choice in `specs/007-paprika-import/plan.md` Revisions
- [ ] T024 [P] [US1] Declare imported types for `.paprikarecipes` and `.paprikarecipe` (no document-open handler, per the spec's scope) in `apple/FondApp/project.yml`
- [ ] T025 [P] [US1] Move `storable` and its limits from `FolderImportModel` to `PhotoCodec`, with folder import unchanged (its tests pass), in `apple/FondApp/Sources/PhotoCodec.swift` and `apple/FondApp/Sources/FolderImportModel.swift`
- [ ] T026 [US1] Implement `PaprikaImportModel`: pick, security scope, coordinated read, scan off the main actor with cancel, classify, preview choices (same-name items off by default, D4), the import loop one recipe at a time with photos checked by `PhotoCodec.storable` and a warning per left-out photo, progress, Stop, summary counts, and reset on relock, following `FolderImportModel`, in new `apple/FondApp/Sources/PaprikaImportModel.swift` (after T022, T025)
- [ ] T027 [US1] Build the import screens from the chosen mockups, and add Import from Paprika to the library's import menu, the empty library, and Settings, in new `apple/FondApp/Sources/PaprikaImportView.swift`, `apple/FondApp/Sources/LibraryView.swift`, `apple/FondApp/Sources/LibraryModel.swift`, and `apple/FondApp/Sources/SettingsView.swift` (after T023, T026)
- [ ] T028 [US1] Write app tests with a generated export: preview counts per group; include-as-copy; clean recipes in the library with photos, tags, rating, and note; warned and ImageIO-rejected ones queued; a photo over 10 MiB downsized; Stop keeps what finished; a file that becomes unreadable mid-import ends with a message and keeps what finished; summary lists and the plaintext reminder; search finds an imported word (FR-001–FR-004, FR-009, FR-013, FR-014, FR-017, FR-018) in new `apple/FondApp/Tests/FondTests/PaprikaImportTests.swift` (after T026)

**Checkpoint**: the owner can bring a Paprika library in; recipes that need a look are counted and kept

---

## Phase 4: User Story 2 - Review recipes that need a look (Priority: P1)

**Goal**: A queue of imported recipes with warnings, where the owner edits, saves, or discards each one

**Independent Test**: with 5 of 20 recipes warned, 15 land in the library and 5 in the queue; edit and save one,
discard one, relock and unlock, and the other 3 are still waiting

### Vault and FFI (PR 1)

- [x] T029 [US2] Write vault tests: `import_drafts` lists oldest first with counts; `import_draft` returns everything, photos included; `save_import_draft` with edited text writes the edited text as the first revision with source, photos, rating, and note, and removes the draft in one transaction; a source that arrived meanwhile removes the draft and writes nothing (FR-011); a taken slug keeps the draft; `discard_import_drafts` removes drafts and photos; drafts survive closing and reopening the vault and are absent from ops, snapshots, exports, and `is_populated` (FR-010, FR-012) in `crates/fond-store/src/vault/import/tests.rs` (after T018) (verified 2027-01-02: `the_queue_lists_drafts_oldest_first_with_everything_in_them`, `saving_a_draft_imports_the_edited_text_and_removes_the_draft_in_one_change`, `a_draft_whose_source_arrived_meanwhile_is_removed_and_nothing_is_written`, `a_draft_with_a_taken_slug_stays_unless_it_allows_a_copy`, `discarding_removes_drafts_and_their_photos`, `drafts_survive_reopening_and_leaving_sync`)
- [x] T030 [US2] Implement `import_drafts`, `import_draft`, `save_import_draft`, `discard_import_drafts`, and `import_draft_count` (data-model.md "States" for drafts) in `crates/fond-store/src/vault/import.rs` (after T029) (verified 2027-01-02: `cargo test -p fond-store vault::import` passed)
- [x] T031 [US2] Expose the draft methods with DTOs and test them, including errors without recipe text, in `crates/fond-ffi/src/import.rs` and `crates/fond-ffi/tests/paprika.rs` (after T030) (verified 2027-01-02: `drafts_list_open_save_and_discard`, `saving_a_draft_imported_meanwhile_removes_it_and_writes_nothing`, `saving_a_draft_whose_name_was_taken_keeps_it`)

### App (PR 2)

- [ ] T032 [US2] Render mockups of Review Imports on iPhone and Mac (where the queue appears and its count, the list, a draft with warnings, photos, and text, editing, save and discard, the empty queue), at least two directions, using the frontend-design and impeccable skills; the maintainer chooses; save to `specs/007-paprika-import/mockups/` and record the choice in `specs/007-paprika-import/plan.md` Revisions
- [ ] T033 [US2] Implement `ImportReviewModel`: list, open, edit, save, discard, the count shown in the library, refresh after a save, and reset on relock, in new `apple/FondApp/Sources/ImportReviewModel.swift` and `apple/FondApp/Sources/LibraryModel.swift` (after T031)
- [ ] T034 [US2] Build the queue screens from the chosen mockups, a Review Imports destination shown only when drafts exist, and the summary's one-step link to it, in new `apple/FondApp/Sources/ImportReviewViews.swift`, `apple/FondApp/Sources/LibraryView.swift`, and `apple/FondApp/Sources/PaprikaImportView.swift` (after T032, T033)
- [ ] T035 [US2] Write app tests: the queue's count and order; save unedited and edited; discard; a draft whose recipe arrived meanwhile reports it and leaves the queue; drafts kept across relock and relaunch (FR-010, FR-011, FR-012) in new `apple/FondApp/Tests/FondTests/ImportReviewTests.swift` (after T033)

**Checkpoint**: nothing imperfect reaches the library unseen, and the queue survives relock

---

## Phase 5: User Story 3 - Import again, on any device, without duplicates (Priority: P2)

**Goal**: Re-importing adds only what's new and never changes what the owner edited or deleted

**Independent Test**: import a fixture, edit one recipe and delete another, import a second export with the same
recipes (two changed in Paprika) plus 3 new ones; only the 3 are added; then fixture 02 converges in every order

### Vault and FFI (PR 1)

- [x] T036 [US3] Write vault tests: re-import after an edit and after a delete writes nothing and classifies `Imported { visible }`; a source row written by another device (inserted as a remote op would) makes the recipe `Imported`; a recipe changed in Paprika stays `Imported`; re-import writes no outbox entry (FR-005, SC-003) in `crates/fond-store/src/vault/import/tests.rs` (after T018) (verified 2027-01-02: `re_import_after_an_edit_or_a_delete_writes_nothing`, `a_source_row_from_another_device_counts_as_imported`)
- [x] T037 [P] [US3] Write fixtures 03 and 04 per [import-ops-fixtures.md](contracts/import-ops-fixtures.md) in `crates/fond-store/tests/fixtures/import-ops/`; `cargo test -p fond-store --test import_ops_model` passes with all five (FR-006, SC-004) (after T015) (verified 2027-01-02: fixtures 03 and 04; `--test import_ops_model` passed with all five)
- [x] T038 [US3] Test re-import through the FFI: a second scan and classify of the same export gives `Imported` and `ImportedThenDeleted`, and importing writes nothing, in `crates/fond-ffi/tests/paprika.rs` (after T022) (verified 2027-01-02: `reimport_recognizes_imported_and_deleted_recipes_and_writes_nothing`)

### App (PR 2)

- [ ] T039 [US3] Add app tests: importing the same export twice adds 0 recipes; the preview shows Already imported and Imported before, since deleted; an edited recipe keeps its edit (FR-005, SC-003) in `apple/FondApp/Tests/FondTests/PaprikaImportTests.swift` (after T028)

**Checkpoint**: import is safe to repeat on any device

---

## Phase 6: Polish & Cross-Cutting Concerns

- [x] T040 [P] Describe the drafts tables (device-local, not ops, not in snapshots or exports, kept when leaving sync) and the `note-source` identity in `docs/vault-format-v1.md`, and state in `docs/export-format-v1.md` that drafts are never exported (format unchanged) (PR 1) (verified 2027-01-02: `docs/vault-format-v1.md` and `docs/export-format-v1.md` updated; Markdown lint clean)
- [x] T041 Run PR 1's checks: `cargo fmt --all --check`, `cargo clippy -- -D warnings`, `cargo test`, the SQLCipher clippy and tests from [quickstart.md](quickstart.md) §2 and §3, `cargo deny check`, and Markdown lint; confirm all five fixtures pass in `crates/fond-store/tests/import_ops_model.rs` and `crates/fond-store/tests/projection_golden.rs` is unchanged (PR 1) (verified 2027-01-02: fmt clean; clippy clean on `fond-import`, `fond-store`, `fond-ffi`, `fond-domain`, `fond-core` and with SQLCipher (workspace clippy fails only on the existing #230 lint in `fond-timeline`, with Rust 1.100); `cargo test` 1,049 passed; SQLCipher `fond-store` and `fond-ffi` 607 passed; `projection_golden`, `sync_v1_vectors`, `import_ops_model`, `migration_sets` passed; `cargo deny check`: bans, licenses, sources ok, advisories fail only on RUSTSEC-2026-0543 (chrono unmaintained), which predates this branch; Markdown lint clean)
- [x] T042 [P] Add lifecycle cases: invalidate the handle during a scan-classify, an import, and a draft save; expect `Closed` or `Cancelled` and no partial batch (FR-014) in `crates/fond-ffi/tests/lifecycle.rs` (PR 1) (verified 2027-01-02: `relock_during_a_paprika_classify_ends_cleanly`, `relock_during_paprika_imports_leaves_no_partial_import`, `relock_during_draft_saves_leaves_no_partial_change`; `--test lifecycle` 21 passed)
- [ ] T043 [P] Add relock-during-import and restore-during-import cases, and drafts kept across relock, in `apple/FondApp/Tests/FondTests/VaultControllerTests.swift` (PR 2)
- [ ] T044 [P] Import a marked export (recipe, note, photo, and a draft) in the journey and scan the container (FR-015, SC-006) in `apple/FondApp/Tests/FondTests/PlaintextAtRestTests.swift` (PR 2)
- [ ] T045 [P] Time the scan and classify, and the import loop, for a generated 500-recipe export with photos; record medians and peak memory, which must stay within one entry plus one recipe's photos and the app's working set (SC-002); if the preview misses 10 s on the Simulator, stop and propose a plan revision, in `apple/FondApp/Tests/FondTests/LibraryPerformanceTests.swift` (PR 2)
- [ ] T046 Add import fixtures, scenes, and shots (`iphone-paprika-*`, `mac-paprika-*`, `iphone-review-*`, `mac-review-*`) in `apple/FondApp/Sources/DesignCapture.swift`, `apple/FondApp/Tests/FondTests/DesignSnapshotTests.swift`, `apple/FondApp/Tests/FondDesignUITests/DesignCaptureUITests.swift`, and the scene list in `apple/README.md` (PR 2)
- [ ] T047 Run impeccable's finish review of the import and review screens against the chosen mockups with T046's captures, including VoiceOver labels and accessibility sizes (FR-019); apply its fixes in `apple/FondApp/Sources/PaprikaImportView.swift` and `apple/FondApp/Sources/ImportReviewViews.swift`; add an Import section to `DESIGN.md` (PR 2, after T046)
- [ ] T048 Run PR 2's checks: T041's commands, `apple/build-xcframework.sh`, and the `Fond` scheme tests on macOS and an iOS Simulator no other project is using (check `ps` for other `xcodebuild` runs first), and record the totals in `specs/007-paprika-import/plan.md` (PR 2)
- [ ] T049 Prepare the owner walk-through from [quickstart.md](quickstart.md) §5 (steps 1–9, per device, plan rows; covers FR-019, SC-001, SC-002 on devices, SC-003) in new `specs/007-paprika-import/checklists/owner-walkthrough.md`, then record the owner's results on both devices; record blocked steps as blocked (PR 2)

---

## Dependencies & Execution Order

```text
Setup (T001-T003) → Foundational (T004-T015) → US1 core (T016-T022) ─┬→ US2 core (T029-T031) ─┐
                                                                     └→ US3 core (T036-T038) ─┴→ T040-T042 → PR 1
PR 1 → US1 app (T023-T028) → US2 app (T032-T035) → US3 app (T039) → T043-T049 → PR 2
```

- **US1** needs only the foundation. It writes drafts (`add_import_draft`) because D1 routes warned recipes to the
  queue; showing and working the queue is US2.
- **US2** needs US1's drafts to exist; it doesn't need US3.
- **US3** needs US1's import; it doesn't need US2.
- **T015** passes only when all five fixtures exist (T017, T037). Each story can check its own by name before then.
- **Owner and maintainer steps**: T004 (real export) before the converter is final; T023 and T032 (mockups) before
  the screens; T049 after a merged build.
- Tasks that share a file run in order: `paprika/reader.rs`, `paprika/app_convert.rs`, `tests/paprika_app_test.rs`,
  `vault/import.rs`, `vault/import/tests.rs`, `fond-ffi/src/import.rs`, `fond-ffi/tests/paprika.rs`,
  `LibraryView.swift`, `LibraryModel.swift`, and `PaprikaImportTests.swift`.

## Parallel Opportunities

```text
Setup:        T001 | T002 | T003
Foundation:   T005 (reader tests) | T007 (converter tests) | T011 (migration) | T012 (note identity) | T013 (journal) | T015 (fixture test)
US1 core:     T017 (fixtures) | T020 (round-trip) alongside T018
US2 and US3:  T029-T031 alongside T036-T038 (different tests in the same file run in order)
App:          T024 (types) | T025 (PhotoCodec) while mockups (T023, T032) are chosen
Polish:       T042 | T043 | T044 | T045
```

## Implementation Strategy

1. **PR 1** delivers the reader, converter, vault, migration, note identity, fixtures, and FFI for all three stories.
   Nothing is visible in the app.
2. **Mockups** (T023, T032) are chosen while PR 1 is in review; T024 and T025 can be built meanwhile.
3. **MVP**: US1's app tasks let the owner bring the library in, with warned recipes counted in the queue. Stop there
   and check it on the owner's export before building the queue screens.
4. **PR 2** adds US2, then US3's app test, then polish. If it grows too large to review, US2's app tasks (T032–T035)
   can move to their own PR.
5. The owner walk-through (T049) follows a merged build and can stay open after PR 2 merges.

## Completion rules

- Tick a task only after its check passes, and note the evidence on the task line, for example
  `- [x] T016 … (verified: cargo test -p fond-store vault::import passed)`.
- If the implementation contradicts the plan, stop and propose a revision for the plan's "Revisions" section instead of
  changing the design silently.
- Follow the repository's Git policy. Never commit: when a phase of tasks is done, stage it and propose a commit as
  `/speckit-git-commit` describes.

## Phase 7: Verification and documentation

- [ ] TV01 Fill the plan's Verification table with each command, result, and evidence in `specs/007-paprika-import/plan.md` (owner-device rows wait on T049)
- [ ] TV02 Update directly related documentation and the changelog's Unreleased section (Added: Paprika import with a review queue) in `CHANGELOG.md`
- [ ] TV03 Update the release contract or issue checklists only as far as the evidence supports, and only with maintainer authorization (`docs/release-alpha.md`; the boxes on #192)
