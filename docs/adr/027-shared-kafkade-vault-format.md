# ADR-027: Adopt the shared kafkade vault format

**Status**: Accepted (the maintainer approved it on 2026-12-26)
**Date**: 2026-12-26
**Decision**: fond adopts the shared [kafkade vault format](https://github.com/kafkade/kafkade-core/blob/main/docs/vault-format.md)
for its sync key, sealed sync records, photo chunks, recovery code, key changes and backup file. It replaces the parts
of [ADR-025](025-sync-protocol-v1.md) and [ADR-024](024-iphone-mac-first-product-direction.md) D-06 and D-12 listed
below. fond keeps its op model, merge rules, entities and screens. This ADR links to the format and doesn't copy it.
**Amends**: ADR-024 (D-06, D-12), ADR-025, ADR-023, ADR-019, ADR-020, and in [release-alpha.md](../release-alpha.md)
J11, R-14, R-18, N-02, N-12 and OD-3.

## Context

[kafkade-core](https://github.com/kafkade/kafkade-core) holds one privacy and vault design for every kafkade app. Its
[vault format](https://github.com/kafkade/kafkade-core/blob/main/docs/vault-format.md) was approved on 2026-12-25 as
the basis for work, at version 0 and for test data only. Its roadmap lists the
[accepted fond decisions it reopens](https://github.com/kafkade/kafkade-core/blob/main/docs/roadmap.md#accepted-decisions-this-reopens),
and each needs the maintainer's approval in fond. On 2026-12-25 fond
[paused](https://github.com/kafkade/kafkade-core/blob/main/docs/roadmap.md#paused) #240, the sign-off of its backup
format.

The maintainer approved these changes for fond on 2026-12-26, as part of closing kafkade-core's Phase 0.

Nothing in kafkade-core is built except `kafkade-store`'s migration runner, which fond has used since `v0.1.0`. fond's
own sync protocol v1 (`fond-sync`, [`test-vectors/sync-v1/`](../../test-vectors/sync-v1/)) and backup format
(`FONDSNP1`, [snapshot-format-v1](../snapshot-format-v1.md)) are built. This ADR doesn't change that code or those
vectors.

## Decision

### What changes

| Area | Before | After, in the shared format |
| --- | --- | --- |
| A second device joins | By itself, through the sync key in iCloud Keychain (OD-3; ADR-024 D-06; ADR-025 §3.2, §7.3) | The sync key stays on the device by default. A new device scans or types the recovery code, or scans a device QR code from a device already set up. iCloud Keychain is a choice the owner can turn on, after a warning. [D9, D10](https://github.com/kafkade/kafkade-core/blob/main/docs/vault-format.md#decisions); [Standard: the key item](https://github.com/kafkade/kafkade-core/blob/main/docs/vault-format.md#standard-the-key-item); [Device QR code](https://github.com/kafkade/kafkade-core/blob/main/docs/vault-format.md#device-qr-code) |
| Recovery | A 90-character recovery kit that holds the root key (ADR-025 §3.4) | A 30-character recovery code, 128 random bits, with a typo check. [D2](https://github.com/kafkade/kafkade-core/blob/main/docs/vault-format.md#why-a-short-recovery-code-is-enough-d2); [Recovery](https://github.com/kafkade/kafkade-core/blob/main/docs/vault-format.md#recovery) |
| Key changes | None in v1; the only answer to a lost key is a new library (ADR-025 §3.3) | The sync key can change without asking for the code, for example after removing a device. If the code may have been copied, fond makes a new code and a new key together. [Changing the key or the code](https://github.com/kafkade/kafkade-core/blob/main/docs/vault-format.md#changing-the-key-or-the-code-standard) |
| Hashing and key derivation | BLAKE3 (ADR-025 §1) | SHA-256, HMAC-SHA256 and HKDF-SHA256. [D6](https://github.com/kafkade/kafkade-core/blob/main/docs/vault-format.md#decisions); [Common rules](https://github.com/kafkade/kafkade-core/blob/main/docs/vault-format.md#common-rules) |
| Sealed record | `FSE1` with a cipher (suite) field and kinds 1 to 4 (ADR-025 §5.1) | One sealed record with no cipher field, tied to its app, library, name, kind, key version and generation, with new kinds: header, recovery, batch, stream head, file chunk, and the app's own. [Sealed record](https://github.com/kafkade/kafkade-core/blob/main/docs/vault-format.md#sealed-record) |
| Padding | 256-byte steps for records, 64 KiB for photos (ADR-025 §5.1) | Powers of two from 1 to 512 KiB |
| Photos | One asset record per photo, each with its own key (ADR-025 §9) | Chunks sealed like any other record, with no key of their own, checked against a file reference. [Files and snapshots](https://github.com/kafkade/kafkade-core/blob/main/docs/vault-format.md#files-and-snapshots-kind-5) |
| CloudKit layout and setup | Zone `fond`, a header that goes from `seeding` to `ready`, and fond's intents (ADR-025 §4, §7) | A zone per library, a pointer that names the current one, and the shared setup, join and recovery steps. [Where a library lives](https://github.com/kafkade/kafkade-core/blob/main/docs/vault-format.md#where-a-library-lives) |
| Backup file | `FONDSNP1`, with Argon2id at 64 MiB (ADR-024 D-12) | age with a passphrase (scrypt, 256 MiB), around a restricted tar archive with a manifest. [D4, D6](https://github.com/kafkade/kafkade-core/blob/main/docs/vault-format.md#decisions); [Backup file](https://github.com/kafkade/kafkade-core/blob/main/docs/vault-format.md#backup-file) |
| Local library | fond's own keyed open (`Vault::open_keyed`) | The shared safe opening and key check. [Local library](https://github.com/kafkade/kafkade-core/blob/main/docs/vault-format.md#local-library) |

### What fond keeps

From ADR-025, as kafkade-core
[lists for fond](https://github.com/kafkade/kafkade-core/blob/main/docs/vault-format.md#what-changes-in-each-app): the
way records are framed, and checking them in a fixed order that stops at the first failure; batches linked into
streams; stream heads; detecting rollback; and starting a new stream after joining, restoring or reinstalling.

fond's own policy stays in fond:

- The op model, entities, hybrid logical clock and merge rules (ADR-025 §6) are fond's app data inside each batch.
  A batch's `frontier` becomes the shared `needs` list.
- Sync is opt-in on each device. A key that arrives never starts sync, a missing key never creates a library, and
  two populated libraries are never merged.
- The database key is random, stays on the device and sits behind Face ID or Touch ID (ADR-024 D-06).
- Encryption at rest is always on, with no way to turn it off. The only unencrypted copy is an open export the owner
  chooses after a warning (N-02, R-14).
- A restored library starts disconnected from sync (ADR-024 D-12, ADR-025 §7.4).
- The open export ([export-format-v1](../export-format-v1.md)) stays fond's own format, with SHA-256 hashes (below).
- The CLI's file-based home (ADR-002, ADR-019) is unchanged. Its backup changes (below).

### #240

The current backup format, `FONDSNP1`, won't be signed off. The shared backup file replaces it. The rest of #240, the
open export format, isn't replaced.

### When

fond adopts the shared code in kafkade-core's phases, and nothing here works before then:

- [Phase 1](https://github.com/kafkade/kafkade-core/blob/main/docs/roadmap.md#phase-1-storage-and-keys), after the
  pilots: storage and keys.
- [Phase 2](https://github.com/kafkade/kafkade-core/blob/main/docs/roadmap.md#phase-2-backups-and-deletion): backups.
  The `FONDSNP1` code is removed then.
- [Phase 3](https://github.com/kafkade/kafkade-core/blob/main/docs/roadmap.md#phase-3-sync): sync, starting from fond's
  and proved first in fond, on two real devices.

Until then `fond-sync`, `FONDSNP1` and their vectors stay as they are, and may sit behind a temporary adapter that a
later phase removes. Only test data is used until
[Phase 4](https://github.com/kafkade/kafkade-core/blob/main/docs/roadmap.md#phase-4-fix-the-format-then-real-data)
fixes the format.

### Also decided on 2026-12-26

- **Derived entity IDs and the `cook` and `capture` import keys move from BLAKE3 to SHA-256**, the
  shared format's hash ([D6](https://github.com/kafkade/kafkade-core/blob/main/docs/vault-format.md#decisions)).
  Derived IDs keep their UUIDv8 shape and their id material (ADR-025 §6.3,
  [vault-format-v1](../vault-format-v1.md)); only the hash changes. They are still fond's app data, so the
  exact bytes and their test vectors are set in the fond spec that builds it.
- **fond offers the iCloud Keychain choice**, because the shared format includes it
  ([D9](https://github.com/kafkade/kafkade-core/blob/main/docs/vault-format.md#decisions),
  [Standard: the key item](https://github.com/kafkade/kafkade-core/blob/main/docs/vault-format.md#standard-the-key-item)):
  off by default, turned on only by the owner, after the warning the format requires. fond follows the
  shared format here as everywhere, and adds no option of its own. Only the wording is fond's.
- **fond standardizes on the shared format's choices everywhere else too.** Nothing in fond needs BLAKE3 for
  its own sake, so:
  - The open export's file hashes (`blake3` in [export-format-v1](../export-format-v1.md)) become SHA-256.
  - The CLI's backup stops writing `FONDBKP1` and writes the same shared backup file as the app
    ([backup file](https://github.com/kafkade/kafkade-core/blob/main/docs/vault-format.md#backup-file)),
    in kafkade-core's Phase 2, with the app.
  - The app's import of legacy `FONDBKP1` archives is dropped now, not kept for later. No real-world fond
    library or archive exists, so there is nothing to bring over. The code is removed in fond's own work; it
    isn't removed yet.

## Consequences

**Positive:**

- By default, someone who takes over the Apple Account can't read synced data without the recovery code or a device.
- Changing the key locks a removed device out of new data, by default.
- A backup opens with the standard `age` tool, without fond.
- fond gets each piece once, shared with the other kafkade apps.

**Negative:**

- Adding a device needs the recovery code or a device already set up.
- fond's built sync and backup code and their vectors will be replaced.
- Storage, backup and sync milestones in [release-alpha.md](../release-alpha.md) now wait on kafkade-core.
- Backups use scrypt instead of Argon2id. The gain is a public format, not stronger password protection.

**Neutral:**

- fond's merge rules and op model carry over as they are.
