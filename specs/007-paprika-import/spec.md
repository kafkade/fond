# Feature Specification: Paprika import

**Feature Branch**: `007-paprika-import`

**Created**: 2027-01-02

**Status**: Accepted

**Input**: User description: "Paprika import (#192): preview, review queue, and synced source IDs. R-08 (M1.5): pick a
`.paprikarecipes` file; preview counts and warnings; commit through the review queue with photos; re-importing on any
device creates no duplicates (synced Paprika UID) and never overwrites user edits; two devices importing offline
converge."

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Bring the Paprika library in (Priority: P1)

The owner exports their library from Paprika as a `.paprikarecipes` file and saves it to Files. In fond on iPhone
or Mac, they choose Import from Paprika and pick the file. fond reads it and shows a preview before anything is
saved: how many recipes are new, how many were imported before, how many share a name with a recipe already in
the library, how many can't be imported (each with a reason), and how many need a look (warnings). The owner
confirms, and fond imports the recipes with their photos, showing progress they can stop. At the end, a summary
says what was added, what was skipped, and what is waiting for review.

**Why this priority**: the owner has years of recipes in Paprika. Without this, fond starts empty and the alpha
can't replace Paprika. It is the core of R-08 and journey J7.

**Independent Test**: import a fixture export of 50 recipes (with photos, categories, ratings, notes, a recipe
with no UID, a broken entry, and an oversized photo) into an empty vault in airplane mode. The preview counts
match the fixture; after confirming, the library holds the expected recipes, photos, tags, ratings, and notes,
and the summary lists every recipe not imported with its reason.

**Acceptance Scenarios**:

1. **Given** an empty library and a valid export of 50 recipes, **When** the owner picks the file, **Then** a
   preview shows 50 new recipes and any warnings, and nothing has been saved yet.
2. **Given** the preview, **When** the owner confirms, **Then** each recipe is saved with its Paprika photos,
   categories as tags, and the remaining Paprika fields kept (FR-007), and the library shows them after relaunch.
3. **Given** an export with a corrupt entry, **When** the preview opens, **Then** that entry is listed under
   "Can't import" with a plain reason, and the rest of the file imports normally.
4. **Given** an import in progress, **When** the owner stops it or the app relocks, **Then** the recipes that
   finished stay, nothing is half-saved, and importing the same file again adds only the rest.
5. **Given** a file that isn't a Paprika export (wrong type, not a ZIP, or empty), **When** the owner picks it,
   **Then** fond says it can't read it as a Paprika export and saves nothing.
6. **Given** a completed import, **When** the summary shows, **Then** it reminds the owner that the export file
   is still a plaintext copy of their recipes in Files, which fond doesn't change or delete.

---

### User Story 2 - Review recipes that need a look (Priority: P1)

Some Paprika recipes don't convert cleanly: an ingredient line fond couldn't read, directions missing, a photo
too large to keep. These go into the import review queue instead of straight into the library (D1); clean recipes are saved straight away. The
owner opens the queue, sees each recipe as it will be saved with its warnings, edits the Cooklang text if they
want, and saves it to the library or discards it. The queue is kept in the encrypted vault on this device, so it survives relock and relaunch until it is empty (D3).

**Why this priority**: R-08 says "commit through the review queue", and R-10 (capture import) and R-09 (URL
import) reuse the same queue. Without it, imperfect conversions land in the library unnoticed.

**Independent Test**: import a fixture where 5 of 20 recipes have warnings. 15 go to the library, 5 to the
queue. Edit one and save it, discard one, relock, unlock, and find the other 3 still waiting.

**Acceptance Scenarios**:

1. **Given** an import with warnings, **When** it finishes, **Then** the summary says how many recipes are
   waiting for review and opens the queue in one step.
2. **Given** a recipe in the queue, **When** the owner opens it, **Then** they see its title, its warnings in
   plain language, its photos, and the Cooklang text that would be saved.
3. **Given** a recipe in the queue, **When** the owner edits the text and saves, **Then** the edited text is
   saved as the recipe's first revision, with its Paprika source, photos, rating, and notes, and it leaves the
   queue.
