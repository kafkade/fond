# fond open export format v1

Status: **draft**, implemented in #184 (R-14). Like the [snapshot format](snapshot-format-v1.md), it needs the
owner's sign-off (N-12) before a real library depends on it.

An open export is the library as plain files: every visible recipe's exact Cooklang bytes, its photos, and a JSON
overlay and manifest that let fond bring the library back with the same IDs. It is the one place fond writes
authored content without encryption (the N-02 exemption), so it is written only after a plaintext warning, into a
folder the owner chose. History (older revisions, deletes) is kept only in [encrypted snapshots](snapshot-format-v1.md).

Implementation: `crates/fond-store/src/vault/export.rs` (`Vault::write_open_export`, `Vault::import_open_export`),
exposed by `fond-ffi` (`FondVault.write_open_export`, `FondVault.import_open_export`).

[ADR-027](adr/027-shared-kafkade-vault-format.md) (2026-12-26) changes every `blake3` hash below to SHA-256, the
hash of the shared kafkade vault format. Not built yet; until then the format is as written here.

## Layout

```text
fond-export-<yyyyMMdd-HHmmss UTC>/
  recipes/
    <file-slug>-<recipe uuid>.cook          the displayed version
    <file-slug>-<recipe uuid>.head-1.cook   other unresolved versions (conflict heads), if any
  photos/
    <photo uuid>.<jpg|png|heic|webp|gif|bin>
  overlay.json
  manifest.json
```

- The export is written into `fond-export-<time>.incomplete/` and renamed only after every file is written and
  synced. An import refuses a folder whose name ends in `.incomplete`. If the export fails or is stopped, the
  incomplete folder is removed.
- Every file is created new (never overwritten).
- `<file-slug>` is the recipe's slug cut to at most 60 ASCII characters. The full UUID keeps file names unique
  even when slugs collide after the cut. The authored slug is stored in the manifest.
- Recipe files hold exactly the revision's bytes: BOM, CRLF, a missing final newline, comments, and unknown
  metadata are all kept as they are.

## manifest.json

```json
{
  "format": "fond-export",
  "version": 1,
  "created": "2026-12-05T18:04:00Z",
  "owner_user": "<uuid or null>",
  "recipes": [
    {
      "id": "<recipe uuid>",
      "slug": "<authored slug>",
      "displayed_rev": "<rev uuid>",
      "heads": [ { "rev": "<rev uuid>", "file": "recipes/….cook", "blake3": "<hex>" } ]
    }
  ],
  "stubs": [ { "id": "<recipe uuid>", "slug": "<slug or null>" } ],
  "photos": [ { "id": "<photo uuid>", "file": "photos/….jpg", "blake3": "<hex>", "len": 12345 } ],
  "files": { "<relative path>": "<blake3 hex>", "overlay.json": "<blake3 hex>" }
}
```

- `recipes` lists only visible recipes. `heads` lists every uncovered head, displayed first (the same order as the
  recipe screen), so `heads[0].rev == displayed_rev`.
- `stubs` lists hidden (deleted) recipes that live grocery items or meal entries still point to. Only their ID and
  slug are exported, never their text.
- A live photo whose bytes aren't on the device (a download pending) is listed with `"file": null` and the
  `blake3` and `len` its image must have.
- `files` has a BLAKE3 hash for every file written, including `overlay.json`.

## overlay.json

`{"format": "fond-export-overlay", "version": 1, …}` with one array per entity. Each row carries its ID and its
`created_at` / `updated_at` timestamps:

| Key | Fields |
| --- | --- |
| `users` | `id`, `name` |
| `photos` | `id`, `recipe`, `pos`, `file` (or null) |
| `sources` | `id`, `recipe`, `namespace`, `key`, `imported`, `label` |
| `notes` | `id`, `owner`, `recipe`, `body` |
| `ratings` | `id`, `owner`, `recipe`, `score` |
| `cook_logs` | `id`, `owner`, `recipe`, `started`, `finished`, `steps_done`, `steps_total`, `notes` |
| `diets` | `id`, `owner`, `kind`, `value` |
| `pantry_items` | `id`, `name`, `present`, `qty`, `unit`, `par`, `expiry` |
| `grocery_lists` | `id`, `name`, `deleted` |
| `grocery_items` | `id`, `list`, `name`, `checked`, `qty`, `unit`, `aisle`, `recipe` |
| `meal_plans` | `id`, `name`, `start`, `deleted` |
| `meal_entries` | `id`, `plan`, `date`, `meal`, `recipe` |

- Only live rows are exported. Notes, ratings, cook logs, sources, and photos are exported only for exported
  recipes.
- Import review drafts (spec 007) are device-local and never exported; the format is unchanged. A recipe saved from
  the review queue is an ordinary recipe with its source.
- A grocery list or meal plan that was deleted but still has live items or entries is exported with
  `"deleted": 1` (an importer also accepts `true`), so its children keep their parent. Live rows have
  `"deleted": 0`.

## Import into a new library

An export imports only into a **new, empty library**. In the app this is a staged library, which is switched in
like a restored snapshot, with the current library set aside. Steps:

1. Check `manifest.json`: `format` and `version`. Then check `overlay.json` against its hash in `files`. A changed
   overlay is refused.
2. Adopt the export's owner (`owner_user`, with its name from `users`) as the new library's owner.
3. For each recipe, write each head as its own change, last head first, so the displayed head is written last and
   stays displayed. A head whose file matches its `blake3` keeps its revision ID. A file edited after the export
   becomes a new revision with a new ID, and is reported.
4. Photos keep their IDs and get new image assets; a photo listed without a file comes back with its image
   pending (same length and hash). A photo file whose hash differs from the manifest is imported and reported as
   changed. Sources must match their derived IDs. Notes, ratings, and cook
   logs are imported for the owner; rows owned by other people are skipped and reported. Kitchen rows keep their
   IDs, and their recipe links are checked against the exported recipes and `stubs`. A stub's recipe isn't created:
   the link is kept as an ID. A deleted parent is written as a creation followed by a delete, like any tombstone.
5. Row timestamps are kept. The library is marked `lineage = imported-export` with sync off (see
   [vault format](vault-format-v1.md#library-lineage)).

Every file named by the manifest must be `recipes/<name>.cook` or `photos/<name>` (ASCII letters, digits, `-`, `_`,
`.`) and is read at most once (names compared without case). Reads stay inside the chosen folder: the app reads through a descriptor pinned at pick time that never follows a
link, with size caps on every file (recipes 4 MiB, photos 10 MiB, JSON 64 MiB).
