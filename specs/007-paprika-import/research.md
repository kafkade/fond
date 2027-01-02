# Research: Paprika import (007-paprika-import)

Phase 0 of [plan.md](plan.md). Each entry records a design question raised by the [spec](spec.md), what was
chosen, why, and what else was considered. Facts cite the code as of `main` at `45bb950`.

## R1. The export format

- **Decision**: read a `.paprikarecipes` file as a ZIP whose entries are gzip-compressed UTF-8 JSON, one recipe
  each, possibly in subfolders; read a `.paprikarecipe` file as one such entry. Detect the kind from the file's
  first bytes (ZIP `PK\x03\x04` or gzip `\x1f\x8b`), not only its extension. Fields used:

  | Paprika field | Type | Goes to |
  | --- | --- | --- |
  | `uid` | text | the `paprika` source key, byte for byte (existing `SourceKey::paprika`) |
  | `name` | text | `title` metadata and the slug |
  | `description` | text | `description` metadata |
  | `ingredients` | text, one per line; lines ending in `:` are headings | ingredient lines and sections (R4) |
  | `directions` | text, paragraphs separated by blank lines | steps and sections (R4) |
  | `notes` | text | one fond note (D2, R6) |
  | `rating` | int 0–5; 0 = unrated | the owner's fond rating when 1–5 (D2) |
  | `servings`, `prep_time`, `cook_time`, `total_time`, `difficulty`, `source`, `source_url` | free text | metadata of the same names (`source url`, `prep time`, …) |
  | `categories` | array of names | `tags` metadata, as today |
  | `nutritional_info` | text | `nutrition` metadata |
  | `created` | text such as `2020-01-01 12:00:00` | `paprika created` metadata, as written |
  | `on_favorites` | bool or 0/1, when present | `paprika favorite: true` metadata when true |
  | `photo_data` | base64 image (the recipe's main photo, usually JPEG) | photo 1 |
  | `photos[].data` | base64 images (the gallery) | photos 2… in array order |
  | `image_url`, `photo_url` | URLs | never fetched; a warning names them (FR-013) |
  | `hash`, `photo`, `photo_hash`, `photo_large`, `scale`, `in_trash`, `is_pinned`, `on_grocery_list` | internal | not kept (FR-007) |

  Fields may be missing or `null`. An identical image in `photo_data` and the gallery is kept once.
- **Rationale**: the fields and types come from open-source importers and a public fixture: the export model in
  [coddingtonbear/paprika-recipes](https://github.com/coddingtonbear/paprika-recipes/blob/master/paprika_recipes/recipe.py),
  [Tandoor's importer](https://github.com/TandoorRecipes/recipes/blob/develop/cookbook/integration/paprika.py), and
  [Mealie's importer and fixture](https://github.com/mealie-recipes/mealie/blob/mealie-next/mealie/services/migrations/paprika.py).
  These were read for the format only; no code is copied. Paprika's own guide documents the 0–5 rating, headings
  ending in a colon, and gallery photos up to 2048 × 2048. Today's `PaprikaRecipe` reads `nutrition`, which exports
  don't use, so the nutrition text currently falls into `extra` and is dropped; and it skips `photo`, which is only a
  file name, while `photo_data` lands in `extra`.
- **Open**: whether exports include trashed recipes, and the exact keys of gallery objects, aren't documented.
  Quickstart step 0 checks both against an export the owner makes. Unknown keys are ignored, not errors.
- **Alternatives**: trust the file extension (a renamed file gives a confusing error); read Paprika's cloud API
  format (not in exports; out of scope).

## R2. Reading the file without loading it into memory

- **Decision**: a new read-only reader in `fond-import` (`paprika::ExportFile`) opens the file by path and reads the
  ZIP's central directory; each entry is decompressed and parsed on its own, at most one at a time. Limits
  (`paprika::Limits`): file ≤ 4 GiB, ≤ 10,000 entries, ≤ 64 MiB of JSON per entry after gunzip (the decoder stops
  there, so a gzip bomb can't exhaust memory), ≤ 8 photos and 10 MiB per photo before the app downsizes (R8). An
  entry's **fingerprint** is its CRC-32 and sizes from the central directory; reading an entry for import checks it,
  and a changed entry is `ChangedSincePreview`. Entry names are used only for messages and are never joined to a
  path; directories and non-`.paprikarecipe` entries are skipped and counted.
- **Rationale**: an export with photos can be hundreds of megabytes. Today's `read_paprika_file` reads the whole file
  and every recipe into memory first (`paprika/parse.rs`). The FFI's `CookFolder` already shows the pattern: a pinned,
  read-only object that scans on the caller's thread, never the vault's owner thread (`crates/fond-ffi/src/folder.rs`).
- **Alternatives**: copy the file into the app container first (a plaintext copy, against N-02); parse in Swift
  (against N-05).

## R3. What the preview does

- **Decision**: the scan converts every entry (R4) without decoding photos beyond checking their base64 length, and
  returns one item per entry: index, UID, title, proposed slug, fingerprint, warnings, photo count, and the text's
  JSON length, or a reason it can't be imported (corrupt, no UID, duplicate UID in the file, too long). The vault
  then classifies the items in one call, like `classify_cook_files`: **new**, **already imported** (visible),
  **imported then deleted**, **same name** (a visible recipe, or an earlier new item in the file, uses the slug),
  or **waiting for review** (a draft with the UID exists). Needs-review is a flag on new and same-name items.
- **Rationale**: FR-002 lists these groups; converting in the scan is what finds the warnings. Classifying in one
  vault call keeps the owner thread free between calls (N-09).
- **Alternatives**: decode photos in the preview (slow for large exports; the app checks images while importing,
  R8).

## R4. Converting Paprika text to Cooklang for the app

- **Decision**: a new function, `paprika::convert(&PaprikaRecipe, &RawPhotos) -> Converted`, separate from the CLI's
  `convert_paprika_batch`, which keeps its behavior. It returns the Cooklang text, the slug, warnings, the rating, the
  note, and the photos. Rules:
  1. **Metadata** is YAML front matter with each value written so that it reads back exactly: plain when safe,
     otherwise a quoted scalar; multi-line values (description, nutrition) as literal blocks. A test parses every
     emitted fixture with `fond-domain` and compares each metadata value to the Paprika field (SC-005).
  2. **No IDs or internal fields in the text**: `paprika uid`, `paprika hash`, and `import source` are no longer
     written (AGENTS.md: IDs live in the vault and manifest; the `sources` row holds the UID).
  3. **Ingredients**: every line becomes an ingredient, in order; headings become `== Name ==` sections, as today.
     A line whose quantity or unit can't be read keeps its full text as the ingredient's name and gets a warning.
  4. **Directions**: each paragraph becomes one step, in order; headings become sections.
  5. **Cooklang markup in Paprika text**: text that Cooklang would read as markup (`@`, `#`, or `~` directly
     followed by a word; `--` and `[-` comments; a line starting with `>>` or `=`) would add ingredients, cookware,
     timers, or hide text. The converter changes the smallest span needed so the text reads as written (for
     example a space after `@`), and adds a warning naming the step. The exact rewrite is fixed by fixture tests
     against `fond-domain`'s parser.
  6. **Deterministic**: the output depends only on the entry (no clock, locale, or random input), so two devices
     produce identical bytes (R6).
  7. Warnings (FR-009): an unreadable ingredient line; no ingredients; no directions; rule 5 applied; a photo left
     out or only linked on the web; a field too large for metadata.
- **Rationale**: principles 5 and 7 (lossless, Cooklang-native) and FR-007/FR-008. `build_description` drops notes
  and `emit_paprika_cook` writes metadata values raw, so a multi-line description breaks the front matter
  (`paprika/convert.rs`). Keeping the CLI's converter unchanged avoids changing a developer tool's output.
- **Alternatives**: fix the shared converter for both (changes CLI output for no alpha gain); keep Paprika's text as
  one raw step (loses ingredients as Cooklang).

## R5. Review drafts in the vault (D3: A)

- **Decision**: vault migration `V004__import_drafts.sql` adds two **device-local** tables: `import_drafts` (one row
  per draft, `UNIQUE (namespace, key)`) and `import_draft_photos` (bytes per draft and position). They are not
  entity tables: no ops, no outbox, not in `EntityKind::ALL` (so `is_populated` ignores them), not in the snapshot
  table list or the export, and not sync tables. `FORMAT_VERSION` stays 1, as for V002 and V003, which also added
  device-local tables. The tables take any import namespace, so URL (R-09) and capture (R-10) imports can use them.
- **Rationale**: FR-012 and the entity matrix ("Import review drafts: No (device-local), Discard, Backup No, Export
  No"). The snapshot and export list their tables explicitly (`vault/snapshot.rs` `TABLES`), so new tables are
  excluded by default. Drafts live inside SQLCipher, so no plaintext touches disk (N-02).
- **Clarification of FR-012** (now in the spec: "replaced or deleted"): "forgotten" meant this device's library is replaced (restore, new library) or
  deleted, which removes the vault file and its drafts. Leaving sync (`commit_sync_enrollment` clearing
  `SYNC_TABLES`) keeps local recipes, so it keeps drafts too.
- **Alternatives**: in memory (D3-B, rejected by the maintainer); store the raw Paprika entry and convert again on
  save (the converter could change between versions, and URL or capture drafts have no entry).

## R6. Converging when two devices import offline (FR-006)

- **Decision**:
  - **Recipe and source**: already derived from the UID (`["recipe-source", …]`, `["source", …]`). Both devices
    write identical text (R4 rule 6), and heads with identical text count as one (ADR-025 §6.6).
  - **Rating**: already derived, `["rating", recipe, owner]`; concurrent identical scores merge.
  - **Note**: give an imported note a derived ID, `["note-source", namespace, key, owner]`. This is a change to
    ADR-025 §6.3's identity column for `note` ("UUIDv7, or derived … when created by import"), recorded as an
    amendment with a new derived-ID vector in `test-vectors/sync-v1/` (AGENTS.md: protocol changes update the
    vectors). Receivers don't check a note ID's version (`vault/entity.rs`: only cook logs check), and the field
    merge already handles concurrent creating puts of derived IDs (§6.3).
  - **Photos**: keep random IDs. Two devices that import offline each keep their own copy of the photos after
    sync, as accepted for folder import (release-alpha risks). A derived photo ID would merge the `asset` field
    into a conflict row while keeping both uploads alive (§9 "fresh identity"), which costs more than it saves.
- **Known limit, not fixed here**: revision IDs are random. If device A imports and then **edits** a recipe while
  device B imports it offline, sync shows two different heads: a conflict the owner resolves (#195), with nothing
  lost. The same is true for folder and capture imports today. A derived first-revision ID would avoid it but
  changes how every import writes `rev`; left for #195 to weigh.
- **Alternatives**: accept duplicate notes (fails FR-006); put notes in the recipe text (D2-B, rejected).

## R7. One change per recipe (FR-004)

- **Decision**: a new vault method writes the recipe, its source, photos, rating, and note in one `ops::Batch`,
  generalizing `import_cook_with_photos` (`vault/recipe.rs`): it checks the source first (`Existing` writes nothing),
  refuses a taken slug unless a copy was allowed (`SameName`), checks photo limits, then writes. Saving a draft uses
  the same writer and deletes the draft row in the same SQLite transaction; a draft whose source exists meanwhile is
  removed and reported as `Existing` (FR-011). Rating and note writers from `vault/journal.rs` are split so they can
  run inside a batch.
- **Rationale**: the vault's rule that every mutation is one batch (`vault/ops.rs`), and FR-014 (finished recipes
  stay whole).
- **Alternatives**: import, then call `set_rating` and `add_note` (three changes; a relock between them leaves a
  recipe without its rating).

## R8. Photos

- **Decision**: Rust decodes base64 and enforces counts; the app checks each image with ImageIO and downsizes one
  over 10 MiB, reusing the folder import's `storable` logic (moved from `FolderImportModel` to `PhotoCodec`). A photo
  that fails, or that would pass 24 MiB for the recipe, is left out; the app adds a warning, which sends the recipe
  to the review queue (D1). The main photo is position 0.
- **Rationale**: image decoding is platform glue (N-05 keeps parsing in Rust; ImageIO is already how folder import
  does it) and runs in memory (N-02). The limits are the vault's (`MAX_IMPORT_PHOTOS`, `MAX_IMPORT_PHOTO_BYTES`,
  `MAX_PHOTO_BYTES`).
- **Alternatives**: decode images in Rust (a new image crate and its licence review).

## R9. The app flow

- **Decision**: `PaprikaImportModel` follows `FolderImportModel`: pick with `fileImporter` (`.paprikarecipes`,
  `.paprikarecipe` content types declared as imported types), hold the security scope, read through
  `NSFileCoordinator`, scan off the main actor, classify, show the preview, then import one recipe at a time with
  progress and Stop. Work belongs to the library session; relock ends it, keeping what finished. The queue is a
  library destination, **Review Imports**, shown only when drafts exist, with a count. Entry points: the library's
  import menu, the empty library, and Settings, beside Import Cooklang Folder. Screens are built after the maintainer
  picks from rendered mockups (the owner's preference for visual choices).
- **Rationale**: one import pattern for the owner and for tests; `LibraryView.swift` and `SettingsView.swift` already
  host the folder import's entry points.
- **Alternatives**: a document type so fond opens `.paprikarecipes` from Files (out of scope in the spec).

## R10. Performance (SC-002)

- **Decision**: measure on a generated 500-recipe export with photos: the scan (reading, gunzip, JSON, conversion)
  and classify, and the import loop. The budget is < 10 s to preview and < 5 min to import on the owner's iPhone;
  automated runs on macOS and the iOS Simulator record medians in `LibraryPerformanceTests`. Classify is one vault
  call; each import is one call, so the owner thread never holds more than one recipe's change (N-09).
- **Rationale**: spike 002 parsed 500 recipes without photos in well under a second; photo bytes dominate, and the
  vault already imports folder photos at this size.

## R11. Tests without real data

- **Decision**: build every fixture export in test code (JSON → gzip → ZIP, with the `zip` crate's writer) from
  synthetic recipes and small generated images; no binary fixtures and no real recipes. The owner's real export is
  used only in the manual walk-through on their devices.
- **Rationale**: no kafkade app has real-world data in the repository, and generated fixtures are reviewable.