4. **Given** a recipe in the queue, **When** the owner discards it, **Then** nothing is saved, it leaves the
   queue, and importing the file again offers it again.
5. **Given** a recipe in the queue that was meanwhile imported on another device and synced, **When** the owner
   saves it, **Then** fond keeps the existing recipe, saves nothing new, says so, and removes it from the queue.

---

### User Story 3 - Import again, on any device, without duplicates (Priority: P2)

Months later the owner exports from Paprika again (with a few new recipes) and imports the new file, perhaps on
the other device. fond recognizes every recipe it imported before, on either device, by its Paprika ID, and adds
only the new ones. Recipes the owner edited or deleted in fond are left exactly as they are.

**Why this priority**: it makes import safe to repeat and is the "synced source IDs" part of R-08. It matters
most once sync runs (M2), but the rule must hold from the first import.

**Independent Test**: import a fixture, edit one recipe and delete another, then import a second fixture that
contains the same 50 recipes (two of them changed in Paprika) plus 3 new ones. Only the 3 new ones are added;
the edited recipe keeps its edit; the deleted one stays deleted. Then, with two vaults that imported the same
file offline, apply each one's changes to the other through the sync fixtures: both end with one copy of each
recipe, one rating, and one copy of each note.

**Acceptance Scenarios**:

1. **Given** recipes imported before, **When** the owner imports a file that contains them, **Then** the preview
   lists them as "Already imported" and the import doesn't change them, even if they changed in Paprika.
2. **Given** an imported recipe the owner later deleted, **When** the same recipe is imported again, **Then** the
   preview lists it as "Imported before, since deleted" and it is not brought back.
3. **Given** a recipe whose name matches a recipe already in the library but which wasn't imported from Paprika,
   **When** the preview opens, **Then** it is listed as "Same name as a recipe in your library", left out by
   default, and the owner can include it as a second copy.
4. **Given** two devices that imported the same export before syncing, **When** they sync, **Then** each recipe,
   its Paprika source, its rating, and each imported note exist once.

---

### Edge Cases

- A recipe with no Paprika UID can't be recognized on re-import, so it is listed under "Can't import" with the
  reason (Assumptions).
- Two entries in one file share a UID: the first is imported; the second is listed as a duplicate in the file.
- Two different recipes in one file share a name: the first is listed as new; the second is listed as "same name",
  left out by default, and the owner can include it as a second copy (FR-003).
- Paprika text that Cooklang would read as markup (`@`, `#`, or `~` before a word, `--` or `[-` comments, a line
  starting with `>>` or `=`): fond changes the smallest span needed so the text reads as written, and the recipe
  goes to the review queue with a warning naming the step.
- A photo is too large, isn't an image fond can read, or a recipe has more photos than an import allows: the
  recipe imports without that photo, and the preview and summary say which photo was left out and why.
- A photo is only linked on the web (`photo_url`, `image_url`): fond doesn't fetch it and says so.
- An entry is corrupt, truncated, not gzip, or not valid JSON: that entry is listed under "Can't import"; the
  rest of the file imports.
- The file is very large (thousands of recipes, many photos): the preview and import keep memory bounded, show
  progress, and can be stopped; a file beyond the supported size is refused before reading with a clear limit.
- The file is in iCloud Drive and not downloaded yet, or the owner loses access to it during import: fond says
  so; recipes already saved stay.
- The ZIP contains entries with paths (`../`, absolute paths) or non-recipe files: they are never written
  anywhere; non-recipe entries are ignored and counted.
- A recipe's text is longer than one vault change allows: it is listed under "Can't import" as too long.
- The single-recipe `.paprikarecipe` format: accepted the same way as an archive of one.
- The vault relocks while the preview or queue is open: the preview is dropped (nothing was saved); the queue
  stays in the vault (D3).

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: The owner MUST be able to pick a `.paprikarecipes` or `.paprikarecipe` file from Files on iPhone
  and Mac and import it, offline and without an account.
