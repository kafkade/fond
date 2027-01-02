# ADR-025: Sync Protocol v1 — Encrypted Op Log over CloudKit

**Status**: Accepted
**Date**: 2026-12-01 (amended 2026-12-07, #187: when a batch is sealed, §5.3 and §6.4; seed splits, §6.1; no byte changes)
**Amended by**: [ADR-027](027-shared-kafkade-vault-format.md) (2026-12-26) — partly superseded by the shared kafkade vault format; see [Amendment](#amendment-2026-12-26-shared-kafkade-vault-format).
**Amended**: 2027-01-02 (spec 007) — an imported note's identity; see [Amendment](#amendment-2027-01-02-imported-notes).
**Decision**: Sync every authored entity between the owner's devices as hash-chained, transaction-sized
batches of ops, sealed with XChaCha20-Poly1305 under keys derived from a random library root key, stored
as opaque records in the owner's CloudKit private database, and merged deterministically using per-batch
causal frontiers, hybrid logical clocks, and a revision graph for recipe text.
**Implements**: [ADR-024](024-iphone-mac-first-product-direction.md) D-06 – D-09 and D-12; requirements
R-15 – R-18, N-01, N-02, and N-12 in [release-alpha.md](../release-alpha.md).
**Test vectors**: [`test-vectors/sync-v1/`](../../test-vectors/sync-v1/), verified by an independent Python
generator (libsodium, `blake3`) and a Rust reference test (`crates/fond-store/tests/sync_v1_vectors.rs`).

The key words MUST, MUST NOT, SHOULD, and MAY are normative. Anything this ADR does not define is not
part of protocol v1; implementations MUST NOT invent it without amending this ADR and its vectors.

## Amendment (2026-12-26): shared kafkade vault format

The maintainer approved [ADR-027](027-shared-kafkade-vault-format.md) on 2026-12-26. When fond adopts the shared
[kafkade vault format](https://github.com/kafkade/kafkade-core/blob/main/docs/vault-format.md) (sync in kafkade-core's
Phase 3), it replaces parts of this protocol. Until then this ADR still describes what `fond-sync` and
`test-vectors/sync-v1/` implement.

| Section | From 2026-12-26 |
| --- | --- |
| §1 Primitives | Replaced: SHA-256, HMAC-SHA256 and HKDF-SHA256 instead of BLAKE3 |
| §2 Encodings | Kept for fond's app data (JSON, UUIDs, HLC). Record-name base32 and the kit's encoding are replaced |
| §3.1 Database key | Kept |
| §3.2 Library root key | Replaced: the key stays on the device unless the owner turns on iCloud Keychain |
| §3.3 Rotation and new library | Changed: key changes become possible, for example after removing a device. If the recovery code may have been copied, fond makes a new code and a new key together |
| §3.4 Recovery kit | Replaced by the 30-character recovery code and the device QR code |
| §4 CloudKit layout | Replaced by the shared zones, pointer and record names |
| §5.1 Envelope and padding | Replaced by the shared sealed record, with no cipher field, new kinds and padding from 1 to 512 KiB |
| §5.2 Opening an envelope | Kept: checks in a fixed order that stop at the first failure, and no cloud writes after a failure. The steps themselves are replaced |
| §5.3 Streams, chains and heads | Kept, with the shared batch and head layouts and SHA-256 links |
| §5.4 Progress, gaps and rollback | Kept. The seed commitment is replaced by the shared header's checkpoints and snapshots |
| §6 Op model and merge | Kept as fond's app data inside each batch. Derived entity IDs (§6.3) use SHA-256 instead of BLAKE3 (ADR-027). `frontier` becomes the shared `needs` list, and an asset reference becomes a file reference |
| §7 Enrollment | Replaced by the shared setup, join and recovery steps. Kept: opt-in on each device; a key that arrives never starts sync; a missing key never creates a library; two populated libraries are never merged; a restored library starts disconnected |
| §8 Version safety | Kept (R-17) |
| §9 Assets | Replaced: photos travel in chunks without their own keys. fond's rules for removing and restoring photo bytes stay fond's |
| §10 Threat model | Changed: the Apple Account takeover row applies only if the owner turns on iCloud Keychain. By default, a key change shuts a removed device out of new data |

## Amendment (2027-01-02): imported notes

Accepted by the maintainer with the plan of [spec 007](../../specs/007-paprika-import/plan.md) (Paprika import) on
2027-01-02.

- **Change**: §6.3's identity for `note` becomes "UUIDv7, or derived `["note-source",namespace,key,owner]` when
  created by import". `namespace` and `key` are the import source's (§6.3 "Import keys"); `owner` is the note's owner
  as lowercase hyphenated text. The derivation is the one every derived ID uses. A new vector in
  [`test-vectors/sync-v1/`](../../test-vectors/sync-v1/) (`derived_ids`) fixes it.
- **Why**: two devices that import the same recipe before syncing must converge on one recipe, one rating, and one
  note (spec 007 FR-006). The recipe, source, and rating IDs were already derived; a random note ID gave two copies of
  the same note. Concurrent creating puts of a derived ID merge field by field (§6.6).
- **Compatibility**: receivers don't check a note ID's version, so builds from before this amendment accept a derived
  note ID. Notes the owner writes keep UUIDv7 IDs. Envelopes, batch bodies, and the other vectors are unchanged.

## Context

ADR-024 makes the app's SQLCipher vault authoritative and requires that everything the owner authors syncs
between an iPhone and a Mac, end to end encrypted, with CloudKit as a ciphertext-only relay. The previous
zero-knowledge design (FONDENC2, ADR-020) failed three review rounds largely because canonical encodings and
transcripts were left undefined. This ADR therefore fixes every byte that a vector depends on, keeps the
alpha to one user and two or more of that user's devices, and removes machinery the alpha does not need
(in-place key rotation, household sharing, compaction, fine-grained padding).

Constraints carried in:

- Automatic enrollment through iCloud Keychain (OD-3): whoever controls the owner's Apple Account and can
  recover its Keychain can decrypt the synced library.
- Sync is opt-in on each device; local use needs no Apple Account.
- Ops and tombstones are retained forever in the alpha; a new device replays the whole log.

## Decision

### 1. Primitives (suite 1)

| Purpose | Primitive |
| --- | --- |
| AEAD | XChaCha20-Poly1305 (IETF construction, 24-byte nonce, 16-byte tag) |
| Nonces | 24 bytes from the OS CSPRNG for every seal; never counters, never derived |
| Key derivation and domain-separated hashing | BLAKE3 `derive_key(context, material)` (32-byte output) with the context strings in §1.1 |
| Record-name PRF | BLAKE3 keyed hash with a 32-byte key |
| Content hash | BLAKE3-256 (`blake3::hash`) |

There is no password-based KDF in sync: every sync key is 256 bits of CSPRNG output. Argon2id is used only
by the vault snapshot format (#184).

#### 1.1 Context strings

All are ASCII, used exactly as written:

| Name | Context string | Material |
| --- | --- | --- |
| `CTX_HEADER` | `fond.sync.v1 2026-12-01 library header key` | root key |
| `CTX_BATCH` | `fond.sync.v1 2026-12-01 op batch key` | root key |
| `CTX_HEAD` | `fond.sync.v1 2026-12-01 stream head key` | root key |
| `CTX_NAME` | `fond.sync.v1 2026-12-01 record name key` | root key |
| `CTX_CHAIN` | `fond.sync.v1 2026-12-01 chain link` | link transcript (§5.3) |
| `CTX_KIT` | `fond.sync.v1 2026-12-01 recovery kit check` | kit payload (§3.4) |
| `CTX_EID` | `fond.sync.v1 2026-12-01 derived entity id` | id material (§6.3) |

### 2. Encodings

These rules apply everywhere in this ADR.

- **Integers in binary layouts** are unsigned, big-endian, with the width stated (`u8`, `u16`, `u32`, `u64`).
- **UUIDs in binary layouts** are the 16 bytes in RFC 9562 network order. **UUIDs in JSON** are lowercase,
  hyphenated, 36-character strings. Decoders MUST reject any other text form.
- **Bytes in JSON** are lowercase hexadecimal strings with no prefix. Decoders MUST reject uppercase.
- **JSON bodies** are canonical JSON per RFC 8785 (JCS), restricted as follows: values are objects, arrays,
  strings, `true`, `false`, and integers in `0 … 2^53 − 1`. Floats, negative numbers, exponents, and `null`
  are forbidden. Object keys are ASCII, so JCS key order is plain byte order. Strings are escaped exactly as
  JCS requires (`\"`, `\\`, `\b`, `\f`, `\n`, `\r`, `\t`, other U+0000–U+001F as `\u00xx` with lowercase
  hex; everything else, including non-ASCII, as raw UTF-8). No Unicode normalization is applied to any
  string. A decoder MUST reject non-canonical input (re-encode and compare bytes), duplicate keys, unknown
  keys in a structure whose schema it knows, and forbidden values. Optional fields are **omitted** when
  absent; there is no `null`.
- **Base32 for record names** is RFC 4648 base32 with the lowercase alphabet `abcdefghijklmnopqrstuvwxyz234567`
  and no padding; 16 bytes encode to 26 characters, the final 2 bits are zero.
- **Crockford base32 for the recovery kit** uses the alphabet `0123456789ABCDEFGHJKMNPQRSTVWXYZ`; see §3.4.
- **HLC** in JSON is `{"c":counter,"w":wall_ms}` with `wall_ms` in `0 … 2^53 − 1` (Unix milliseconds) and
  `counter` in `0 … 65535`. The total order of two writes is `(w, c, stream_id bytes, op_id bytes)`,
  compared lexicographically.

### 3. Keys

#### 3.1 Database key (device-local)

Unchanged from ADR-024 D-06: 32 random bytes in a Keychain item with
`kSecAttrAccessibleWhenUnlockedThisDeviceOnly` and access control `.userPresence` (Face ID / Touch ID with
passcode fallback). It is never derived from, wrapped by, or stored alongside the sync root key, and it never
leaves the device.

#### 3.2 Library root key (sync key)

- `root` is 32 CSPRNG bytes and `library_id` is a random UUIDv4, both generated by the device that creates
  the library (§7).
- It is stored in one **synchronizable** Keychain item (iCloud Keychain) with
  `kSecAttrAccessibleAfterFirstUnlock`. Synchronizable items cannot be device-only or carry biometric access
  control, so this item is **not** behind Face ID; fond reads it only while the vault is unlocked, holds it
  only in memory, and zeroizes it on relock.
- The item value is the 52-byte kit payload `library_id[16] || generation u32 || root[32]` (§3.4), so a
  device always knows which library a key belongs to.
- Derived keys: `K_header = derive_key(CTX_HEADER, root)`, `K_batch = derive_key(CTX_BATCH, root)`,
  `K_head = derive_key(CTX_HEAD, root)`, `K_name = derive_key(CTX_NAME, root)`.
- Asset content keys are separate: 32 CSPRNG bytes per asset version, carried only inside the op that
  references the asset (§6.2).

#### 3.3 Generation, rotation, and starting a new library

`generation` is a `u32` that is **always 1 in protocol v1**. A device MUST reject any record whose generation
differs from its pinned generation. In-place rotation is out of scope for the alpha.

The response to a suspected root compromise (lost kit, lost device, or Apple Account takeover), and the way
to make a restored vault the synced library, is the explicit **new-library operation**:

1. The owner confirms on one device, after the app has made and verified a vault snapshot (R-14).
2. The device persists a **reset intent** (account, new `library_id`, new `root`, new genesis stream) in the
   vault, then **deletes the zone `fond`** (all records, including `h`, are removed from the active
   database), recreates it, and continues in *Creating* (§7.3) with the intent's values.
3. Only after the new `h` is confirmed does it overwrite the synchronizable Keychain item with the new
   payload (whose `library_id` differs) and show the new recovery kit.
4. Every other device sees its pinned library missing or replaced (§7.1) and pauses; it re-joins only when
   the owner turns sync off and on there. A populated device is *Refused* and must discard its vault after a
   snapshot, or export it.

An interrupted reset resumes from the persisted intent. A stale device re-fetches `h` and compares it with
the pin before every upload session (§7.1) and pauses on any zone-not-found or change-token-reset error, so it
normally writes nothing after a reset. A preflight read is not a fence, though: a stale write that races the
reset lands in the new zone under the old library's keys, cannot authenticate under the new `library_id` and
root, and is therefore an **unreadable record** (§5.2) that is skipped and reported, never applied. The app MUST present the operation
as deliberate, not as routine recovery, and MUST say that CloudKit may retain deleted records in its own
backups.

A future rotation ADR must define at least: a prepare/commit boundary across the header and the Keychain;
the old-generation stream frontiers admitted into the new generation; that old roots become read-only for
that committed history; a reissue path for uncommitted edits; generation-aware record lookup; and the honest
limit that, under OD-3, a lost device still signed in to the Apple Account receives the new root.

#### 3.4 Recovery kit

- **Payload** `P = library_id[16] || generation u32 || root[32]` (52 bytes).
- **Check** `C = derive_key(CTX_KIT, P)[0..4]`. The check detects typing errors only; it is not
  authentication.
- **Code** `K = Crockford-base32(P || C)`: 56 bytes = 448 bits, encoded MSB-first in 5-bit groups as 90
  characters, the final 2 padding bits zero. Displayed as `FK1-` followed by 18 groups of 5 characters joined
  by `-`.
- **Decoding**: strip a leading `FK1-` (case-insensitive) if present; remove `-` and ASCII whitespace;
  uppercase; map `O` → `0` and `I`, `L` → `1`; reject `U` and any character outside the alphabet; require
  exactly 90 characters and zero padding bits; require `C` to match. Then the decoder MUST verify the kit
  against the library by opening the header record (§5) with the kit's root and comparing `library_id`, and
  against any pinned state (§7.1), before storing it.
- The printed kit also shows the library ID, generation, and creation date. It is shown once at creation,
  requires an explicit "I saved it" confirmation, and can be shown again only after a vault unlock.

### 4. CloudKit layout

- One custom zone named `fond` in the private database of the container `iCloud.com.kafkade.fond`.
- Record types and names:

| Type | Name | Contents | Written |
| --- | --- | --- | --- |
| `H` | literal `h` | Library header envelope (kind 1) | Created once with a server-enforced create-only save; replaced once from `seeding` to `ready` with a conditional save (§7); removed only by the new-library operation (§3.3) |
| `E` | `name(0x02, stream_id[16] \|\| seq u64)` | Op batch envelope (kind 2) | Create-only |
| `D` | `name(0x03, stream_id[16])` | Stream head envelope (kind 3) | Conditional save by its own stream |
| `A` | `name(0x04, asset_id[16])` | Asset envelope (kind 4) | Create-only; every upload uses a fresh UUIDv7 `asset_id`; deleted only as §9 allows |

- `name(d, x) = base32(BLAKE3-keyed(K_name, [d] || x)[0..16])`.
- Each record has exactly one field, `p`: bytes for `H`, `E`, `D`; a `CKAsset` for `A`. No other field,
  record type, zone, or share is used.
- **Discovery.** Devices learn about records by enumerating the zone with CloudKit's zone-change feed
  (`CKFetchRecordZoneChangesOperation` with a persisted change token), which reports new, changed, and
  deleted records. A device never needs to know a stream's UUID in advance: it opens each `E` and `D` record
  under its **actual** name and then checks that the name re-derives from the record's authenticated contents
  (§5.2 step 9). A change-token reset means "re-enumerate everything", never "the library is gone".
- **Metadata exception to "random record names".** Names are keyed-PRF outputs, not fresh randomness: they
  are opaque without `root` but stable, so CloudKit can link a record's retries, a stream head's updates, and
  an asset's later deletion. The fixed name `h` reveals that a fond library exists. CloudKit also observes
  record types, counts, creation and modification times, padded sizes, deletions, access patterns, and
  client IP addresses. N-01's "random record names" is satisfied in this sense (no plaintext identifier is
  derivable from a name) and this exception is recorded in release-alpha.md.

### 5. Envelope

#### 5.1 Layout

Every record is one envelope:

```text
prelude    = "FSE1" | version u8 = 1 | suite u8 = 1 | kind u8 | generation u32 | nonce[24]     (35 bytes)
aad        = prelude | library_id[16] | name_len u8 | name (ASCII record name)
plaintext  = body_len u32 | body | zero padding
record     = prelude | XChaCha20-Poly1305-Seal(key, nonce, aad, plaintext)                  (ct || tag)
```

| Kind | Meaning | Key | Body | Padding bucket | Max body |
| --- | --- | --- | --- | --- | --- |
| 1 | Library header | `K_header` | JCS JSON (§5.2) | 256 bytes | 4 KiB |
| 2 | Op batch | `K_batch` | JCS JSON (§6) | 256 bytes | 512 KiB |
| 3 | Stream head | `K_head` | JCS JSON (§5.3) | 256 bytes | 4 KiB |
| 4 | Asset | per-asset `cek` | raw image bytes | 65,536 bytes | 32 MiB |

The plaintext length (`4 + body_len + padding`) is the smallest multiple of the bucket that is at least
`4 + body_len`. Size buckets are deliberately coarse; they hide small differences but sizes still leak to
within a bucket.

#### 5.2 Opening an envelope

The kind is fixed by the CloudKit record type (`H` → 1, `E` → 2, `D` → 3, `A` → 4); the record name is the
record's actual name. A receiver MUST perform these checks **in this order** and stop at the first failure:

1. **Size**: the record is at least 51 bytes and at most `35 + padded(max body) + 16` for the kind; check
   this before downloading or allocating further.
2. **Magic** is `FSE1`, else **reject** (a record with a wrong magic is rejected even if its version is also
   unknown).
3. **Version and suite** are 1, else **unsupported** (R-17; distinct from tamper).
4. **Kind** equals the kind of the record type, else **reject**.
5. **Generation** equals the pinned generation (or the kit's, before pinning), else **reject**.
6. **Asset reference** (kind 4 only): the record name equals `name(0x04, ref.id)` and the BLAKE3 hash of the
   whole record equals `ref.hash`, else **reject**. The reference comes from an applied op, never from
   CloudKit metadata.
7. **AEAD**: rebuild the AAD from the prelude, the pinned `library_id`, and the record name, and open. Tag
   failure → **reject**.
8. **Plaintext**: `body_len` is at most the kind's max body (**cap**); the plaintext length equals the
   bucketed length for `body_len`; every padding byte is zero. Else **reject**.
9. **Body**: for kinds 1–3, parse under §2 (canonical, restricted, schema-valid); a body `v` greater than
   supported → **unsupported**. Then bind: kind 1 requires name `h` and `library` equal to the pinned or kit
   `library_id`; kind 2 requires `name = name(0x02, stream || seq)` from the body; kind 3 requires
   `name = name(0x03, stream)` from the body; kind 4 requires the plaintext length to equal `ref.len`.
   Else **reject**.

Handling: an **unsupported** result (step 3, or a newer body `v` at step 9) always takes the R-17 path in §8:
the record is retained and the device stops publishing and pauses until it is updated. (Anyone with CloudKit
write access can trigger this pause; they can equally make sync unavailable by deleting records.) Any other
failure before or at step 7 cannot be attributed to a stream; the record is reported as an **unreadable
record**, skipped, never applied, never deleted, and never overwritten, and sync of authenticated streams
continues. A record that fails at step 8 or 9 is attributed (its kind and the key
authenticated it) and pauses its stream (or all sync, for `h`). Receivers MUST NOT write to CloudKit in
response to any failure.

**Header body** (kind 1):

```json
{"created":{"c":0,"w":1764633600000},"generation":1,"genesis":"<stream uuid>","library":"<uuid>","min_reader":1,"seed":{"link":"<hex32>","seq":42,"stream":"<uuid>"},"state":"ready","v":1}
```

`state` is `"seeding"` (then `seed` is omitted) or `"ready"` (then `seed` is present and `seed.stream`
equals `genesis`). `seed.seq = 0` with `seed.link` all zeros means an empty seed. `min_reader` is the lowest
protocol version that can read this library.

#### 5.3 Streams, chains, and heads

- A **stream** is one writer incarnation on one device. It has a random UUIDv4 `stream_id`. A device MUST
  start a new stream when it creates or joins a library, after a vault snapshot restore, after reinstall or
  migration, and whenever its writer state (`seq`, `link`) cannot be proven current. Streams are never
  reused, so `(stream_id, seq)` and record names never collide across incarnations.
- Batches in a stream have `seq = 1, 2, 3, …` with no gaps. `link_0` is 32 zero bytes.
  `link_n = derive_key(CTX_CHAIN, stream_id[16] || seq u64 || link_{n−1}[32] || BLAKE3(body_n))`, where
  `body_n` is the batch body bytes (§6), which themselves contain `prev = link_{n−1}`.
- A batch's ops, their order, and its frontier are fixed in the vault transaction of the mutation that
  produced them; its `seq`, body bytes, link, and sealed record are fixed and persisted, in commit order,
  before any part of it is uploaded (§6.4). Once fixed they never change: an upload retry sends the
  **identical** record bytes. If a create-only
  save finds a record already at that name, the writer fetches it and treats the save as done only if its
  bytes equal the retained bytes; otherwise it pauses (fork).
- A batch is **committed** when its `E` record exists; a reader that discovers an `E` before the stream's
  `D` (for example, the writer crashed before updating its head) verifies and applies it normally. After the
  server confirms batches up to `n`, the writer updates its head `D` with body
  `{"link":"<hex32>","seq":n,"stream":"<uuid>","v":1}`. A head is a checkpoint for rollback detection, not a
  commit marker.

#### 5.4 Progress, gaps, and rollback

Each device persists, per stream: every verified `link_n` (it retains the batches anyway), the highest
**verified** `seq` (chain-checked, possibly not yet applied), the highest **applied** `seq`, and the highest
**witnessed** head `(seq, link)`, plus every witnessed head `(seq, link)` above the verified `seq`
(retained until the chain is verified past it and its link checked, so a later head never erases an
unchecked checkpoint). It also persists the set of record names it has verified, so the change feed's
deletions can be checked.

- **Gap**: a witnessed head is ahead of the batches that can be fetched, or a batch is missing below a
  fetched one. Show "waiting for iCloud" and, after 24 hours, "sync incomplete"; never skip.
- **Rollback or fork** — pause sync visibly and apply nothing further from that stream when any of these
  holds:
  - a fetched head's `seq` is lower than the witnessed head's `seq`;
  - a fetched head has the witnessed `seq` but a different link;
  - a fetched head's `seq` is at or below the verified `seq` and its link differs from the verified link at
    that `seq`;
  - when the chain is verified up to the `seq` of any retained witnessed head, the computed link differs from
    that head's link;
  - a batch's `prev` does not equal the verified link at `seq − 1`, or a second, different batch appears at
    a verified `seq`;
  - the change feed reports deletion of a verified `E` record or of the stream's `D`;
  - the device's **own** committed batches are missing from CloudKit.

  Repair is allowed only by re-uploading the device's own retained bytes to names that are empty; a divergent
  record is never overwritten, and only the writing device re-uploads its stream.
- **Seed verification**: a joining device becomes *Active* only after it has verified the genesis stream up to
  `seed.seq` and the computed link equals `seed.link` (or `seed.seq` is 0 and `seed.link` is all zeros).
- **Freshness limit** (documented in the threat model): a device cannot detect that CloudKit withholds the
  newest batches or heads it has never witnessed, and a brand-new device cannot detect withholding of whole
  streams it has never witnessed. The header's seed commitment only guarantees that the genesis seed is
  complete.

### 6. Op batches and the op model

#### 6.1 Batch body

```json
{"frontier":{"<stream uuid>":17},"ops":[ … ],"prev":"<hex32>","seq":3,"stream":"<uuid>","v":1}
```

- One batch holds every op from **one** local vault transaction, in the order they were made. A user
  mutation whose batch body would exceed 512 KiB MUST be refused before it commits (the UI bounds photo size,
  and photos travel as assets, so this does not happen in practice). The initial seed is split into batches
  at entity boundaries, or, for a recipe whose history doesn't fit one batch, between revisions in causal order;
  a recipe `del` and the photo tombstones written with it are never split. Every seed batch is independently
  valid.
- `frontier` maps every **other** stream from which this device had applied at least one batch when the
  transaction committed to the highest applied `seq` of that stream. The own stream is implied by `seq`.
- **Causal closure.** A verified batch is applied only when its stream is applied through `seq − 1` and,
  for every frontier entry `(s, n)`, stream `s` is applied through `n`. Verified batches that are not yet
  closed wait in a durable pending set and are re-checked after every apply. A batch held by clock quarantine
  (§6.5) or a version pause (§8) blocks its successors and its dependents in the same way.
- Because batches are applied only when causally closed, a device's frontier always includes the frontiers
  of everything it has applied. Op **A** happened-before op **B** if they are in the same stream and A's
  `(seq, index)` is lower, or A is in another stream and `B.batch.frontier[A.stream] ≥ A.seq`. Otherwise A and
  B are concurrent.

#### 6.2 Ops

Common fields of every op:

| Key | Value |
| --- | --- |
| `id` | UUIDv7 op ID, unique across the library |
| `hlc` | HLC of the write (§6.5) |
| `entity` | entity kind (§6.3) |
| `eid` | entity UUID |
| `scope` | `"household"` or `"personal"` (fixed per entity kind) |
| `owner` | owner user UUID, present only when `scope` is `"personal"` |
| `schema` | entity schema version, `1` in v1 |
| `op` | `"put"`, `"rev"`, or `"del"` |

- **`put`** adds `"set":{field: value}` and optionally `"unset":[field, …]` (sorted, no duplicates, disjoint
  from `set`). Field values follow §2. `deleted` is a boolean field on every entity except recipes; the
  creating `put` sets it to `false`, and afterwards it is written only by an explicit delete (`true`) or an
  explicit restore (`false`), never by an ordinary edit.
- **`rev`** (recipe only) adds `"parents":[rev ids, sorted]` and `"text":"<Cooklang>"`. The revision ID is the
  op `id`. `text` is the recipe's exact bytes, which MUST be valid UTF-8 (importers flag anything else) and
  are carried as a JSON string; JCS escaping round-trips every byte, including `\r`, tabs, and a BOM.
- **`del`** (recipe only) adds `"covers":[rev ids, sorted]`: the heads the deleting device saw.
- **Edge validation.** Every ID in `parents` and `covers` MUST be a `rev` of the same recipe that happened
  before the op (in the batch's causal past, or earlier in the same batch); lists are sorted and contain no
  duplicates. A batch that violates this, or any other schema rule, is authenticated but invalid: it pauses
  its stream (§5.2).
- An asset reference is a field value object `{"cek":"<hex32>","hash":"<hex32>","id":"<uuid>","len":n}`:
  content key, BLAKE3 of the whole `A` record, a fresh UUIDv7 per uploaded asset (never reused), and
  plaintext length.

#### 6.3 Entities

Field types: `uuid` (§2), `text` (any string, stored exactly), `int` with the range shown, `bool`, `date`
(`YYYY-MM-DD`), `time` (UTC RFC 3339 with seconds and `Z`, no fraction: `2026-12-01T18:30:00Z`), `asset`
(§6.2). **Required** fields MUST appear in the entity's first `put`; optional fields may be absent or
`unset`. A receiver treats an op that omits a required field from the creating `put`, uses a wrong type, or
sets an unknown field as invalid (§5.2). The creating `put` is the first `put` for an `eid` in causal order;
concurrent creating puts of a derived-ID entity are merged field by field (§6.6).

| Entity (`entity`) | Scope | Identity (`eid`) | Required fields | Optional fields | Notes |
| --- | --- | --- | --- | --- | --- |
| `recipe` | household | UUIDv7, or derived `["recipe-source",namespace,key]` when created by import | `slug` (text) | — | Text via `rev`/`del` (§6.6); no `deleted` field. Slug collisions are resolved in the projection by appending `-2`, `-3` in `eid` order. Tags are a projection of the displayed revision, not an entity |
| `photo` | household | UUIDv7 | `recipe` (uuid), `asset`, `pos` (int 0–999), `deleted` | — | Replacing the image writes a new `asset` (§9) |
| `source` | household | derived `["source",namespace,key]` | `recipe` (uuid), `namespace` (text), `key` (text), `imported` (time), `deleted` | `label` (text: the source name the user entered for a capture) | Import dedup row; synced so re-import is idempotent on any device |
| `note` | personal | UUIDv7, or derived `["note-source",namespace,key,owner]` when created by import | `recipe` (uuid), `body` (text), `deleted` | — | — |
| `rating` | personal | derived `["rating",recipe,owner]` | `recipe` (uuid), `score` (int 1–5), `deleted` | — | One slot per recipe and user |
| `cook_log` | personal | UUIDv7 | `recipe` (uuid), `started` (time), `finished` (time), `deleted` | `steps_done`, `steps_total` (int 0–9999), `notes` (text) | — |
| `user` | household | UUIDv7 created with the library | `name` (text), `deleted` | — | One user in the alpha |
| `diet` | personal | derived `["diet",owner,kind,value]` | `kind` (`"allergen"` or `"pref"`), `value` (text), `deleted` | — | One row per user and value |
| `pantry_item` | household | derived `["pantry",normalized name]` | `name` (text), `present` (bool), `deleted` | `qty`, `unit`, `par` (text, as typed), `expiry` (date) | Two devices adding the same name converge on one entity |
| `grocery_list` | household | UUIDv7 | `name` (text), `deleted` | — | — |
| `grocery_item` | household | UUIDv7 | `list` (uuid), `name` (text), `checked` (bool), `deleted` | `qty`, `unit`, `aisle` (text), `recipe` (uuid) | Duplicates allowed |
| `meal_plan` | household | UUIDv7 | `name` (text), `deleted` | `start` (date) | — |
| `meal_entry` | household | UUIDv7 | `plan` (uuid), `date` (date), `meal` (text), `recipe` (uuid), `deleted` | — | Duplicates allowed |

- **Derived IDs**: `material = JCS(array of strings)`; `b = derive_key(CTX_EID, material)[0..16]`; then
  `b[6] = (b[6] & 0x0f) | 0x80` and `b[8] = (b[8] & 0x3f) | 0x80` (UUIDv8).
- **Normalized name**: remove leading and trailing characters with the Unicode `White_Space` property
  (U+0009–U+000D, U+0020, U+0085, U+00A0, U+1680, U+2000–U+200A, U+2028, U+2029, U+202F, U+205F, U+3000),
  then apply Unicode default full lowercase mapping (including the final-sigma rule). No other normalization
  (no NFC). Implementations built on different Unicode versions can disagree only for characters whose case
  mapping changed between versions; the result is two pantry entities instead of one, never data loss.
- **Import keys**: `namespace` is `paprika` (key = the Paprika UID as stored in the export, byte for byte),
  `url` (key = the URL after: lowercase scheme and host, remove a default port, remove the fragment; path and
  query unchanged), `cook` (key = lowercase hex BLAKE3 of the imported file bytes), or `capture` (key =
  lowercase hex BLAKE3 of the captured text as UTF-8).
- **References** between entities are by `eid`. A record that references an entity not yet present is
  stored and hidden by the projection until the referenced entity arrives; nothing is dropped.
- **Device-local, never synced**: import review drafts, cook sessions and timers, settings, sync state,
  pinned trust state, intents, and keys.

#### 6.4 Transactions

A local mutation, its op rows (in order), the outbox entry, and the batch's `frontier` (§6.1, as of that
commit) are written in **one** vault transaction. Sealing then assigns the next `seq`, builds the body,
computes the `link`, and seals the record (assets first, §9) in a later vault transaction, strictly in commit
order and before anything of that batch is uploaded; it is durable and never repeated with different bytes.
Sealing is separate because the library root is not always in memory when the owner edits (before the
Keychain item is read, while sync is paused, or before enrollment), and local edits are never refused for
that. Changes committed before the library existed are folded into the seed instead (§6.1). Applying a remote batch writes its op rows, the projection changes, the
conflict rows, the applied-op set, and the stream's verified/applied progress in **one** transaction.
Applying is idempotent by op `id`.

#### 6.5 Hybrid logical clock

Each device persists `(w, c)`. On a local write: `w' = max(w, now_ms)`; `c' = c + 1` if `w' = w` else `0`.
On applying a batch: for each op, `w' = max(w, now_ms, op.w)`; `c'` follows the standard HLC receive rule. If
`c` would exceed 65535, the device waits until `now_ms > w` before writing. An op whose `w` is more than 24
hours ahead of `now_ms` is **quarantined**: its batch is verified but not applied and does not advance the
clock; the app shows a clock warning and re-checks on each sync. A local clock set backwards never moves the
persisted `w` backwards.

#### 6.6 Merge rules

**HLC order.** Ops are ordered by `(w, c)`, and ops with equal `(w, c)` by op `id` compared as lowercase
hyphenated text; later in this order is "higher". Two devices can write equal `(w, c)` concurrently, so every
rule below that picks the highest HLC order uses this total order.

**Fields (every entity except recipe text).** For each `(eid, field)`, consider every write (a `set` or an
`unset` of that field). The **maximal** writes are those not happened-before another write to the same field.
The value is the maximal write with the highest HLC order; every other maximal write is a **conflict row**
`(eid, field, op id)`. Conflict rows are derived from retained ops, so every device computes the same set
regardless of arrival order. A concurrent edit hidden by `deleted: true` keeps its field value and its
conflict rows and becomes visible again if the entity is restored.

**Recipe text.** Revisions form a graph through `parents`. A revision is **covered** if some `del` names it
in `covers`, or names a revision it is an ancestor of. A **head** is a revision that no other revision names as
a parent. The recipe is **visible** if at least one head is not covered. If more than one uncovered head
exists, the recipe is **in conflict**; heads with byte-identical `text` count as one. The displayed text is
the uncovered head with the highest HLC order. A **resolution** is a `rev` whose `parents` are exactly the
heads its author saw and chose to supersede; a save based on a revision that is no longer a head simply adds
a head, so no edit is ever overwritten. **Restore** of a deleted recipe is a new `rev` whose `parents` are the
covered heads. A revision concurrent with a delete is not covered, so the recipe stays visible and is flagged
"edited after delete". Multiple deletes combine: a revision is covered if any delete covers it.

**Dependents of a recipe.** Notes, ratings, cook logs, photos, plan entries, and grocery items that reference
a recipe that is not visible are hidden by the projection, not deleted, so they reappear if the recipe is
restored or resurrected. Photos are the exception for storage: the device that deletes a recipe writes
`deleted: true` for every live photo of that recipe in the **same** batch. A device that later applies a live
photo whose recipe **is present and has every head covered by a delete** writes the same cleanup. A recipe
that has not arrived yet, or is hidden for any other reason, never triggers cleanup, so delivery order cannot
change durable data. Removing
the asset bytes follows §9.

**Fixtures.** The implementation of these rules (#195) MUST ship executable fixtures covering at least:
shuffled, duplicated, and retried delivery of the same batches; concurrent field writes; concurrent edit and
delete for both fields and recipes; a stale save; a resolution racing a third edit; two devices importing the
same Paprika recipe offline; two devices rating the same recipe offline; and a reference to an entity that
arrives later. Every fixture MUST produce identical projections and conflict rows on every delivery order.

### 7. Enrollment

#### 7.1 Pinned trust state

When a device joins or creates a library, the vault records: a hash of the CloudKit user record ID and the
container ID, `library_id`, `generation`, `genesis`, the BLAKE3 hash of the `h` record bytes last accepted,
and the header `state`. A header that is **missing**, has a different `library_id`, `generation`, or
`genesis`, or goes from `ready` back to `seeding`, pauses sync visibly; it is never a reason to create a
library. The only allowed header change is `seeding` → `ready`. Every sync job is bound to the account and
enrollment it started under, and is cancelled on account change, sign-out, or restore. Every upload session
re-fetches `h` and compares it with the pin before writing anything.

#### 7.2 Intents

Two vault-persisted intents make enrollment resumable after crashes and ambiguous CloudKit results:

- **Create intent**, written before the first cloud write of *Creating*: account hash, `library_id`, `root`
  (inside the encrypted vault), genesis `stream_id`, and the exact sealed `seeding` header bytes; before the
  conditional `ready` save, the exact sealed `ready` header bytes are added. On resume the device fetches `h`:
  if its bytes equal the `seeding` bytes, the create succeeded (publish the root to the Keychain if not done,
  then continue *Seeding*); if they equal the `ready` bytes, seeding completed (publish the root if not done,
  then *Active*); if `h` is absent, it retries the identical create; if `h` differs from both, it lost the
  race, zeroizes the intent, and goes to *Probing*.
- **Join intent**, written before replay starts: `library_id`, the pinned header hash, and the new
  `stream_id`. While a join intent exists, the populated-vault check is skipped for rows written by the
  replay itself, and the device resumes the same join instead of refusing itself.

- **Reset intent** (§3.3) behaves like a create intent that additionally authorizes deleting the zone and
  replacing the existing Keychain item once the new `h` is confirmed.

An intent is removed only when its state completes or the owner cancels.

#### 7.3 States

| State | Entered when | Behavior |
| --- | --- | --- |
| Off | Default; after the owner turns sync off | No network activity |
| Checking account | Owner opts in on **this** device | Requires an available CloudKit account; else *Unavailable* |
| Probing | Account available | Resume any intent (§7.2); otherwise fetch `h` and the Keychain item |
| Creating | No `h`, no Keychain item, no pinned state | Generate `library_id`, `root`, genesis stream; write the create intent; show and confirm the kit; create-only save of `h` with `state: "seeding"`; on "already exists" or an ambiguous result, reconcile against the intent (§7.2); only after the save is confirmed, write the root to the synchronizable Keychain item |
| Seeding | This device holds the create intent and `h` says `seeding` | Upload the seed batches; then conditionally replace `h` with `state: "ready"` and the seed commitment |
| Awaiting seed | Another device is `genesis` and `h` says `seeding` | Wait; join only after `ready`. If the seeding device is gone for good, the owner's only way forward is the new-library operation (§3.3) |
| Awaiting key | `h` exists, no usable key | Wait for iCloud Keychain or ask for the kit; never create |
| Joining | `h` is `ready` and opens with the key | If no join intent exists and the local vault has **any** authored entity, go to *Refused*; else write the join intent, start a new stream, replay all streams, verify the seed (§5.4), then *Active* |
| Refused | Populated device and existing library | Offer: export this vault, or discard it after a verified snapshot and join; never merge two populated libraries |
| Wrong key | `h` exists and does not open with the key or kit | Stop; never overwrite |
| Library missing | Pinned state or Keychain item exists but `h` does not (zone deleted or reset elsewhere) | Pause; the owner either turns sync off and rejoins a new library, or runs the new-library operation (§3.3) |
| Paused | Account changed, signed out, pinned header mismatch, rollback/fork/gap past threshold, or unsupported version | No uploads; local data kept; banner explains why |
| Active | Normal | Foreground and launch sync |

A Keychain item that arrives through iCloud Keychain never starts sync on its own. Nothing is uploaded and
`h` is never created before the owner opts in on that device. An interrupted seed or join resumes from its
intent, the outbox, and the per-stream progress; record names are deterministic, so retries do not duplicate
records.

#### 7.4 Restore

A vault restored from a snapshot (R-14) starts with sync **off**, no stream, and no pinned state. Turning
sync on goes through *Probing*: if the library still exists the device is populated, so it is *Refused*
unless the owner discards the restored vault; if the owner wants the restored content to win, that is the
new-library operation (§3.3).

### 8. Version safety (R-17)

A batch whose envelope `version` or `suite` is unknown, whose body `v` is newer, or which contains an
unknown `entity`, an unknown `op`, or a `schema` newer than the device supports (new fields arrive only
with a new `schema` number; unknown fields at a known `schema` are invalid, §6.3), is retained exactly as fetched, not
applied in part, and not acknowledged; the device stops publishing new batches, pauses sync, keeps local data
intact, and asks the owner to update fond. A header whose `min_reader` exceeds the device's version has the
same effect. Unsupported data is distinct from authentication failure.

### 9. Assets

- **Upload order**: the `A` record is created and confirmed **before** the batch that references it is
  committed, so a committed reference never points at an asset that was not uploaded.
- **Fresh identity**: every upload uses a new UUIDv7 `asset_id` and a new `cek`; replacing a photo, restoring
  one whose bytes were removed, or two devices replacing the same photo concurrently can never collide on a
  record name.
- **Receiving**: metadata and tombstones are applied without waiting for assets. A photo whose asset is not
  yet downloaded shows a placeholder; assets are downloaded into sealed-only staging, checked in §5.2 order,
  opened, and decoded in memory; plaintext never touches a temporary file (N-02).
- **Removing bytes**: an `A` record MAY be deleted only by a device that has committed the batch making it
  unreferenced, and only if no live value or conflict row (§6.6) still references it. That is: after a photo's
  `deleted: true` commits; or after a replacement `asset` commits and the overwritten value was observed
  (happened-before), not concurrent. Concurrent replacements keep both assets until the conflict row is
  resolved.
- **Restore**: restoring a photo whose `A` record was removed MUST write a **new** `asset` (re-uploaded from
  bytes the device still holds) in the same `put` as `deleted: false`; if no device holds the bytes, the
  restore is refused visibly. The vault keeps a deleted photo's bytes locally for 30 days ("Recently
  deleted"); they are excluded from snapshots and exports.
- **Missing live assets**: a live photo whose asset is absent after 24 hours is reported; the writer that
  still holds the bytes repairs it by uploading a new asset and a new reference. A deleted photo's missing
  asset is expected.
- Deleting an asset record removes the ciphertext from the active database, but retained ops still contain
  its `cek`, and CloudKit may keep backups. Deletion is not cryptographic erasure.

### 10. Threat model

| Adversary | Can | Cannot |
| --- | --- | --- |
| Apple / CloudKit operator, or anyone with CloudKit write access but not the root | See the metadata in §4; delete, withhold, replay, or reorder records; make sync unavailable | Read or forge any op, header, head, or asset; substitute one record for another (AAD binds name, kind, library; heads and chains bind history); make a device adopt older state it has already witnessed |
| Network attacker | Observe that the device talks to iCloud | Anything more (TLS plus the above) |
| **Apple Account takeover that can recover iCloud Keychain or enroll a trusted device (OD-3)** | **Obtain the root and decrypt the entire synced library, including history; write valid ops** | Unlock another device's local vault (device-local database key) |
| Holder of the recovery kit plus CloudKit access to the account | Same as the row above | — |
| Thief of a locked device | Nothing without the passcode (vault key is biometric/passcode gated) | — |
| Malware or a person using the unlocked device session | Read plaintext the app shows; once fond has read the root, read it from memory or the Keychain item (`AfterFirstUnlock`) | — (out of scope; ADR-024) |
| A compromised former device | Keep everything it already decrypted | Be revoked in v1; the response is a new library (§3.3) and removing it from the Apple Account |

fond's CloudKit encryption does not depend on iCloud Advanced Data Protection; iCloud Keychain is end-to-end
encrypted under standard data protection. ADP additionally protects other iCloud data and changes Apple's
account-recovery options, which narrows the OD-3 row; fond MUST be tested with ADP both on and off.

## Consequences

**Positive:**

- Every authored entity, including recipe text, photos, and deletes, crosses CloudKit only as authenticated
  ciphertext, with history protected against substitution, reordering, and witnessed rollback.
- Merge is deterministic and loses nothing: concurrent field writes become conflict rows; concurrent recipe
  edits become heads.
- Every encoding is byte-exact. The vectors, produced by two independent implementations, cover key and
  name derivation, padding, canonical JSON, chain links, derived IDs, every envelope kind including an
  encrypted delete, the composition of a seeded library (names re-derived from authenticated contents, the
  chain carried across batches, the stream head, the ready header's seed commitment, and the asset reached
  through the decrypted photo op), single-property negative cases for each step of §5.2 (including an unsupported version taking precedence over a bad asset hash), and the recovery
  kit. Merge behavior is covered by the executable fixtures required in §6.6 (#195), not by these vectors.

**Negative:**

- OD-3: Apple Account and iCloud Keychain compromise exposes the synced library.
- No rotation or revocation in v1; compromise response is a new library.
- Retaining every op and tombstone grows storage without bound; compaction needs a later ADR.
- CloudKit still sees counts, sizes within coarse buckets, timing, and deletions.

**Neutral:**

- Household sharing will need a separate household root and zone and a reviewed migration of
  household-scoped entities; the alpha root and its historical envelopes are never shared. `scope` and
  `owner` are already present in every op.
- The relay-agnostic envelope and op log can later run over a non-Apple transport (FONDENC2 path).

## Alternatives considered

- **One op per record.** Rejected: loses transaction atomicity unless a manifest is added, and multiplies
  records and per-op timing metadata.
- **Fresh random record names.** Rejected: retries would duplicate records and readers could not locate a
  stream's next batch without listing; keyed names give the same opacity.
- **Separate household and personal op keys now.** Rejected for v1: a mixed transaction would need splitting
  across envelopes without partial visibility; sharing will use a new root anyway.
- **In-place key rotation in the alpha.** Deferred (§3.3): it needs a committed boundary across CloudKit and
  the Keychain, and under OD-3 it does not stop a lost device that remains in the Apple Account.
- **Padmé padding for photos.** Deferred: coarse 64 KiB buckets are simpler, and photo sizes are not the main
  metadata risk for a personal library.
- **CBOR bodies.** Rejected for v1: JCS with a restricted value set is byte-exact, human-inspectable, and
  needs no new dependency.

## References

- [ADR-024](024-iphone-mac-first-product-direction.md), [release-alpha.md](../release-alpha.md)
- RFC 8785 (JSON Canonicalization Scheme), RFC 9562 (UUIDs), RFC 4648 (base32),
  [Crockford base32](https://www.crockford.com/base32.html)
- [Apple: iCloud data security overview](https://support.apple.com/en-us/102651)
- Review history: [FONDENC2 round 3](../reviews/a05-fondenc2-adversarial-review-round3.md) (lessons on
  canonical encodings)
