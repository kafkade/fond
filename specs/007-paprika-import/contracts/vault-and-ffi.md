# Contract: vault and FFI surface (007-paprika-import)

The interfaces this feature adds. Names are the intended ones; signatures may change in review, but each must keep
the listed behavior. Swift sees only the FFI layer. Data rules: [data-model.md](../data-model.md).

## `fond-import` — `paprika` module (pure, no I/O except the reader)

```text
ExportFile::open(path, Limits) -> Result<ExportFile, PaprikaError>      kind from the first bytes (research R1)
ExportFile::scan(&cancel) -> Result<Scan, PaprikaError>                  one ScanItem per entry, plus skipped and truncated counts
ExportFile::read(index, fingerprint) -> Result<Read, PaprikaError>       Read::Entry(Converted) | Read::ChangedSincePreview
convert(&PaprikaRecipe, &RawPhotos) -> Converted                         deterministic (research R4)
Limits::default()                                                        research R2
```

`ScanItem { index, fingerprint, uid: Option<String>, title, slug, warnings, photo_count, text_json_len, problem:
Option<Problem> }`, where `Problem` is `Corrupt | NoUid | DuplicateUid | TooLarge`. `Converted { title, slug, text,
warnings, rating: Option<u8>, note: Option<String>, photos: Vec<Vec<u8>> }`.

The CLI's `convert_paprika_batch`, `parse_paprikarecipes_archive`, and `read_paprika_file` keep their behavior.
`PaprikaRecipe` gains `nutritional_info` and reads `photo_data` and `photos` only through `RawPhotos`, so a parsed
recipe never holds photo strings in `extra`.

## `fond-store` — `Vault` (new module `vault/import.rs`)

| Method | Returns | Behavior |
| --- | --- | --- |
| `classify_imports(probes: &[ImportProbe])` | `Vec<ImportStatus>` | In order; `ImportProbe { source: SourceKey, slug, text_json_len }`; `ImportStatus` is `New`, `Imported { recipe, visible }`, `SameName { recipe: Option }`, `WaitingForReview { draft }`, `TooLong`. A slug claimed by an earlier `New` probe makes later ones `SameName { recipe: None }` |
| `import_with_extras(import: &NewImport, allow_same_name)` | `ImportWrite` | One batch (research R7): `Created { recipe, photos }`, `Existing { recipe }`, `SameName { recipe }` |
| `add_import_draft(import: &NewImport, warnings, allow_same_name)` | `DraftWrite` | `Added { draft }`, `Existing { recipe }` (source exists), `AlreadyWaiting { draft }`; stores `allow_same_name` for the draft's save |
| `import_drafts()` | `Vec<DraftSummary>` | `{ id, title, namespace, warning_count, photo_count, created_at }`, oldest first |
| `import_draft(id)` | `Option<Draft>` | Everything in the draft, photos included |
| `save_import_draft(id, text)` | `DraftSave` | One transaction, using the draft's `allow_same_name`: `Saved { recipe }` (draft removed), `Existing { recipe }` (draft removed), `SameName { recipe }` (kept; the owner renames or allows a copy), `Missing` |
| `discard_import_drafts(ids)` | `usize` | Removes drafts and their photos |
| `import_draft_count()` | `u32` | For the library's Review Imports item |

`NewImport { source: SourceKey, slug, text, photos: Vec<&[u8]>, rating: Option<u8>, note: Option<&str>, label:
Option<&str> }`. Photo limits are `MAX_IMPORT_PHOTOS`, `MAX_IMPORT_PHOTO_BYTES`, and `MAX_PHOTO_BYTES`; text is
limited by `MAX_IMPORT_TEXT_JSON_LEN`. The imported note's ID is `["note-source", namespace, key, owner]`.

`import_recipe` and `import_cook_with_photos` keep their behavior and share the writer.

## `fond-ffi`

### `PaprikaExport` (new file `src/paprika.rs`, a `uniffi::Object` like `CookFolder`)

| Method | Returns | Behavior |
| --- | --- | --- |
| `open(path)` (constructor) | `PaprikaExport` | The caller holds the security scope while the object is used; `InvalidArgument` for a file that isn't an export; `TooLarge` over the limit |
| `scan(cancel: ScanCancel)` | `PaprikaScanDto` | Runs on the caller's thread, never the vault's; `Cancelled` when cancelled |
| `read(index, fingerprint)` | `PaprikaReadDto` | `Recipe { PaprikaRecipeDto }` or `ChangedSincePreview` |

All methods run under the panic guard (`Internal`). Errors never contain recipe text.

### `FondVault` (new file `src/import.rs`)

| Method | Returns | Behavior |
| --- | --- | --- |
| `classify_paprika(probes)` | `Vec<ImportStatusDto>` | `classify_imports` for `paprika` keys |
| `import_paprika_recipe(recipe: PaprikaRecipeDto, extra_warnings, allow_same_name)` | `PaprikaImportResultDto` | Warnings from the reader plus `extra_warnings` (photo problems found by the app): none → `Created { recipe_id, photos }`; some → `Queued { draft_id }`; also `Existing`, `AlreadyWaiting`, `SameName` |
| `import_drafts()` / `import_draft(id)` / `import_draft_count()` | DTOs | As the vault |
| `save_import_draft(id, text)` | `DraftSaveDto` | As the vault |
| `discard_import_drafts(ids)` | `u32` | As the vault |

`PaprikaRecipeDto { uid, fingerprint, title, slug, text, warnings, rating, note, photos: Vec<Vec<u8>> }`. IDs cross as
lowercase hyphenated text.

## App (Swift)

| Type | File | Role |
| --- | --- | --- |
| `PaprikaImportModel` | `PaprikaImportModel.swift` | Pick, scan, classify, preview choices, import loop with progress and Stop, summary; reset on relock |
| `ImportReviewModel` | `ImportReviewModel.swift` | The queue: list, open, edit text, save, discard; refreshes the library after a save |
| Views | `PaprikaImportView.swift`, `ImportReviewViews.swift` | From the chosen mockups |
| `PhotoCodec.storable` | `PhotoCodec.swift` | Moved from `FolderImportModel`; used by both imports |
