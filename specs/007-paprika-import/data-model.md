# Data model: Paprika import (007-paprika-import)

Phase 1 of [plan.md](plan.md). Synced entities keep their v1 tables and op shapes (ADR-025 §6.3); this feature adds
one derived identity for imported notes and two device-local tables for review drafts.

## In memory (never stored)

### PaprikaEntry

One recipe entry read from the export ([research R1](research.md#r1-the-export-format)).

| Field | Rule |
| --- | --- |
| `index` | Position in the ZIP's central directory; `0` for a `.paprikarecipe` file |
| `fingerprint` | CRC-32, compressed and uncompressed sizes; must match when the entry is read again |
| `uid` | Non-empty text, kept byte for byte; absent or empty makes the entry "can't import" |
| `name` | Text; empty becomes "Untitled" with a warning |
| other fields | As in research R1; `null` and missing are the same |

### PreviewItem

| Field | Rule |
| --- | --- |
| `index`, `fingerprint`, `uid`, `title`, `slug` | From the entry; `slug` from `fond_domain::slugify(title)` |
| `status` | One of `new`, `imported`, `imported_then_deleted`, `same_name`, `waiting_for_review`, `cant_import` |
| `reason` | Required when `cant_import`: `corrupt`, `no_uid`, `duplicate_uid`, `too_large` (from the reader), or `too_long` (from the vault's classification, `ImportStatus::TooLong`) |
| `warnings` | Plain-language texts (research R4 rule 7); non-empty means "needs review" |
| `photo_count` | Photos found in the entry, up to the limit; more adds a warning |
| `text_json_len` | Length of the text as a JSON string; over `MAX_IMPORT_TEXT_JSON_LEN` is `too_long` |

Only one of two entries with the same UID is importable: the first in directory order; the second is
`cant_import` / `duplicate_uid`.

### Converted

The output of `paprika::convert` for one entry: `title`, `slug`, `text` (Cooklang, deterministic), `warnings`,
`rating` (`1..=5` or none), `note` (text or none), `photos` (decoded bytes, main photo first, duplicates removed).

## Synced entities (existing tables, v1 op shapes)

| Entity | Identity | Written by this feature |
| --- | --- | --- |
| `recipe` | derived `["recipe-source", "paprika", uid]` | `put {slug}` and the first `rev` with the converted (or edited) text |
| `source` | derived `["source", "paprika", uid]` | `recipe`, `namespace = "paprika"`, `key = uid`, `imported`, `deleted = false`; no `label` |
| `photo` | UUIDv7 | one per kept photo, `pos` 0, 1, … |
| `rating` | derived `["rating", recipe, owner]` | when the Paprika rating is 1–5 |
| `note` | **derived `["note-source", "paprika", uid, owner]`** (new, research R6) | when Paprika notes are non-empty after trimming; the body is stored exactly as in Paprika |

All of them are written in one batch (research R7). A note's derived ID means a second import of the same source
never writes a second note; it is reached only through a new import, because an existing source writes nothing.

## Device-local tables (migration `V004__import_drafts.sql`)

### `import_drafts`

| Column | Type | Rule |
| --- | --- | --- |
| `id` | TEXT primary key | UUIDv7 |
| `namespace` | TEXT | One of the source namespaces (`paprika`, `url`, `cook`, `capture`) |
| `key` | TEXT | The source key; `UNIQUE (namespace, key)` |
| `title` | TEXT | Shown in the queue |
| `slug` | TEXT | Proposed slug |
| `allow_same_name` | INTEGER 0/1 | The owner included it as a copy in the preview |
| `text` | TEXT | Cooklang as converted; the owner's edits are saved to the recipe, not here (R7) |
| `warnings` | TEXT | JSON array of strings |
| `rating` | INTEGER, nullable | 1–5 |
| `note` | TEXT, nullable | |
| `label` | TEXT, nullable | The source name the owner entered (capture, later) |
| `created_at` | TEXT | RFC 3339 UTC; the queue is ordered by it, then `id` |

### `import_draft_photos`

| Column | Type | Rule |
| --- | --- | --- |
| `draft` | TEXT | An `import_drafts.id`; `ON DELETE CASCADE` |
| `pos` | INTEGER | 0–7; primary key `(draft, pos)` |
| `bytes` | BLOB | 1 byte to `MAX_PHOTO_BYTES`; a draft's photos total ≤ `MAX_IMPORT_PHOTO_BYTES` |

Neither table is an entity: no ops, not in `EntityKind::ALL`, `is_populated`, snapshots, open exports, or
`SYNC_TABLES`.

## States

```text
Preview item:  new ──import──▶ recipe in library            (no warnings)
               new ──import──▶ draft in queue               (warnings)
               same_name ──included──▶ as new, as a copy
               imported / imported_then_deleted / waiting_for_review / cant_import ──▶ nothing written

Draft:         waiting ──save (edited or not)──▶ recipe in library, draft removed     (one transaction)
               waiting ──save, source exists──▶ draft removed, "already imported"
               waiting ──discard──▶ draft removed
               waiting ──relock, relaunch──▶ waiting
```
