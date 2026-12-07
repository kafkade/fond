# Vault format v1

**Status:** Implemented (#177). **Decisions:** [ADR-024](adr/024-iphone-mac-first-product-direction.md) D-04, D-05,
D-09. **Ops:** [ADR-025](adr/025-sync-protocol-v1.md) §6. **Code:** `crates/fond-store/src/vault/`, schema in
`crates/fond-store/vault-migrations/`.

The app keeps everything the owner authors in one SQLCipher database per device, `vault.db`. This document says
what is in it, which rows are authoritative, and what later work (#184, #186, #187, #195) can rely on.

## Opening

- `Vault::open_keyed(path, key)` is the only way to open a vault. It needs SQLCipher (the `sqlcipher` feature) and a
  raw 256-bit key, and fails closed: `WrongKey` (wrong key, or a plaintext file), `NotAVault` (an encrypted file
  that is not a vault, such as a CLI-schema database), `UnsupportedVaultFormat` (a newer vault). Until the format is
  accepted, closing the connection never checkpoints a pending WAL into the file.
- The CLI's `FondDb` refuses a vault (`NotAVault`), so CLI migrations never touch one.
- An empty file is **claimed** before any migration: under `BEGIN IMMEDIATE` the opener writes `PRAGMA
  application_id` (`0x666f6e64` "fond" for a vault, `0x66636c69` "fcli" for a CLI home). A vault opener and a CLI
  opener racing on the same new file cannot both migrate it; the loser gets `NotAVault`. Non-empty files are only
  checked, so ordinary opens take no write lock.
- The vault has its own migration history table, `vault_schema_history`, and records `format = fond-vault` and
  `format_version = 1` in `vault_meta`.
- Pragmas: WAL, `synchronous = NORMAL`, `foreign_keys = ON`, `temp_store = MEMORY`.
- Over the FFI, `FondVault::open(data_dir, key)` opens `<data_dir>/vault.db` on its owner thread and zeroizes the
  key after use.

## Tables

| Kind | Tables | Notes |
| --- | --- | --- |
| Op log | `outbox`, `ops` | Authored history (below) |
| Recipes | `recipes`, `recipe_revisions`, `recipe_revision_parents`, `recipe_deletes`, `recipe_delete_covers` | `recipes` holds the ID and slug; text lives only in revisions |
| Photos | `photos`, `photo_assets`, `photo_asset_bytes` | Asset metadata and bytes are separate; bytes may be absent (pending download) |
| Provenance | `sources` | Synced import source IDs |
| People | `users`, `notes`, `ratings`, `cook_logs`, `diets` | Personal rows carry `owner` |
| Kitchen | `pantry_items`, `grocery_lists`, `grocery_items`, `meal_plans`, `meal_entries` | Household |
| Device-local | `vault_meta`, `hlc_state`, `photo_thumbnails` | Never synced; thumbnails are regenerable; `vault_meta.sync_opt_in` holds the owner's sync choice (below) |
| Projection | `proj_recipes`, `proj_ingredients`, `proj_steps`, `proj_cookware`, `proj_tags`, `proj_fts` | Rebuildable; never authored |

Every entity row has `scope` (`household` or `personal`, fixed per kind and enforced by a `CHECK`) and `owner`
(required for personal kinds, absent for household ones), plus `created_at`/`updated_at`. Column names equal the
ADR-025 §6.3 field names. Entities reference each other by ID with no foreign keys, because under sync a reference
can arrive before its target; local writes still check that a referenced recipe, list, or plan exists.

## Identity

- Recipes, photos, notes, cook logs, lists, items, plans, entries, and the user have UUIDv7 IDs.
- Derived IDs (ADR-025 §6.3, UUIDv8): a recipe created by import `["recipe-source", ns, key]`, its source
  `["source", ns, key]`, a rating `["rating", recipe, owner]`, a diet row `["diet", owner, kind, value]`, a pantry
  item `["pantry", normalized name]`.
- Import keys: `paprika` (UID byte for byte), `url` (only `http`/`https`; lowercase scheme and host, the host must
  be ASCII (punycode for internationalized names); the port compared by value and removed when it is the default,
  otherwise written without leading zeros; fragment removed; path and query bytes unchanged), `cook` (hex BLAKE3 of the file bytes), `capture`
  (hex BLAKE3 of the text). Importing a source that already exists writes nothing and returns the existing recipe.
- A recipe's ID is never written into its Cooklang text. Slugs are names: renaming writes `put {slug}` and nothing
  else changes.
- The single user is created by the vault's **first mutation** (`put {name: "Me"}`) and recorded as
  `vault_meta.owner_user`. Opening a vault writes nothing, so an untouched vault is not populated
  (`Vault::is_populated` checks every authored entity table, tombstones included) and can still join a library
  (ADR-025 §7.3). A restored snapshot or an imported export adopts its source library's owner (#184, below); binding to a joined
  library's user is #186.

## Sync choice

`vault_meta.sync_opt_in` is `1` or `0` once the owner decides on this device (onboarding or Settings, #178) and
absent until then. It is not an op, not authored data (`is_populated` ignores it), and not included in snapshots.
Enrollment (#186) starts only when it is `1`, so nothing is uploaded before the owner opts in on that device
(ADR-025 §7.3, R-18).

`vault_meta.sync_enrollment` holds this device's enrollment (#186, `fond-sync::enrollment::Persisted`, JSON): the
pinned library (account hash, library ID, generation, genesis stream, the exact `h` record accepted, so a key can be
checked against it offline, and its state) and any
create or join intent (§7.2). A create intent holds the library's root key until it is published to iCloud Keychain;
it lives only here, inside the encrypted vault. The engine writes it and the opt-in in one transaction before it
returns any CloudKit or Keychain action. Like the opt-in, it is device-local, never an op, and never in snapshots or
exports, so a restored or imported library has no enrollment (ADR-025 §7.4). The account hash is
`BLAKE3-derive_key("fond.sync.v1 2026-12-06 device account pin", container_id ‖ 0x00 ‖ user_record_name)` and never
leaves the device.

## Library lineage

Two more `vault_meta` keys record where a library came from (#184). Like the sync choice, they are device-local, not
ops, and not in snapshots:

- `lineage`: absent for a library created on this device; `restored-snapshot` after an [encrypted
  snapshot](snapshot-format-v1.md) was restored into it; `imported-export` after an [open export](export-format-v1.md)
  was imported into it. `restored_from` holds the snapshot's creation time.
- A restored or imported library starts with `sync_opt_in = 0`: it is disconnected from sync until the owner turns
  sync on (R-14, ADR-024 D-12), and the onboarding sync choice isn't shown.

Contract for sync (#186, #187):

- **Restored snapshot.** The snapshot carries the `outbox` and `ops` rows (`txn`, `created_ms`, `op_count`,
  `draft_len` and the drafts) so batch membership survives, but never sealed payloads, asset keys, publish progress,
  or resume state. Restored batches are **never replayed**: when sync is enabled the library is seeded once from
  authored state, as for any library whose outbox predates sync. `hlc_state` is set to the highest HLC among the
  restored ops.
- **Imported export.** The import writes new changes (new op IDs, the same entity and revision IDs). It is a **new
  lineage**: sync must never join it to the library it was exported from as if it were that library.

Both are written only into a fresh library (no authored rows, no ops, no owner, HLC zero), checked inside the
transaction that writes them; anything else is refused before a row is written.

## Recipes

- Text is stored as exact bytes (valid UTF-8) in `recipe_revisions.text`, and the same string is carried in the
  `rev` op draft.
- **Save** writes a revision whose only parent is the revision the editor loaded. If that base is stale, the save
  adds a head and the recipe is in conflict; nothing is overwritten. Saving the base's exact bytes writes nothing.
  The editor's save (`save_recipe_edit`, #181) writes the text revision and its staged photo changes in **one**
  transaction: new photos (`recipe/asset/pos/deleted`), replacements (`asset` only), reorders (`pos` only, for photos
  that moved), and removals (`deleted: true`). It names the live photos it loaded (photo, asset, position); if they
  changed since, nothing is written. A text-only save writes no photo ops.
- **Resolve** writes a revision whose parents are exactly the heads the user chose to supersede; heads that were not
  named stay. The app's compare view (`keep_recipe_version`) names the versions the owner compared and is refused
  if the current heads differ. *Keep both* also creates a new recipe with the other version's text (photos stay
  with the original), in the same transaction.
- **Delete** writes `del {covers: current uncovered heads}` and, in the same transaction, `put {deleted: true}` for
  each live photo of the recipe. Notes, ratings, and other dependents stay and are hidden while the recipe is not
  visible.
- **Restore** writes a revision whose parents are all covered heads, with the exact text of the highest-ordered one,
  and, in the same transaction, brings back the photos that delete removed (#181): a photo qualifies when the op
  that last set its `deleted` field is a `deleted: true` put in the same batch (`ops.txn`) as a `del` of this
  recipe. Each comes back with `deleted: false` and a **fresh asset** holding a copy of its bytes (ADR-025 §9);
  photos whose bytes are gone stay deleted and are reported. Photos removed on their own stay removed. A later
  remote *cleanup* batch (ADR-025 §6.6) must carry or be linked to its covering delete before restore treats its
  tombstones as eligible; #195 owns that link, and sync must keep batch identity on ops.
- State follows ADR-025 §6.6: heads, covered (named by a delete or an ancestor of one), visible (some uncovered
  head), in conflict (uncovered heads with different bytes), displayed (highest-ordered uncovered head). Order is
  `(hlc_w, hlc_c, op id)`; the stream component of the §2 order is added by #195 when streams exist.

## Photos

- Each image version is an asset with a fresh UUIDv7, 1 byte to **10 MiB** (spike 005), written and read with
  incremental blob I/O. Replacing a photo writes a new asset and keeps the old one (ADR-025 §9 conflict rows).
- Removing a photo writes `put {deleted: true}` and sets `deleted_at`; its bytes stay ("recently deleted").
  `purge_removed_photo_bytes` (#181) clears the bytes and thumbnail of an image only when every photo using it was
  removed more than 30 days ago, no live photo uses it, and no op still in the outbox references it (an asset must
  be uploaded before its batch, ADR-025 §9). So bytes go **at least** 30 days after removal and only once sync no
  longer needs them. It writes no ops and keeps metadata and tombstones. Because nothing is published until #187,
  **this version purges nothing**. #187 must keep a stable batch identity on ops when it releases outbox rows
  (today `ops.txn` references `outbox`, and Restore reads the delete's batch through it) and mark published rows
  explicitly rather than by outbox membership; #195 must add conflict-row references to the guard before remote
  apply. Excluding removed photos from snapshots and export belongs to #184. A restore whose text and photos
  don't fit one change is refused as a whole; `restore_recipe_in_steps` then restores the text and each photo in
  separate changes, on the owner's explicit choice.
- Thumbnails (≤ 512 KiB) are produced by the caller in memory and stored per asset, device-local.

## Notes, ratings, and cook log

The owner's journal (#183, R-07) uses the personal `note`, `rating`, and `cook_log` entities of ADR-025 §6.3
through typed writes in `vault/journal.rs`, each one change (op, outbox row) and each checked inside its own
transaction: the row is the owner's (by `(id, owner)`), its tombstone state, and its recipe is visible (a recipe in
conflict is visible). Edits, deletes, and undo under a hidden recipe are refused; reads (`recipe_journal`) return
nothing for it. A deleted recipe only hides its journal, so restoring it shows exactly what was live; tombstoned
rows stay deleted.

- **Notes:** many per recipe, body stored exactly as typed, not blank, at most 32 KiB of UTF-8 (`MAX_JOURNAL_TEXT_BYTES`,
  also the cook-note limit). Edit writes `body`; delete and undo write `deleted`.
- **Rating:** one slot per recipe and owner (derived ID). Create writes `recipe, score, deleted:false`; a new score
  writes `score`; clearing writes `deleted:true`; rating again after clearing revives the slot with
  `score, deleted:false` in one put. No-ops write nothing.
- **Cook log:** the caller chooses the log's UUIDv7 once per cook (`new_record_id`), so logging the same cook again
  (a retry after a relock, a second tap) writes nothing; a reused ID that is deleted, another owner's, for another
  recipe, or under a hidden recipe is refused, never revived. IDs that aren't RFC 4122 version 7 are refused.
  `finished` ≥ `started`; `steps_done` ≤ `steps_total` (steps reached in cook mode; a hand-logged cook has none).
  Edits change `finished` and `notes` (set or unset).
- Library rows carry the owner's live rating and latest `finished` time, read with indexed subqueries (N-09).

## Op log and outbox

Every mutation runs in **one** SQLite transaction that writes the entity state, the op drafts, one `outbox` row, the
HLC, and the projection change, or nothing.

- `ops.draft` is the canonical (RFC 8785 restricted, ADR-025 §2) op body of §6.2: `entity`, `eid`, `hlc`, `id`
  (UUIDv7; a revision's ID is its op ID), `op`, `owner` (personal kinds only), `schema: 1`, `scope`, and `set`/`unset`,
  `parents`/`text`, or `covers`. A creating `put` sets `deleted: false`; later puts never write `deleted` except an
  explicit delete or restore.
- **Asset references in drafts are local:** `{"id": "<asset uuid>", "len": n}`. The `cek` and `hash` of §6.2 exist only
  once the asset record is sealed (its AAD needs the library and `K_name`). #187 seals and uploads the asset first,
  writes the complete `{cek, hash, id, len}` into the sealed batch body, and keeps the sealed bytes in its own table.
  Drafts are never rewritten and op IDs never change.
- `outbox` has one row per local transaction in commit order (`txn`, `created_ms`, `op_count`, `draft_len`);
  `ops.txn` links the transaction's ops in order (`idx`). #187 adds the sealing columns (stream, seq, link, frontier,
  sealed bytes). `ops.txn` is nullable for remote ops (#195).
- **Batch cap:** a mutation whose sealed batch could exceed 512 KiB (drafts + 16 KiB for batch fields + 192 bytes per
  asset reference) is refused with `TooLarge` before commit.
- **HLC:** each op takes the next tick (§6.5): `w = max(w, now)`, `c` increments on the same `w`, a clock set
  backwards never moves `w` back. If the counter is saturated, the write waits up to 100 ms of real time for the
  clock, then fails with `ClockBehind` and writes nothing.
- **Seed:** the initial seed (#187) is generated from authored state (entities, the full revision graph with edges,
  deletes and covers, sources), not by replaying the outbox; outbox rows written before sync was enabled are folded
  into it.

## Projections

- Each recipe mutation re-projects that recipe and reassigns display slugs in the same transaction, so the
  incremental projection always equals a rebuild. `Vault::rebuild_projections` deletes every
  projection row and re-projects every visible recipe in one transaction; it is cancellable (checked between recipes
  and before commit) and rolls back on cancel.
- The rebuild runs under a SQLite **authorizer**, from before it reads the recipe list until after it commits, that
  allows writes only to the named projection tables and the `proj_fts` shadow tables, allows only the read-only
  `data_version` pragma (FTS5 uses it), and denies DDL, `ATTACH`, temp-schema writes, and every other pragma; the
  statement cache is flushed on entry and exit. A trigger that tried to write an authored row would fail the rebuild. Tests also
  fingerprint every non-projection table before and after a rebuild.
- Browse reads (`list_recipes`, `search`, `list_tags`, `recipe_document`, `browse_photo*`) see only visible
  recipes and live photos: a stale ID of a deleted recipe reads nothing, and a photo under a hidden recipe is
  never shown or thumbnailed. A row's cover is the first live photo whose bytes are present, by `(pos, id)`. A
  thumbnail is stored only if the image it was made from is still the photo's current asset.
- Display slugs (§6.3): among visible recipes with the same authored slug, the lowest ID keeps it and the others get
  `-2`, `-3`, … in ID order, skipping names another recipe holds.
- A displayed text that does not parse is projected with `parse_error` and a title from the slug; it is never
  dropped.

## Not in v1

Sealing, streams, upload (#187); remote apply, field-level LWW and conflict rows, quarantine (#195); enrollment
(#186). Snapshots, open export, and the ID manifest (#184) have their own specs: [snapshot format](snapshot-format-v1.md)
and [export format](export-format-v1.md). The CLI's
`fond reindex` and `fond.db` are unchanged.