- **FR-002**: Before saving anything, fond MUST show a preview that counts and lists recipes as: new; already
  imported (including imported and since deleted); same name as a recipe in the library or an earlier recipe in the
  file; waiting for review (already in the review queue); can't import, with a reason for each; and needs review,
  with its warnings. Nothing is dropped silently.
- **FR-003**: Recipes that are "same name" as a recipe in the library or an earlier recipe in the file MUST be
  left out by default and MAY be
  included by the owner as a second copy, as in folder import (R-02) (D4).
- **FR-004**: Each recipe MUST be saved as one vault change together with its Paprika source ID, its photos, and
  its imported rating and note (D2): all of it or none of it.
- **FR-005**: Each imported recipe MUST record its Paprika UID as a synced source ID. Importing a recipe whose
  UID was imported before, on this device or on any synced device, MUST write nothing and MUST NOT change the
  existing recipe, whether it was edited or deleted since.
- **FR-006**: Two devices that import the same recipe before syncing MUST converge, after sync, on one recipe,
  one source, one rating, and one copy of each imported note.
- **FR-007**: No Paprika content the owner wrote MUST be lost silently. Title, description, ingredients,
  directions, servings, yield, times, source name, source URL, categories, and difficulty MUST be carried into the
  recipe; the rating MUST become the owner's fond rating and the notes one fond note on the recipe (D2); nutrition, created date, and favourite status MUST be kept in the recipe's
  metadata. Paprika's internal fields (hashes, scale, photo file names) need not be kept.
- **FR-008**: Ingredient section headers and direction sections MUST be kept as Cooklang sections, and every
  ingredient line MUST appear in the recipe even when its quantity or unit couldn't be read.
- **FR-009**: fond MUST mark a recipe as needing review, with a plain-language warning, when: an ingredient line
  couldn't be read as quantity, unit, and name; ingredients or directions are empty; a photo was left out; or a
  Paprika field couldn't be kept as described in FR-007.
- **FR-010**: Recipes that need review MUST go to the review queue instead of the library, while the other
  recipes are saved straight away (D1). The review queue MUST let the owner see each
  recipe's warnings, photos, and Cooklang text, edit the text, then save it to the library or discard it.
- **FR-011**: Saving from the review queue MUST re-check the Paprika UID, so a recipe imported meanwhile on
  another device is not saved twice (FR-005).
- **FR-012**: The review queue MUST be device-local: never synced, never in backups, snapshots, or open exports,
  and removed when this device's library is replaced or deleted; leaving sync keeps them (entity matrix: "Import
  review drafts"). It MUST be kept
  in the encrypted vault and survive relock and relaunch (D3).
- **FR-013**: Photos MUST come only from the export file, never from the network. Each photo MUST be checked
  against the vault's photo size limit and the per-import photo limits; a photo that fails is left out with a
  warning (FR-009) and the recipe still imports.
- **FR-014**: Import MUST show progress, MUST be stoppable, and MUST keep each finished recipe when stopped,
  relocked, or interrupted. Importing the same file again MUST add only what is missing.
- **FR-015**: fond MUST read the export file without modifying, moving, or deleting it, MUST NOT write any of its
  contents outside the vault in plaintext (no temp files, caches, or logs), and MUST tell the owner that the
  export file remains a plaintext copy.
- **FR-016**: fond MUST refuse a file that isn't a Paprika export, or is larger than the supported size, with a
  clear message, and MUST never write ZIP entry paths to disk.
- **FR-017**: At the end, fond MUST show a summary: added, added to review, already imported, left out, and can't
  import, each openable to see which recipes and why.
- **FR-018**: Imported recipes MUST behave like any other recipe: searchable, scalable, editable, cookable,
  included in backups and open exports with their Paprika source in the export manifest.
- **FR-019**: Screens MUST work with VoiceOver, Dynamic Type, and keyboard on Mac, as other import screens do.

### Key Entities

- **Paprika export**: the file the owner picks: a ZIP of gzipped JSON recipes (`.paprikarecipes`) or one gzipped
  JSON recipe (`.paprikarecipe`). Read only; never stored.
