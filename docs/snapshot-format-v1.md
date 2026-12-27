# Vault snapshot format v1 (`FONDSNP1`)

Status: **draft for review (N-12)**. Owner and second-model sign-off is required before a real library is backed
up with it. Implementation: `crates/fond-store/src/vault/snapshot.rs` (#184). Vectors:
[`test-vectors/snapshot-v1/`](../test-vectors/snapshot-v1/README.md).

**Replaced, not signed off.** [ADR-027](adr/027-shared-kafkade-vault-format.md) (2026-12-26) replaces this format with the
shared kafkade [backup file](https://github.com/kafkade/kafkade-core/blob/main/docs/vault-format.md#backup-file): age
with a passphrase, around a restricted tar archive. Its sign-off (#240) has been paused since 2026-12-25 and won't
happen. The code and vectors stay, for test data only, until fond adopts the shared backups in kafkade-core's Phase 2.

A snapshot is an encrypted, passphrase-protected copy of a vault's authored state (ADR-024 D-12, release-alpha
R-14): every authored row, including the full revision history, deletes, conflict heads, tombstones, and the op
log; and every photo whose bytes are on the device. It never contains keys, credentials, thumbnails, projections,
or sync-resume state. It restores only into a newly created, never-written vault.

All integers are little-endian. "Fail" means the reader stops, reports a generic "wrong passphrase or damaged"
error, and writes nothing.

## 1. File layout

```text
header (60 bytes) ‖ frame₀ ‖ frame₁ ‖ … ‖ frameₙ        (then end of file)
frame = ct_len u32 ‖ ct (ct_len bytes)
```

### 1.1 Header

| Offset | Size | Field | v1 value |
| --- | --- | --- | --- |
| 0 | 8 | magic | `FONDSNP1` |
| 8 | 1 | version | `1` |
| 9 | 1 | kdf | `1` = Argon2id, version 0x13 |
| 10 | 2 | reserved | `0` |
| 12 | 4 | m_kib | `65536` |
| 16 | 4 | t | `3` |
| 20 | 4 | p | `1` |
| 24 | 16 | salt | random per snapshot |
| 40 | 16 | stream_nonce | random per snapshot |
| 56 | 4 | chunk_size | power of two, 65536 ..= 4194304 (writers use 1048576) |

A v1 reader accepts **only** this KDF profile (m = 65536 KiB, t = 3, p = 1) and the chunk sizes above, and refuses
anything else before deriving a key, so a hostile header cannot demand unbounded memory or time. A later version
may admit other reviewed profiles. Readers run one Argon2 derivation at a time.

### 1.2 Keys

```text
K           = Argon2id(password = UTF-8(NFC(passphrase)), salt, m_kib, t, p, output = 32 bytes)
payload_key = BLAKE3.derive_key("fond.snapshot.v1 2026-12-05 payload key", K)
```

The passphrase is normalized to Unicode NFC and must then be 12 to 1024 Unicode scalar values long. `K` is erased
after deriving `payload_key`. The payload key is used only for this file's frames.

### 1.3 Frames

Frame `i` (counting from 0) seals plaintext `ptᵢ`:

```text
nonceᵢ = stream_nonce ‖ u64(i)                       (24 bytes)
aadᵢ   = header (60 bytes) ‖ u64(i) ‖ u8(finalᵢ)
ct     = XChaCha20-Poly1305(payload_key, nonceᵢ, aadᵢ, ptᵢ)   (ct_len = len(ptᵢ) + 16)
```

- Every frame except the last has `len(pt) = chunk_size`; the last frame (`final = 1`) has
  `0 ≤ len(pt) < chunk_size`. A payload whose length is a multiple of `chunk_size` ends with an empty final frame.
  The split is therefore unique.
- A reader checks `16 ≤ ct_len ≤ chunk_size + 16` before allocating. After reading a frame it reads up to 4 more
  bytes: none means this frame is final; exactly 4 is the next frame's length (this frame is not final); 1 to 3
  bytes fail (a partial frame). It then opens the frame with that `final` bit and checks the size rule above.
  I/O errors propagate.
- A file has at most 2³² frames.
- Because the index and the final bit are authenticated, reordered, dropped, duplicated, or appended frames and
  truncation at any point (including just before an empty final frame) all fail. The header is part of every
  frame's AAD, so changing any header byte fails too. A fresh random salt and stream nonce per snapshot keep
  (key, nonce) pairs unique.

## 2. Payload

The concatenated frame plaintexts are a record stream:

```text
record = type u8 ‖ len u32 ‖ body (len bytes, len ≤ 32 MiB)
```

| Type | Name | Body | Rule |
| --- | --- | --- | --- |
| 1 | MANIFEST | JSON object | first record, exactly once |
| 2 | ROW | JSON array `[table, [values…]]` | tables in the order of §3; within a table, any order |
| 3 | ASSET | asset UUID (16 bytes, RFC 4122 byte order) ‖ image bytes | after every ROW record; each asset at most once |
| 4 | END | JSON object | last record; the payload ends exactly after it |

JSON is UTF-8 with no duplicate object keys and no fractional numbers. Integers are within ±(2⁵³ − 1).

**MANIFEST**: `{"format": "fond-snapshot", "version": 1, "vault_format": 1, "created": <ADR-025 time>,
"app": <text>, "owner_user": <uuid or null>, "tables": {<table>: [<column>…]}}`. `tables` must equal §3 exactly.
`owner_user` is null only for a vault that was never written.

**ROW values**, per column type in §3: `text` → JSON string; `int` → JSON integer; `text?`/`int?` → the same or
`null`; `blob` → `{"b64": <standard base64 with padding>}` carrying the exact bytes (`recipe_revisions.text` is the
recipe's exact Cooklang bytes; `ops.draft` is the canonical op draft).

**ASSET**: the bytes of `photo_asset_bytes` for that asset. Its length must equal `photo_assets.len` and its
BLAKE3 hex must equal `photo_assets.plain_hash`. Assets whose bytes are not on the device have no ASSET record.

**END**: `{"rows": {<every table>: <count>}, "assets": <count>, "asset_bytes": <total>}`, equal to what was read.

## 3. Tables (vault format v1)

Insert order; columns are frozen for v1.

| Table | Columns (type) |
| --- | --- |
| users | id text, scope text, owner text?, name text, deleted int, created_at text, updated_at text |
| recipes | id text, scope text, owner text?, slug text, created_at text, updated_at text |
| recipe_revisions | id text, recipe text, text blob, hlc_w int, hlc_c int, created_at text |
| recipe_revision_parents | rev text, parent text |
| recipe_deletes | id text, recipe text, hlc_w int, hlc_c int |
| recipe_delete_covers | del text, rev text |
| photo_assets | id text, len int, plain_hash text, created_at text |
| photos | id text, scope text, owner text?, recipe text, asset text, pos int, deleted int, deleted_at text?, created_at text, updated_at text |
| sources | id text, scope text, owner text?, recipe text, namespace text, key text, imported text, label text?, deleted int, created_at text, updated_at text |
| notes | id text, scope text, owner text, recipe text, body text, deleted int, created_at text, updated_at text |
| ratings | id text, scope text, owner text, recipe text, score int, deleted int, created_at text, updated_at text |
| cook_logs | id text, scope text, owner text, recipe text, started text, finished text, steps_done int?, steps_total int?, notes text?, deleted int, created_at text, updated_at text |
| diets | id text, scope text, owner text, kind text, value text, deleted int, created_at text, updated_at text |
| pantry_items | id text, scope text, owner text?, name text, present int, qty text?, unit text?, par text?, expiry text?, deleted int, created_at text, updated_at text |
| grocery_lists | id text, scope text, owner text?, name text, deleted int, created_at text, updated_at text |
| grocery_items | id text, scope text, owner text?, list text, name text, checked int, qty text?, unit text?, aisle text?, recipe text?, deleted int, created_at text, updated_at text |
| meal_plans | id text, scope text, owner text?, name text, start text?, deleted int, created_at text, updated_at text |
| meal_entries | id text, scope text, owner text?, plan text, date text, meal text, recipe text, deleted int, created_at text, updated_at text |
| outbox | txn int, created_ms int, op_count int, draft_len int |
| ops | id text, txn int?, idx int, entity text, eid text, op text, hlc_w int, hlc_c int, draft blob |

Not included: `vault_meta` (except the owner, in the manifest), `hlc_state`, `photo_thumbnails`, projections. The
outbox carries only batch membership (which ops were written together), which Restore uses to tell photos removed
with a recipe from photos removed on their own. Sync (#187) adds sealing and publishing columns that are **never**
part of a v1 snapshot.

## 4. Restore

1. Read and check the header; derive the key.
2. Open one transaction on the target vault and check it was never written (no authored rows, no op log, no
   owner, clock at zero).
3. Read records, inserting rows in §3 order and asset bytes, checking every rule of §2.
4. After END: the stream must be exhausted (final frame, then end of file) and END must match the counts.
5. Check the vault's invariants: canonical UUIDs; revision parents and delete covers within one recipe; an acyclic
   revision graph; photos, sources, and journal rows reference existing recipes (hidden ones included); grocery
   items and meal entries reference existing lists and plans, but may name a recipe that isn't in the library (a
   hidden recipe an export left out, or one sync hasn't delivered); every recipe has a revision; ratings sit at
   their derived IDs; the owner is a user; every op draft is canonical JSON matching its row, including its clock;
   every revision and delete is its op (same ID, recipe, and clock); outbox counts match their ops; clocks are in
   range; revision text is UTF-8; SQLite foreign keys and integrity hold.
6. Record device state: the owner, `hlc_state` = the highest clock among ops, revisions, and deletes, `sync_opt_in = 0`,
   `lineage = restored-snapshot`, `restored_from = <created>`. Rebuild the projections inside the transaction.
7. Commit. Any failure rolls everything back.

A restored library is **disconnected from sync** (D-12). When sync is enabled (#187), it seeds the library once
from authored state and never replays restored batches. Swapping the restored vault in for the current one is the
app's job (a journaled, crash-safe switch; the current library is kept set aside).

## 5. Test vectors

`test-vectors/snapshot-v1/vectors.json` (from `generate.py`, an independent libsodium + blake3 implementation)
pins the derived keys (including two NFC-equivalent passphrases), files for one chunk, an exact multiple of the
chunk size (empty final frame), two chunks, and an empty library's full record stream, and a tamper set: flipped
ciphertext, salt, nonce, chunk-size, and tag bytes; truncation at a frame boundary, inside a frame, inside a length,
and just before an empty final frame; a trailing byte; an appended frame; swapped frames; a wrong passphrase. The
Rust tests re-encode every file byte for byte, decode it, restore the empty library, and check that every tampered
file fails.
