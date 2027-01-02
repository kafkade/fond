# Vault format v1

**Status:** Implemented (#177; sync outbox and inbox #187; joining #188; imports and review drafts, spec 007). **Decisions:** [ADR-024](adr/024-iphone-mac-first-product-direction.md) D-04, D-05,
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
- Migrations run with kafkade-core's runner (`kafkade-store`; [spec 005](../specs/005-licence-migration-runner/spec.md)).
  The vault's steps are the set `fond-vault` (`VAULT_MIGRATIONS`, the files in `crates/fond-store/vault-migrations/`);
  the CLI home's are `fond-cli`. The runner keeps the set's mark in `PRAGMA application_id` (`fond-vault`
  `0xaa866721`, `fond-cli` `0x6716d7db`) and the last step applied in `PRAGMA user_version`; there is no history
  table. Each step runs in its own `BEGIN IMMEDIATE` transaction, and a new file is marked in its first step's, so a
  vault opener and a CLI opener racing on the same new file cannot both migrate it; the loser gets `NotAVault`. A file
  marked for another set, or for none with tables in it, is refused before anything is written.
- The vault records `format = fond-vault` and `format_version = 1` in `vault_meta`.
- **Vaults from builds before spec 005** migrated with `refinery`: marked `0x666f6e64` ("fond"), with a
  `vault_schema_history` table. They are not carried over (removed on 2026-12-26: no real-world data exists); such a
  vault is refused as `NotAVault` and left unchanged. Snapshots and exports move between builds both ways.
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
| Device-local | `vault_meta`, `hlc_state`, `photo_thumbnails` | Never synced; thumbnails are regenerable; `vault_meta.sync_opt_in` holds the owner's sync choice and `vault_meta.projection_version` the projection's version (below) |
| Import review (device-local) | `import_drafts`, `import_draft_photos` | Recipes waiting for the owner's review (spec 007, below); never ops, never in snapshots, exports, or the sync tables, and kept when leaving sync |
| Sync (device-local) | `sync_writer`, `sync_batches`, `sync_assets`, `sync_published`, `sync_txn_frontier`, `sync_streams`, `sync_inbox`, `sync_heads`, `sync_evidence`, `sync_zone`, `sync_remote_assets` | Upload and inbox state (#187, below); never ops, never in snapshots or exports, cleared when the library is forgotten |
| Projection | `proj_recipes`, `proj_ingredients`, `proj_steps`, `proj_cookware`, `proj_tags`, `proj_fts` | Rebuildable; never authored |

Every entity row has `scope` (`household` or `personal`, fixed per kind and enforced by a `CHECK`) and `owner`
(required for personal kinds, absent for household ones), plus `created_at`/`updated_at`. Column names equal the
ADR-025 §6.3 field names. Entities reference each other by ID with no foreign keys, because under sync a reference
can arrive before its target; local writes still check that a referenced recipe, list, or plan exists.

## Identity

- Recipes, photos, notes, cook logs, lists, items, plans, entries, and the user have UUIDv7 IDs.
- Derived IDs (ADR-025 §6.3, UUIDv8): a recipe created by import `["recipe-source", ns, key]`, its source
  `["source", ns, key]`, the note an import writes `["note-source", ns, key, owner]` (spec 007; other notes stay
  UUIDv7), a rating `["rating", recipe, owner]`, a diet row `["diet", owner, kind, value]`, a pantry item
  `["pantry", normalized name]`.
- Import keys: `paprika` (UID byte for byte), `url` (only `http`/`https`; lowercase scheme and host, the host must
  be ASCII (punycode for internationalized names); the port compared by value and removed when it is the default,
  otherwise written without leading zeros; fragment removed; path and query bytes unchanged), `cook` (hex BLAKE3 of the file bytes), `capture`
  (hex BLAKE3 of the text). Importing a source that already exists writes nothing and returns the existing recipe.
- [ADR-027](adr/027-shared-kafkade-vault-format.md) (2026-12-26) moves derived IDs and the `cook` and `capture` keys
  from BLAKE3 to SHA-256. Not built yet; until then they work as written above.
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
  **nothing is purged before sync publishes it**. Outbox rows are never released: `ops.txn` keeps batch identity
  (Restore reads the delete's batch through it), and publication is marked in `sync_published` (#187). The guard
  also keeps bytes of an asset sealed but not yet uploaded, and of any photo an unsealed seed batch names. #195
  must add conflict-row references to the guard before remote apply. Excluding removed photos from snapshots and export belongs to #184. A restore whose text and photos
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

## Imports and the review queue

Whole-recipe imports (spec 007, R-08) live in `vault/import.rs`.

- **Import** (`import_with_extras`) writes the recipe (`put {slug}` and its first `rev`), its source, its photos
  (at most 8, each at most 10 MiB, 24 MiB together), its rating (1–5), and its note (the body exactly as given) as
  **one** change, or nothing. A source imported before, on any device once synced, writes nothing, whatever
  happened to its recipe since; a slug a visible recipe uses writes nothing unless the owner allowed a copy. The
  note's derived ID makes two devices that import the same source offline converge on one note. Photos keep random
  IDs, so those devices keep two photo sets, as with folder import. `import_recipe` and `import_cook_with_photos`
  share the same writer.
- **Classify** (`classify_imports`) answers a preview in one call, checking in this order: imported before (and
  whether that recipe is still visible), text too long for one change, waiting for review, same name as a visible
  recipe, same name as an earlier new recipe in the same call, new.
- **Review drafts** are device-local rows in `import_drafts` (V004): one per source (`UNIQUE (namespace, key)`),
  with the title, slug, whether a copy with the same name was allowed, the converted text, the warnings (a JSON
  array), the rating, note, and label, and `created_at`. Their photos are in `import_draft_photos`, by position
  0–7, removed with the draft (`ON DELETE CASCADE`). A draft is checked against the same limits as an import when it
  is added, so it can be saved later. Adding, listing, and discarding drafts write no op.
- **Saving a draft** (`save_import_draft`) imports it with the owner's (possibly edited) text as the first revision
  and the draft's slug, photos, rating, note, label, and stored copy choice, and removes the draft, all in the
  import's transaction. A source imported meanwhile removes the draft and writes nothing else; a taken slug keeps
  the draft.
- Drafts are not entities: they are not in `EntityKind::ALL`, so `is_populated` ignores them, and they are in no
  snapshot, open export, or sync table. Leaving sync (clearing the enrollment) keeps them; replacing or deleting the
  library on this device removes them with the vault file.

## Pantry

The pantry (#189, R-11) uses the household `pantry_item` entity of ADR-025 §6.3 unchanged; this adds no table,
field, or version. Its writes go through typed actions in `vault/pantry.rs`, each one change (one batch, every op it
needs), with rows read inside that transaction:

- **Add** creates `name, present:true, deleted:false`; a live name already in stock writes nothing, one out of
  stock gets `present:true`; a deleted name is revived in one put (`deleted:false, name, present:true`, and an
  `unset` of every detail it had).
- **Edit** sets or unsets `qty`, `unit`, `par` (text as typed; empty text unsets) and `expiry` (a real date); `name`
  may change only case or surrounding space. **Stock** writes `present`; **delete** and **restore** write `deleted`.
- **Rename** to another name tombstones the old item and creates, or revives, the new one with the old stock state
  and details (unsetting the target's other details) in one batch; a live target refuses it and nothing is written.
- **Post-cook update** (D2-A) re-reads every reviewed item, writes nothing if any changed (`Stale`), and otherwise
  writes `present:false` and the reviewed `qty` change for each, in one batch.

Op shapes match the fixtures in `crates/fond-store/tests/fixtures/pantry-ops/`.

## Grocery lists

Grocery lists (#190, R-12) use the household `grocery_list` and `grocery_item` entities of ADR-025 §6.3 unchanged;
this adds no table, field, or version. Writes go through typed actions in `vault/grocery.rs`, each one change:

- **One list.** The app shows every live list as one and adds to the live list with the smallest ID. The first add
  creates a list named "Groceries" in the same batch. Two devices that each create one offline end up with two rows
  that read as one list.
- **Add** (by hand, or the reviewed rows of a recipe, each with its `recipe`) writes `checked:false` and an `aisle`
  key: the aisle of a live unchecked item with the same normalized name, else the shared rule in
  `fond_core::grocery`. Keys: `produce`, `meat_seafood`, `dairy_eggs`, `bakery`, `grains_pasta`, `canned`,
  `oils_vinegars`, `spices`, `condiments`, `baking`, `frozen`, `beverages`, `other`. Other text is kept as stored and
  shown under Other.
- **Edit** writes `name`, `qty`, `unit`; **check** and **move** write `checked` and `aisle` on each item the owner
  saw; **delete**, **clear checked**, and **remove recipe** write `deleted:true`, and **Undo** `deleted:false`.
- **Clear with a confirmed restock** also writes `present:true` on the chosen pantry items in the same batch, or
  nothing at all if one is no longer out of stock (`Stale`). No other grocery action writes to the pantry.
- Items of a recipe that isn't visible are hidden and counted, not deleted (ADR-025 §6.6).

Lines (same normalized name and checked state) and their combined quantities are computed for display, never stored.
Op shapes match the fixtures in `crates/fond-store/tests/fixtures/grocery-ops/`.

## Meal plans

Meal planning (#191, R-13) uses the household `meal_plan` and `meal_entry` entities of ADR-025 §6.3 unchanged; this
adds no table, field, or version. Writes go through typed actions in `vault/plan.rs`, each one change:

- **One plan.** The app shows every live plan as one calendar and adds to the live plan with the smallest ID. The
  first add creates a plan named "Meal Plan", with no `start`, in the same batch.
- **Add** writes an entry with its `plan`, `date`, `meal`, and `recipe`. A date is a Gregorian calendar day with no time
  zone. The app writes `breakfast`, `lunch`, `dinner`, or `snack`; other text is kept as stored and shown under its own
  name after them. The same recipe can be planned any number of times.
- **Move** always writes both `date` and `meal`, even when only one changes, so two concurrent moves resolve to one
  whole move. **Undo** of a move writes the previous `date` and `meal`.
- **Remove** writes `deleted:true`, and its **Undo** `deleted:false`.
- **Add to Groceries** writes one `grocery_item` per chosen ingredient and planned entry, each with its `recipe`, in
  one batch, or nothing at all if a reviewed recipe or its entries changed (`Stale`). It writes no plan entity. No
  plan action writes to the pantry.
- Entries of a recipe that isn't visible are hidden and counted, not deleted (ADR-025 §6.6).

Op shapes match the fixtures in `crates/fond-store/tests/fixtures/plan-ops/`.

## Op log and outbox

Every mutation runs in **one** SQLite transaction that writes the entity state, the op drafts, one `outbox` row, the
HLC, and the projection change, or nothing.

- `ops.draft` is the canonical (RFC 8785 restricted, ADR-025 §2) op body of §6.2: `entity`, `eid`, `hlc`, `id`
  (UUIDv7; a revision's ID is its op ID), `op`, `owner` (personal kinds only), `schema: 1`, `scope`, and `set`/`unset`,
  `parents`/`text`, or `covers`. A creating `put` sets `deleted: false`; later puts never write `deleted` except an
  explicit delete or restore.
- **Asset references in drafts are local:** `{"id": "<asset uuid>", "len": n}`. The `cek` and `hash` of §6.2 exist only
  once the asset record is sealed (its AAD needs the library and `K_name`). Sealing (below) seals the asset first and
  writes the complete `{cek, hash, id, len}` into the batch body. Drafts are never rewritten and op IDs never change.
- `outbox` has one row per local transaction in commit order (`txn`, `created_ms`, `op_count`, `draft_len`);
  `ops.txn` links the transaction's ops in order (`idx`). The commit also records the transaction's causal frontier in
  `sync_txn_frontier` when another stream has been applied. Sealing state lives in the sync tables (below), not in
  `outbox`. `ops.txn` is nullable for remote ops (#195).
- **Batch cap:** a mutation whose sealed batch could exceed 512 KiB (drafts + 16 KiB for batch fields + 192 bytes per
  asset reference) is refused with `TooLarge` before commit.
- **HLC:** each op takes the next tick (§6.5): `w = max(w, now)`, `c` increments on the same `w`, a clock set
  backwards never moves `w` back. If the counter is saturated, the write waits up to 100 ms of real time for the
  clock, then fails with `ClockBehind` and writes nothing.
- **Seed:** the initial seed (#187) is generated from authored state (entities, the full revision graph with edges,
  deletes and covers, sources), not by replaying the outbox; outbox rows written before sync was enabled are folded
  into it.

## Sync outbox and inbox

Implemented in `vault/sync.rs` (#187), driven by the enrollment engine (`fond-sync`), one CloudKit request per
action. Every sync table is device-local.

- **Seed.** The device that creates the library builds its seed once, in one transaction, from authored state, and
  records every earlier outbox transaction as folded into it (`sync_writer.folded_through`). Per recipe: a creating
  `put {slug}`, its sources and photos created live (`deleted: false`, every required field), then its revisions and
  deletes with their original IDs and HLCs in causal order (parents first; covered revisions before a delete). A
  delete travels in the same batch as the photo tombstones its original transaction wrote, so Restore works on
  every device; every other tombstone (`put {deleted: true}` after its creation) goes in later batches that carry no
  delete. Other kinds follow, then those tombstones. Field entities get fresh op IDs and HLC ticks; these seed ops
  are not added to `ops`, so the local op log and Restore are unchanged. A removed photo whose bytes are gone is left
  out (it can't be restored anywhere); a live photo without bytes stops the seed with an error. Units are packed
  under 512 KiB; a large revision history splits between revisions. The seed batch bodies in `sync_batches` are this
  device's merge baseline for #195.
- **Sealing.** A change is sealed after it commits (ADR-025 §6.4): seed batches first, then local transactions after
  the seed in commit order, one transaction each, durable (`synchronous = FULL`). Each batch seals its assets (a fresh
  content key and nonce per asset, stored in `sync_assets`; the sealed bytes aren't kept), completes their
  references, builds the body with the frontier captured at commit, checks the exact size, computes the link, and
  seals the record. The writer's `next_seq` and `link` advance in the same transaction. Sealed bytes never change.
- **Upload.** An upload session starts only after a fresh check of `h` against the pin, and covers the changes
  committed when it started. Work goes out in dependency order: the asset records the next batches reference, then
  those batches once every asset is confirmed, then the head `D` once every batch it covers is confirmed. An asset
  is re-sealed from the vault's bytes under its stored key and nonce, only if the bytes still match the photo's
  length and BLAKE3, and only if the record hashes to what the batch committed to. A save that finds our exact bytes
  counts as done; different bytes pause sync (diverged) and nothing is overwritten. The head is replaced only if
  iCloud holds the expected head, or an older head of this same chain. A confirmed batch marks its transaction in
  `sync_published`; a completed seed marks every folded transaction.
- **Inbox.** Fetched `E` and `D` records are opened under their actual names with every ADR-025 §5.2 check.
  Authenticated batches and heads of other streams are kept (`sync_inbox`, `sync_heads`) for apply (#195); this
  device's own records are compared with what it sealed. Records from a newer fond, invalid after authentication, or
  conflicting with a known record are kept as bounded evidence (`sync_evidence`); unreadable ones are reported and
  not kept. Assets are fetched by reference after apply (#195).
- **Forget.** Clearing the enrollment clears every sync table in the same transaction. A new library starts a new
  stream and a new seed.

### Joining (#188)

A device with no authored rows joins an existing library in one step, after it has everything it needs:

- **Fetch.** The zone's change feed is read page by page into the inbox; its token is saved with each page
  (`sync_zone`). An expired token restarts the enumeration once per session. A record from a newer fond pauses sync
  (update required); an invalid or forked record of the genesis stream pauses it (diverged).
- **Verify.** The genesis stream is checked from its first batch: contiguous, each `prev` the previous link, no
  frontier, and the link at the seed's `seq` equal to the `ready` header's commitment (ADR-025 §5.4). Fewer batches
  than the seed means waiting for iCloud (retried on the next check). Later genesis batches are included while they
  depend on no other stream; other streams are applied by #195.
- **Images.** Every asset reference in those batches is recorded in `sync_remote_assets`. The current image of each
  photo that ends live is required; others are fetched once and recorded as absent if iCloud doesn't have them.
  Fetched records are checked in ADR-025 §5.2 order against their reference and kept sealed until applied; the
  plaintext exists only in memory while the join is applied, and the sealed copy is dropped after.
- **Apply.** One durable transaction: refused if the vault has any authored row (the device is then *Refused* and
  forgets the join, so it never merges two libraries); otherwise every op is validated (known entity, schema 1,
  scope, owner, field types, required fields and `deleted: false` on creation, sorted and known revision edges,
  sorted optional `unset`) and applied in order: entity rows (dates from each op's HLC, so they match the device
  that wrote them), revisions and deletes, images, and each op into `ops` (`txn` NULL, the asset reference in its
  local form). The library's user becomes the vault's owner; the HLC follows the receive rule (§6.5); the genesis
  stream is recorded as applied; a writer starts for this device's new stream; projections are rebuilt for the
  replayed recipes; and the enrollment (join intent cleared, `active` set) is written in the same transaction.
- **Limit.** Remote ops have no `txn`, so on a joined device Restore doesn't yet bring back photos a recipe delete
  removed; #195 links remote batch identity.

## Projections

- Each recipe mutation re-projects that recipe and reassigns display slugs in the same transaction, so the
  incremental projection always equals a rebuild. `Vault::rebuild_projections` deletes every
  projection row and re-projects every visible recipe in one transaction; it is cancellable (checked between recipes
  and before commit) and rolls back on cancel.
- The rebuild runs under a SQLite **authorizer**, from before it reads the recipe list until after it commits, that
  allows writes only to the named projection tables and the `proj_fts` shadow tables, allows only the read-only
  `data_version` pragma (FTS5 uses it), and denies DDL, `ATTACH`, temp-schema writes, and every other pragma. The
  authorizer is installed once when the vault opens and is off (allows everything) except while a rebuild holds
  its guard ([ADR-026](adr/026-projection-guard-install-once.md)). Each switch flushes the statement cache and
  redefines a sentinel SQL function, which makes SQLite expire every prepared statement, FTS5's cached ones
  included, so each is authorized again under the new mode before it next runs; a rebuild started while a
  statement is running fails before changing anything, and only one guard can be active. A trigger that tried to
  write an authored row would fail the rebuild. Tests also fingerprint every non-projection table before and after
  a rebuild.
- Browse reads (`list_recipes`, `search`, `list_tags`, `recipe_document`, `browse_photo*`) see only visible
  recipes and live photos: a stale ID of a deleted recipe reads nothing, and a photo under a hidden recipe is
  never shown or thumbnailed. A row's cover is the first live photo whose bytes are present, by `(pos, id)`. A
  thumbnail is stored only if the image it was made from is still the photo's current asset.
- Display slugs (§6.3): among visible recipes with the same authored slug, the lowest ID keeps it and the others get
  `-2`, `-3`, … in ID order, skipping names another recipe holds.
- A displayed text that does not parse is projected with `parse_error` and a title from the slug; it is never
  dropped.

### Projection version (#265)

Projections are made by the build that writes them, so a parser or projection change would leave existing recipes'
search text and structured rows as an older build made them. `PROJECTION_VERSION` (in
`crates/fond-store/src/vault/projection.rs`, starting at 1) names the current reading of recipes, and the
device-local `vault_meta.projection_version` records the version the stored projection was last fully made with.
It is not an op, never synced, and not in snapshots or exports. The format is unchanged: no table or migration is
added, and builds without it ignore the key.

- `Vault::projection_status` reads it: **due** when the key is missing and the library has any recipe row, or the
  key is lower than `PROJECTION_VERSION`; **newer** when it is higher (an older build never rebuilds a newer
  build's rows); otherwise **current**. A value that isn't a whole number counts as missing.
- `Vault::refresh_step(after, budget)` refreshes in steps: in one transaction under the projection guard it
  re-projects recipes with an ID after `after`, in ID order, until the next one would run past the budget (at least
  one recipe), then reassigns display slugs and commits. The last step drops the guard, writes the key, and commits.
  Each step replaces whole recipes, so an interruption leaves every recipe either as it was or refreshed, and the
  refresh still due; the next one starts over. Ordinary edits between steps re-project as usual, so the result
  equals `rebuild_projections`.
- The app checks after each unlock, in the background (`FondVault::refresh_projections_if_due`, 15 ms steps, each
  its own vault job so the owner's work runs between them), and reloads the library when a refresh ran. A new,
  empty library is marked current on that first check (`mark_projection_current`).
- Snapshot restore, open-export import, and sync join project every recipe themselves and write the key in the same
  transaction (the import, after its last recipe), so they leave nothing due.
- Raise `PROJECTION_VERSION` whenever parsing or projection output changes. `tests/projection_golden.rs` projects
  a fixed set of recipes and compares every projection table with `tests/fixtures/projection/golden.json`, which
  records the version it was made with; it fails when the output changes without a raise, and says to regenerate the
  file (`FOND_UPDATE_PROJECTION_GOLDEN=1`) when the version changes.

## Not in v1

Remote apply, field-level LWW and conflict rows, rollback and gap detection, asset download, quarantine (#195);
version suspension (#196). Snapshots, open export, and the ID manifest (#184) have their own specs: [snapshot format](snapshot-format-v1.md)
and [export format](export-format-v1.md). The CLI's
`fond reindex` and `fond.db` are unchanged.
