# ADR-024: iPhone + Mac First Product Direction (Alpha Re-baseline)

**Status**: Accepted
**Date**: 2026-12-01
**Amended by**: [ADR-027](027-shared-kafkade-vault-format.md) (2026-12-26) — D-06 and D-12 follow the shared kafkade vault format; see [Addendum](#addendum-2026-12-26-shared-kafkade-vault-format).
**Amends**: ADR-002 (storage: the app's encrypted vault is authoritative), ADR-004 (CLI is no longer the
primary interface), ADR-005 (family sharing moves after the alpha), ADR-011 (one multiplatform target,
new bundle ID, OS floor), ADR-012 / ADR-015 (sync transport for the app), ADR-014 (Watch companion
dormant), ADR-019 (SQLCipher is mandatory in the app), ADR-020 / ADR-021 / ADR-022 (self-hosted
zero-knowledge sync and the hosted service are dormant), ADR-023 (vault snapshot backup for the app)

> Product-level decision record for the alpha re-baseline. Scope details and acceptance criteria live
> in [release-alpha.md](../release-alpha.md). Modeled on the sibling projects' re-baselines
> (kafkade/brega ADR-021, kafkade/toku ADR-017).

## Context

fond was planned as a CLI-first tool: plain-text `.cook` files on disk are the source of truth, a
per-device `fond.db` is a disposable index, and multi-device sync means replicating that folder with
Syncthing, iCloud Drive, or git (ADR-012), plus JSONL overlay sidecars (ADR-015). A self-hosted
zero-knowledge sync server (FONDENC2, ADR-020 – ADR-022) is specified but gated and unbuilt. The owner
now wants to cook from an iPhone and a Mac day to day, with **all** data, recipes and activity alike,
synced between devices and end-to-end encrypted.

An assessment of `apple/`, `fond-ffi`, and `fond-store` (2026-12-01) found:

- A multiplatform SwiftUI app (iOS 17 / macOS 14) over UniFFI exists, with a watchOS companion and
  widget. It covers browse, search, view, scale, cooking timeline and cook mode, timers, and
  create/edit/delete with photos, writing `.cook` files losslessly. Bundle ID is `dev.kafkade.fond`.
  The project has no iCloud, CloudKit, or Keychain entitlements, no Swift tests, and no Xcode CI job.
- The app stores plaintext `.cook` files and photos either in a seeded sandbox sample library or in a
  user-chosen synced folder (security-scoped bookmark). It does not write notes, ratings, cook logs,
  pantry, grocery, or meal-plan data, and has no import flow.
- The working library has no app-level encryption: ADR-019 rejected SQLCipher in favor of OS disk
  encryption and added FONDENC1 for exported overlay bundles (and encrypted `FONDBKP1` archives are
  optional). Folder sync through iCloud Drive is not end-to-end encrypted unless the user enables
  Advanced Data Protection, and the live overlay in `fond.db` is not automatically replicated or
  backed up; it travels only when exported as sidecars.
- `fond-ffi` opens or creates a database from a path and uses `expect` on mutex locks; there is no
  keyed open, relock, or cancellation story.
- `fond reindex` deletes and reinserts recipe rows; the database is authoritative for overlay data
  in practice, even though the docs call it disposable. `FONDBKP1` backups capture recipes, photos,
  and already-exported sidecars, not the live overlay, grocery state, provenance, or review drafts.
- Recipes have no durable ID independent of their slug (#124). Import provenance (Paprika UIDs,
  source URLs) is written into `.cook` metadata and checked locally, but there is no cross-device
  deduplication or convergence guarantee.
- NYT Cooking and America's Test Kitchen prohibit automated access
  ([due diligence](../due-diligence/nyt-atk-scraping-review.md)).

## Decision

| ID | Decision |
| --- | --- |
| D-01 | Primary platforms are **iPhone and macOS**. The CLI is kept as an **unreleased developer tool** (D-15). The web UI (`fond serve`), voice cook mode, the watchOS app and widget, community sharing, multi-recipe coordination, and the self-hosted sync server become **dormant**. |
| D-02 | **Rust stays the core.** The app stays SwiftUI over UniFFI (`fond-ffi`, ADR-011). Cooklang parsing and emission, domain rules, import parsing, crypto, merge, and projections stay in Rust; Swift holds UI and platform glue (Keychain, CloudKit, Vision OCR, camera, Files, notifications). |
| D-03 | **One multiplatform SwiftUI target** for iPhone and Mac with bundle ID **`com.kafkade.fond`** and iCloud container **`iCloud.com.kafkade.fond`**, generated from committed XcodeGen config. Platform floor **iOS 26 / macOS 26**. `dev.kafkade.fond` is legacy and is replaced. Personal distribution first (development and TestFlight internal builds); the owner joins the Apple Developer Program. |
| D-04 | **The app's encrypted vault is authoritative.** One SQLCipher database per device holds every authored entity. Each recipe's **exact Cooklang bytes** are its canonical content; structured recipe rows and FTS are **projections** rebuildable from vault content by an operation that never modifies authored rows. Photos are stored as bounded-size blobs inside the vault for the alpha. The ownership guarantee moves from "the files are the store" to **lossless open export**: a `.cook` folder, photos, a JSON overlay, and a manifest, byte-identical for untouched recipes. The CLI's file-based home (ADR-002) is unchanged. |
| D-05 | **Durable identity.** Every recipe has a UUIDv7 that is never injected into Cooklang text; slugs are display and export names; export writes a manifest mapping IDs to files, photos, and overlay links (re-scopes #124). Notes, ratings, cook logs, and plan entries reference recipe IDs. Namespaced source IDs (for example the Paprika UID or a normalized URL) are synced, so re-import on any device is idempotent, and two devices that import the same source offline converge without orphaning references or overwriting edits. |
| D-06 | *Amended 2026-12-26 by [ADR-027](027-shared-kafkade-vault-format.md); see [Addendum](#addendum-2026-12-26-shared-kafkade-vault-format). The database key is unchanged. The sync key stays out of iCloud Keychain unless the owner turns that on, new devices join with the recovery code or a device QR code, and the recovery kit becomes the shared 30-character recovery code.* **Two keys with separate lifecycles.** The **database key** is random, device-local, stored in a non-synchronizable Keychain item with biometric access control, and never derived from the sync key, so Face ID / Touch ID guards a real key boundary. The **library sync key** is random, generated on sync opt-in, stored **synchronizable in iCloud Keychain**, and backed up by a versioned **recovery kit** that is shown once and verified against the library before adoption. New devices enroll automatically through iCloud Keychain (owner decision OD-3): an attacker who controls the owner's Apple Account and can complete Keychain recovery or add a trusted device can decrypt the synced library. This is documented in the threat model. ADR-020's Password + Secret Key can wrap the sync key later. |
| D-07 | **Sync is opt-in** (protocol: [ADR-025](025-sync-protocol-v1.md)), offered prominently during onboarding; the app works fully without an Apple Account. Encrypted ops travel through the owner's **CloudKit private database** in a custom zone using generic record types and random record names. Each op is a versioned, authenticated **whole-op envelope** (reviewed AEAD; separate key domains for ops, assets, and identifiers; recipe IDs, op kinds, HLCs, and device IDs inside the ciphertext). Photos travel as encrypted assets bound to authenticated references. A protocol ADR with test vectors is written and reviewed before any real library is uploaded. Foreground and launch sync only. |
| D-08 | **Convergence and deletion are defined before the vault schema is frozen.** Apply is transactional, idempotent, and order-independent, with durable deferral of ops whose parent is missing. Structured entities resolve per field by HLC last-writer-wins, with losing values recorded. **Recipe text keeps every concurrent head verbatim**; the conflict state syncs and the owner resolves it; a resolution names the revisions it supersedes, so a stale save cannot silently erase one. Deletes are encrypted tombstones retained for the alpha (no compaction); edit-versus-delete, restore, dependent records, and asset cleanup are specified. Each device persists an authenticated sync checkpoint and fails visibly on detected rollback or gaps. |
| D-09 | **Single Apple ID in the alpha; family sharing later.** The schema keeps `user_id` and a scope (household or personal) on every entity, and key domains and record zones are laid out so household data can later move to a CloudKit share with its own key without re-encrypting personal data. |
| D-10 | **Imports go through the review queue** (ADR-010): Paprika file, URL (schema.org, one user-initiated page, no crawling), `.cook` folder with overlay sidecars, and **capture** (paste text, or on-device Vision OCR into the existing `build_review_draft`). **NYT Cooking and ATK are capture-only**: a pre-request domain policy covering publisher domains, aliases, and asset hosts is checked before the request, on every redirect, and on any secondary request; denied destinations receive zero requests. This applies to the CLI as well. It is a product restriction, not legal clearance for captured material. |
| D-11 | **Network policy.** Only user-initiated URL import and opt-in sync use the network. No telemetry, analytics, or third-party SDKs. Imports send no browser credentials and do not fetch images automatically from imported provenance. |
| D-12 | *Amended 2026-12-26 by [ADR-027](027-shared-kafkade-vault-format.md); see [Addendum](#addendum-2026-12-26-shared-kafkade-vault-format). The backup file is the shared kafkade backup file (age with a passphrase, scrypt at 256 MiB, around a restricted tar archive), not a fond format with Argon2id. The restore rules are unchanged.* **Backup and restore.** A new versioned, encrypted **vault snapshot** format covers every authored entity, asset, identity, and conflict revision, and is decryptable with a passphrase the owner chooses at backup time (Argon2id), independent of devices and iCloud. Restore runs offline into a newly keyed, staged vault, verifies counts, relationships, and bytes, then switches atomically; restored libraries are **disconnected from sync by default** so an old backup never replays stale ops or undoes cloud deletions. `FONDBKP1` becomes a legacy import format. |
| D-13 | *Superseded 2026-12-05 by the owner's decision; see [Addendum](#addendum-2026-12-05-no-legacy-migration).* **Migration is a first-class gate.** A guided one-time import brings in the owner's CLI home (`~/fond`: `.cook` files, photos, overlay sidecars, and the live `fond.db` overlay, reconciled) and the current app's sample or synced-folder library; because the bundle ID changes, a final legacy build exports its private library to Files before cutover. Legacy writers are quiesced or a consistent snapshot is used; the import is staged and verified before commit; the source is never modified; cancel and failure are distinct from a fresh install and never open an empty library silently. Plaintext folder write-back is removed from the app; the owner is told that old plaintext copies remain. |
| D-14 | **Staged delivery.** **M1** local dogfood (vault, migration, browse/search/view/scale, edit and photos, cook mode and timers, notes/ratings/cook log, backup and export) runs in parallel with a **sync proof** on synthetic data. **M1.5** adds pantry, grocery lists, meal planning, and the Paprika, URL, and capture importers. **M2** is sync and recovery. Every feature ships with sync, delete, backup, and restore coverage before the gate; nothing is cut from the alpha. |
| D-15 | Out-of-scope code stays **dormant**: out of default builds, release artifacts, and gating CI; labeled; revived or removed later. The CLI keeps building in a non-gating CI job, `publish = false`, no binaries, and it never opens the app's vault. The required status context `CI` stays stable; `release.yml` is disabled before any alpha tag, which also suspends crates.io publishing. |

## Consequences

**Positive:**

- The alpha targets the owner's real devices and kitchen loop.
- Every authored record, including recipe text and photos, is encrypted at rest and in transit, and
  no server has to be run.
- Durable IDs, synced source IDs, and defined conflict handling fix latent integrity gaps (#124,
  per-device dedup) that file sync could not.
- Cooklang stays the canonical recipe representation; open export keeps the user free to leave.

**Negative:**

- "Plain-text files on disk are the store" no longer holds inside the app; ownership now rests on
  export working. Lossless export becomes a release-gating test, not a property for free.
- Apple Account and iCloud Keychain security join the trust chain for synced data (not for local
  use). CloudKit adds Apple lock-in for the transport and is eventually consistent with quotas;
  CloudKit still observes record counts, timing, and ciphertext sizes.
- The CLI, web UI, voice mode, Watch app, sharing, and the self-hosted sync plan stop advancing.
  The CLI and the app no longer share a library.
- New crypto (envelope, key handling, snapshot format) needs its own review before a public release.

**Neutral:**

- Dormant code can be revived on the same core; FONDENC2 and `fond-server` remain a valid future
  non-Apple path and can reuse the op model.
- ADR-005's household model is preserved in the schema and becomes a post-alpha feature.

## Addendum (2026-12-05): no legacy migration

The owner decided that the earlier app library and the CLI home need no migration: the legacy app was
never used in a meaningful way. D-13 is superseded. In its place, #179 delivers a guided **Cooklang
folder import** (R-02 in [release-alpha.md](../release-alpha.md)): pick a folder (a fond home or any
folder of `.cook` files), preview it against the library, and import recipes with their photos, one
idempotent vault change per recipe. CLI overlay data and legacy containers are not imported. The
plaintext synced-folder mode is already gone from the app (#180), and the app clears its leftover
bookmark on launch.

## Addendum (2026-12-26): shared kafkade vault format

The maintainer approved [ADR-027](027-shared-kafkade-vault-format.md) on 2026-12-26. fond adopts the shared
[kafkade vault format](https://github.com/kafkade/kafkade-core/blob/main/docs/vault-format.md) for its keys, sync
records, recovery and backups, in kafkade-core's phases; none of that shared code is built yet.

- **D-06:** the database key stays as decided. The sync key stays on the device by default, so a new device no longer
  joins by itself: it scans or types the recovery code, or scans a device QR code from a device already set up. iCloud
  Keychain becomes a choice the owner can turn on (OD-3 is superseded). The 90-character recovery kit becomes a
  30-character recovery code.
- **D-12:** the backup is the shared kafkade backup file instead of `FONDSNP1`, which won't be signed off (#240). A
  restore still goes into a new, staged library, is checked, switches in one step, and starts disconnected from sync.
  Importing `FONDBKP1` is dropped (ADR-027): no real-world archives exist.
- The consequence that Apple Account and iCloud Keychain security join the trust chain now applies only if the owner
  turns on iCloud Keychain.