- **Preview item**: one recipe in the file, with its title, UID, status (new, already imported, imported then
  deleted, same name, waiting for review, can't import, needs review), warnings, and photos found. Lives only while the preview is
  open.
- **Import source**: the existing synced record tying a recipe to `paprika` plus its UID, with the import date.
  Its ID and the recipe's ID are derived from the UID, so every device computes the same ones.
- **Review draft**: a converted recipe waiting in the review queue: title, Cooklang text, warnings, photos,
  rating and note to import, and its Paprika UID. Device-local, kept in the encrypted vault (D3).
- **Imported rating and note**: the owner's rating and one note on the recipe holding Paprika's notes, created
  with the recipe (D2).

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: The owner imports their real Paprika library on iPhone and on Mac with every recipe accounted for:
  the summary's counts add up to the number of recipes in the file.
- **SC-002**: For a 500-recipe export with photos, the preview appears in under 10 seconds and the import
  finishes in under 5 minutes on the owner's iPhone, without the app being stopped for memory.
- **SC-003**: Importing the same export a second time, on either device, adds 0 recipes and changes 0 existing
  recipes.
- **SC-004**: After two devices import the same export offline and sync (fixtures now, devices in M2), each
  recipe, rating, and note exists exactly once.
- **SC-005**: Across the fixture corpus, every Paprika field listed in FR-007 that has a value can be found in the
  imported recipe, its rating, or its notes.
- **SC-006**: A search of the app container after importing a fixture finds none of its recipe text outside the
  vault (N-02).
- **SC-007**: Every imported recipe re-emits byte-identical Cooklang until it is edited, and an open export of it
  imports into a clean vault unchanged (N-04).

## Assumptions

- The owner exports from Paprika 3 using its "Export" command; this is the only supported source format. Paprika's
  sync service and its meal plans, grocery lists, and pantry are not imported (they aren't in the export).
- Which JSON fields hold photos in a Paprika 3 export is to be confirmed in planning against a real export made by
  the owner; the spike documented a single base64 `photo` field, which the current parser skips. All embedded
  photos are imported, the main photo first.
- A recipe without a UID can't be imported, because re-import couldn't recognize it (FR-005); the owner can copy
  it in by hand or through capture import (R-10). Real Paprika exports are expected to give every recipe a UID.
- Recipes that changed in Paprika after an earlier import are not updated: fond never overwrites (R-08). They
  show as "Already imported".
- Categories become tags, as the current converter does. Paprika's 0 rating means "unrated" and imports nothing.
- Photos: two devices that import the same recipe offline may each keep their own copy of its photos after sync,
  as accepted for folder import in release-alpha's risks, unless planning finds a cheap way to make them converge.
- The existing vault limits apply: 10 MB per photo, 8 photos and 24 MB of photos per import change, and the
  longest recipe text one change can carry.
- Importing does not change how recipes are parsed or projected, so `PROJECTION_VERSION` is unchanged.

## Traceability *(mandatory)*

- **Release requirements**: R-08 (Paprika import; journey J7, stage M1.5). The review queue also serves R-09 and
  R-10 later. Coverage from the entity matrix: "Import provenance and source IDs" (synced, backup, manifest) and
  "Import review drafts" (device-local, discard, no backup, no export). Uses R-04 (editing), R-05 (photos), R-07
  (ratings, notes), R-14 (backup and export of imported recipes), R-15 (source IDs sync). Constraints: N-02,
  N-03, N-04, N-05, N-09, N-10, N-13.
- **Issue**: #192.
- **Related ADRs**: [ADR-010](../../docs/adr/010-import-architecture.md) (import architecture),
  [ADR-024](../../docs/adr/024-iphone-mac-first-product-direction.md),
  [ADR-025](../../docs/adr/025-sync-protocol-v1.md) (derived IDs for sources),
  [ADR-027](../../docs/adr/027-shared-kafkade-vault-format.md) (later moves derived IDs to SHA-256; the `paprika`
  key is the UID itself, so its meaning doesn't change). Due diligence:
  [paprika-tos-review.md](../../docs/due-diligence/paprika-tos-review.md). Format spike:
  [002-paprika-format.md](../../docs/spikes/002-paprika-format.md).

## Current behavior and evidence *(mandatory)*

| Surface | Current behavior | Source |
| --- | --- | --- |
| Paprika parser | Reads `.paprikarecipes` (ZIP of gzipped JSON) and `.paprikarecipe`; each entry is parsed on its own and a bad entry becomes an error, not a failure of the file. The whole file is read into memory first. | `crates/fond-import/src/paprika/parse.rs` |
| Paprika fields | `PaprikaRecipe` models the known fields and keeps unknown ones in `extra`. `photo` is skipped when reading, so no photos are imported. | `crates/fond-import/src/paprika/types.rs` |
| Conversion | Writes Cooklang with metadata (title, source, source URL, servings, yield, times, description, tags, difficulty, `paprika uid`, `paprika hash`), ingredient and direction sections, and every ingredient line. It drops notes (`build_description` ignores them), rating, nutrition, created date, and favourite status, and produces no warnings. Duplicates are found by slug and source URL, not UID. | `crates/fond-import/src/paprika/convert.rs` (`convert_paprika_batch`, `build_description`, `emit_paprika_cook`) |
| Review draft type | `ReviewDraft` (title, source name, Cooklang text, raw text, warnings) and `ImportResult::Queued` exist; nothing in the app stores or shows them. | `crates/fond-import/src/pipeline.rs` |
| Vault source IDs | `SourceKey::paprika(uid)` keeps the UID byte for byte; recipe and source IDs are derived from it; `import_recipe` returns `Existing` for any earlier import, edited or deleted, and writes nothing. `sources.namespace` already allows `paprika`. | `crates/fond-store/src/vault/ids.rs`, `crates/fond-store/src/vault/recipe.rs` (`import_recipe`, `imported`), `crates/fond-store/vault-migrations/V001__vault_format_v1.sql` |
| Import with photos | `import_cook_with_photos` saves a `.cook` import and its photos as one change with limits (8 photos, 24 MB, 10 MB each), keyed by the file's bytes. There is no Paprika equivalent. | `crates/fond-store/src/vault/recipe.rs` (`MAX_IMPORT_PHOTOS`, `MAX_IMPORT_PHOTO_BYTES`), `crates/fond-store/src/vault/photo.rs` |
| Ratings and notes | A rating has a derived ID per recipe and owner, so two devices converge. A note gets a new random ID, so the same note imported on two devices would become two notes. | `crates/fond-store/src/vault/journal.rs` (`set_rating`, `add_note`) |
| App | Folder import (R-02) has a pick, preview, progress, and summary flow; there is no Paprika import and no review queue screen. | `apple/FondApp/Sources/FolderImportModel.swift`, `apple/FondApp/Sources/FolderImportView.swift` |
| UniFFI | `CookFolder` reads a picked folder for import; nothing reads a Paprika file. | `crates/fond-ffi/src/folder.rs` |
| CLI | `fond import paprika` uses the same converter and writes `.cook` files to the CLI home; not used by the app. | `crates/fond/src/main.rs` |

## Data, security, and recovery *(mandatory)*

- **Persisted data and migrations**: Imported recipes, photos, sources, ratings, and notes use the existing v1
  tables and op shapes, so synced, snapshot, and export formats don't change. One vault migration adds a
  device-local table for review drafts (D3), which never leaves the device and is not in snapshots or exports.
  Imported notes need an ID derived from the Paprika UID (FR-006); that changes how the ID is chosen, not the
  note's shape, and the plan decides whether it needs a migration. `docs/vault-format-v1.md` records both.
- **Encryption, keys, and secrets**: the export file is read in memory; recipe text and photos reach storage only
  inside the encrypted vault. Review drafts live only in the vault (D3), never in plaintext files. No new keys. No plaintext fallback.
- **Interruption and recovery**: each recipe is one vault change, so termination, relock, or failure keeps whole
  recipes only. Re-importing adds only what's missing (FR-005). A preview is ephemeral. Review drafts survive
  relock and relaunch (D3); saving one is a single vault change, so it is either saved and out of the queue or
  still waiting.
- **Privacy**: no network use at all, including photo URLs in the export. Logs, crash reports, and notifications
  never contain recipe titles, text, file names, or photos; progress shows counts, with the current title only
  on screen. The summary reminds the owner the export file in Files is plaintext.

## Out of scope

- Paprika's cloud sync, or any request to Paprika's servers or to photo URLs in the export.
- Paprika meal plans, grocery lists, pantry, menus, and bookmarks.
- Updating recipes that changed in Paprika after an earlier import, or merging them into edited fond recipes.
- Importing from other apps (Mela, Crouton, AnyList) or other Paprika versions' formats.
- Opening a `.paprikarecipes` file from another app ("Open in fond"), the share sheet, or drag and drop; the file
  picker is the only entry point in this feature.
- URL import (R-09, #193) and capture import (R-10, #194), beyond designing the review queue so they can use it.
- Changes to the CLI's Paprika import, beyond what the shared converter changes bring.

## Decisions

### D1: Which recipes go through the review queue

- **Options**: A: recipes with warnings go to the queue; clean recipes are saved straight away. B: every recipe
  goes to the queue, with "Save all" and per-recipe review. C: no queue for Paprika: everything is saved, and the
  summary lists recipes with warnings to check later in the library.
- **Recommendation**: A. It keeps imperfect conversions out of the library until the owner looks, without making
  them click through hundreds of clean recipes. B turns a 500-recipe import into a long chore or a blind "Save
  all". C doesn't meet R-08's "through the review queue".
- **Status**: Decided (2027-01-02): option A

### D2: Paprika notes and rating

- **Options**: A: the rating becomes the owner's fond rating, and Paprika's notes become one fond note on the
  recipe (R-07), created in the same change. B: both go into the recipe's Cooklang text (the rating as metadata,
  the notes as a comment or metadata), and no fond rating or note is created. C: leave them out, with a warning.
- **Recommendation**: A. They then show where fond shows ratings and notes, sync, and go into backups and the
  export's JSON overlay. The cost: notes need a derived ID so two devices don't each add one (FR-006), which may
  mean a small vault change. B keeps everything in the `.cook` file but mixes personal notes into shared recipe
  text. C loses data, which principle 7 forbids.
- **Status**: Decided (2027-01-02): option A

### D3: Where review drafts are kept

- **Options**: A: in the encrypted vault, in a device-local table (never synced, backed up, or exported), so the
  queue survives relock and relaunch and capture and URL import can use it. B: in memory only, for as long as the
  library stays unlocked; relock or quitting empties the queue, and the owner imports the file again to get them
  back.
- **Recommendation**: A. Relock happens often on iPhone, and reviewing dozens of recipes takes more than one
  sitting. It needs a vault migration and FFI additions, which this spec requires anyway. B has no migration but
  loses work, and R-10's captured text can't be re-imported as easily as a file.
- **Status**: Decided (2027-01-02): option A

### D4: Same name as a recipe in the library

- **Options**: A: as in folder import: left out by default, and the owner can include them as second copies. B:
  include them by default as second copies. C: link the Paprika UID to the existing recipe instead of importing,
  so later re-imports skip it.
- **Recommendation**: A. It matches folder import, so the two imports behave the same, and it never adds copies
  the owner didn't ask for. C guesses that two recipes with the same name are the same recipe, which may be
  wrong.
- **Status**: Decided (2027-01-02): option A

## Approval

| Date | Gate | Decision |
| --- | --- | --- |
| 2027-01-02 | Spec | Accepted by the maintainer ("accept spec"), with D1: A, D2: A, D3: A, D4: A |
| 2027-01-02 | Spec revision (edge cases, FR-002, FR-003, FR-012, Preview item; from /speckit-analyze F1, F2, F3, A1) | Accepted by the maintainer ("do it for all issues"), with F1 option (a) |
