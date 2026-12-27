# Alpha release scope — source of truth

**Status:** Approved 2026-12-01 (owner). Product direction: [ADR-024](adr/024-iphone-mac-first-product-direction.md).
Amended 2026-12-26 (owner) by [ADR-027](adr/027-shared-kafkade-vault-format.md): the sync key, recovery and backups follow the shared kafkade vault format (J11, R-14, R-18, N-02, N-12, OD-3).
GitHub milestone: *Alpha — fond iPhone + Mac (personal)*; tracking epic #202.

## Which document governs

| Question | Governing document |
| --- | --- |
| What is in or out of the alpha, and how readiness is judged | **This file** |
| Why consequential decisions were made | [ADRs](adr/); the alpha product direction is [ADR-024](adr/024-iphone-mac-first-product-direction.md) |
| Long-term product vision, domain research, and history | [ROADMAP.md](../ROADMAP.md) — where it disagrees with this file on scope, platform priority, or storage, **this file wins** |
| How the CLI works on its own file-based home | [The fond book](book/src/introduction.md) — describes the CLI developer tool, not the app |

Requirement IDs below are stable; issues and tests reference them.

## Target user and problem

- **User:** the owner first — a home cook with an iPhone and a Mac, years of recipes in Paprika,
  a CLI `~/fond` library, and subscription sites, and a strong preference for private, owned data.
- **Problem:** cooking happens in the kitchen, not at a terminal. Finding a recipe, planning the
  week, shopping, and running timers need to be native, quick, and identical on both devices —
  without trusting a cloud provider or running a server.
- **Core value:** one private, local-first app on both devices where every recipe, photo, note,
  pantry item, list, and plan is encrypted on the device and end-to-end encrypted in sync, and the
  whole library can always be exported losslessly as Cooklang.

## Essential journeys

| ID | Journey | Boundary |
| --- | --- | --- |
| J1 | First launch creates an encrypted vault and opens it with no account; relaunch and relock unlock with Face ID / Touch ID. | No Apple Account, server, or network required. |
| J2 | Bring an existing library in: a folder of `.cook` files and photos, such as the CLI `~/fond` home, through a guided import with a preview. | Folder never modified; re-importing adds nothing twice. |
| J3 | Browse, search, filter by tag, open a recipe with its photo, and scale it. | Existing search and scaling engines. |
| J4 | Create and edit a recipe, attach photos. | Lossless Cooklang; untouched recipes export byte-identical. |
| J5 | Cook: backward-scheduled timeline from a serve time, step-by-step cook mode, kitchen timers that keep running in the background. | One recipe at a time. |
| J6 | After cooking, log it, rate it, and add notes. | Per-user records (single user in the alpha). |
| J7 | Import from Paprika, a recipe URL, a `.cook` folder, or capture (paste or photo OCR), with a review step. | NYT Cooking and ATK by capture only. |
| J8 | Keep a pantry, plan the week, and build a pantry-aware grocery list to check off in the store. | Presence-first pantry; deduction only on confirmation. |
| J9 | Back up the vault to Files (encrypted), restore it, and export the library in open formats. | Offline; needs neither Apple Account nor network. |
| J10 | Opt in to sync: everything edited on the iPhone appears on the Mac and back, including offline edits on both. | Same Apple ID, CloudKit private database, ciphertext only. |
| J11 | Recover the synced library on a fresh device with the recovery code, or add a device by scanning a device QR code from one already set up; through iCloud Keychain only if the owner turned that on. | No server-side recovery. |

## Stages

| Stage | Exit criteria |
| --- | --- |
| **M1 — local dogfood** | Signed build on both devices; vault with biometric unlock (R-01); Cooklang folder import (R-02); browse/search/view/scale (R-03); edit and photos (R-04, R-05); cook mode and timers (R-06); notes, ratings, cook log (R-07); offline backup, restore, and export (R-14); relaunch offline. **Depends on kafkade-core:** the shared storage and keys (its [Phase 1](https://github.com/kafkade/kafkade-core/blob/main/docs/roadmap.md#phase-1-storage-and-keys)) for the vault, and the shared backup file ([Phase 2](https://github.com/kafkade/kafkade-core/blob/main/docs/roadmap.md#phase-2-backups-and-deletion)) for R-14 ([ADR-027](adr/027-shared-kafkade-vault-format.md)). |
| **Sync proof** (parallel with M1) | Protocol ADR and test vectors reviewed (N-12); one recipe plus one photo round-trips through CloudKit between two signed devices and recovers on a clean device, using synthetic data only. |
| **M1.5 — household** | Pantry (R-11), grocery lists (R-12), meal planning (R-13); Paprika, URL, and capture importers (R-08 – R-10). Each ships with local delete, backup, restore, and export coverage and with op-model fixtures for sync (see the entity matrix); live sync of these entities is proven in M2. **Depends on kafkade-core:** the same Phases 1 and 2 as M1. |
| **M2 — sync** | Seed then bidirectional encrypted foreground sync of every synced entity on fixtures and on the owner's devices (R-15 – R-17, N-01); recovery on a fresh device (R-18). **Depends on kafkade-core:** the shared sync ([Phase 3](https://github.com/kafkade/kafkade-core/blob/main/docs/roadmap.md#phase-3-sync)), which is proved first in fond. |
| **Gate** | The 14-day dogfood runs on the signed two-device TestFlight candidate (see "Release is ready when"). |

## Requirements

### Functional

| ID | Requirement | Acceptance criteria |
| --- | --- | --- |
| R-01 | Vault and unlock (J1) | A fresh install creates a SQLCipher vault keyed by a random device-local key in a non-synchronizable, biometric-access-controlled Keychain item, with no Apple Account or network. Launch and relock require Face ID / Touch ID (passcode fallback). Relock closes every database handle, cancels in-flight work, and clears keys. Cancel or failure leaves data inaccessible; there is never a plaintext fallback. |
| R-02 | Cooklang folder import (J2) | Pick a folder on Mac or iPhone (a fond home with `recipes/` and `photos/`, or any folder of `.cook` files, subfolders included) and import its recipes with their photos (`image:` paths and same-name images beside the recipe). A preview groups the files as new, same name as a recipe already in the library (off by default), already imported (including imported and since deleted), and can't import, with a reason for each; nothing is dropped silently. Each recipe and its photos are one vault change keyed by the file's bytes, so stopping, relocking, or a failure keeps what finished, and importing again adds only the rest; files changed after the preview are skipped. Reads never follow links out of the folder, never fetch remote images, and never modify the folder; the owner is told its plaintext files remain. **No legacy migration:** the owner decided the earlier app and CLI data need no migration (2026-12-05), so overlay data (notes, ratings, cook logs, pantry, plans) and legacy containers are out of scope. |
| R-03 | Browse, search, scale (J3) | List and detail views on iPhone and Mac; full-text search over title, ingredients, and tags; tag filter; recipe view with photo; linear and rule-based scaling (existing engines). Data survives relaunch. |
| R-04 | Create and edit (J4) | Create, edit, and delete recipes; an unedited recipe re-emits byte-identical (fixtures cover comments, unknown metadata, line endings, whitespace); structured edits touch only intended spans; slugs can be renamed without breaking references. |
| R-05 | Photos (J4) | Attach, replace, and remove photos stored as encrypted blobs in the vault, with a size bound; thumbnails are generated in memory or inside the vault; removing a photo removes it from sync and future backups. |
| R-06 | Cook mode (J5) | Timeline built and backward-scheduled from a serve time (untimed steps stay untimed); step-by-step cook mode; timers keep running in the background with local notifications; finishing offers to log the cook (R-07). Notifications never include recipe titles, step text, or ingredients (a generic "Timer done" plus a timer label the user typed). |
| R-07 | Notes, ratings, cook log (J6) | Add, edit, and delete notes; rate a recipe; log a cook with date and optional note; history is visible on the recipe; records are scoped by `user_id`. |
| R-08 | Paprika import (J7) | Pick a `.paprikarecipes` file; preview counts and warnings; commit through the review queue with photos; re-importing on any device creates no duplicates (synced Paprika UID) and never overwrites user edits. |
| R-09 | URL import (J7) | One user-initiated page; schema.org extraction through the review queue; no crawling; honest User-Agent; no browser credentials; no automatic image fetch from other hosts. A domain policy (publisher domains, aliases, asset hosts) denies NYT Cooking and ATK before the request, on every redirect, and on secondary requests; tests prove denied destinations receive zero requests and the user is routed to capture. |
| R-10 | Capture import (J7) | Paste text, or OCR a photo on device with Apple Vision, into `build_review_draft`; the draft is reviewed and edited before saving; no network; provenance records "captured" and the source name the user enters. |
| R-11 | Pantry (J8) | Presence-first items with optional quantity; recipe coverage percentage; consumption deduction only after explicit confirmation. |
| R-12 | Grocery lists (J8) | Build a list from recipes or the meal plan, pantry-aware and aisle-grouped; add, check, and remove items; checked state persists and syncs. |
| R-13 | Meal planning (J8) | Assign recipes to dates and meal slots; move and remove entries; feed the grocery list. |
| R-14 | Backup, restore, export (J9) | Encrypted backup file to Files, in the shared kafkade backup format ([ADR-027](adr/027-shared-kafkade-vault-format.md)), covering every entity marked "Backup: Yes" in the matrix (never keys, credentials, or sync-resume state), decryptable with a passphrase chosen at backup time; restore is offline, into a newly keyed staged vault, verified, then switched atomically, and is disconnected from sync by default. Open export writes, after an explicit plaintext warning, a `.cook` folder with each recipe's current text (byte-identical for untouched recipes) plus unresolved conflict heads as separate files, photos, a JSON overlay, and an ID manifest; older revisions are kept in backups only. Importing an open export into a clean vault reproduces recipe bytes, IDs, photo and overlay links, provenance, and conflict heads exactly. A `FONDBKP1` archive can be imported. |
| R-15 | CloudKit sync (J10) | Opt-in, offered in onboarding. Every entity marked "synced" in the matrix syncs incrementally during foreground and launch sync; offline edits on both devices converge regardless of delivery order, duplication, or retry; joining a second populated library is refused without data loss. |
| R-16 | Conflicts and deletion (J10) | Structured fields resolve by HLC last-writer-wins with the losing value recorded. Concurrent recipe-text edits keep every head; the conflict syncs and is shown for resolution; a resolution supersedes only the revisions it names. Deletes are tombstones retained for the alpha; edit-versus-delete and restore follow the protocol ADR; a deleted recipe's photos are removed from sync. Detected rollback or gaps pause sync visibly. |
| R-17 | Version safety | Ops carry a schema and envelope version; a device that receives ops it cannot apply pauses sync, keeps them pending, keeps local data intact, and asks the user to update. |
| R-18 | Sync recovery (J11) | Enrollment distinguishes a new remote library, an existing one with a verified key, an existing one awaiting the key (recovery code or device QR code), and an unavailable or changed iCloud account. A missing key never creates a new remote library, and nothing is uploaded and no remote library is created until the owner opts in on that device, even if a key arrives through iCloud Keychain. A remote library is created only after CloudKit confirms none exists, through an atomic create that a concurrent opt-in on another device cannot duplicate; the losing device follows the join path. Delayed Keychain or CloudKit availability and an account switch upload nothing from the old library. A fresh device recovers with the recovery code or a device QR code, or through iCloud Keychain if the owner turned it on; a wrong code is rejected; sign-out pauses sync without deleting or re-uploading local data. Drills cover the recovery code plus surviving cloud data, and an offline backup alone. |

### Non-functional

| ID | Constraint | Acceptance criteria |
| --- | --- | --- |
| N-01 | Zero-knowledge transport | CloudKit holds only generic record types, opaque record names (keyed-PRF names plus the fixed header name `h`, per the metadata exception in [ADR-025](adr/025-sync-protocol-v1.md) §4), versioned AEAD envelopes, and encrypted assets; recipe IDs, op kinds, HLCs, and device IDs are inside the ciphertext. Tests reject tampered envelopes and swapped records or assets, and find no plaintext markers in uploads, including deletes. What CloudKit can still observe (counts, timing, sizes) is documented. |
| N-02 | No plaintext at rest | No authored content is readable without the key from the vault file and its WAL/journal, temp files, export or upload staging, thumbnails, caches, logs, crash reports, app-switcher snapshots, or notifications; device backups (iCloud Backup, Finder, Time Machine) therefore hold only ciphertext, and because the database key is device-only a restored device recovers through sync (R-18) or a backup file (R-14). The only exemption is an open export written to a destination the owner confirms. Verified on the shipped build by scanning the app container for known plaintext markers ([plaintext-at-rest.md](plaintext-at-rest.md)); keyboard learning, which the system keeps outside the container, is out of scope. |
| N-03 | Local-first | Every journey except URL import and sync works in airplane mode and without an Apple Account. |
| N-04 | Lossless Cooklang | Import → vault → export is byte-identical for untouched recipes across a fixture corpus that includes the owner's library. |
| N-05 | Shared core | Cooklang, domain logic, import parsing, crypto, merge, and projections in Rust; Swift holds UI and platform glue. |
| N-06 | One app codebase | One multiplatform SwiftUI target; Xcode project generated from committed XcodeGen config. |
| N-07 | CI | Rust tests for active crates, app builds for iOS Simulator and macOS with the shipped SQLCipher linkage, and app-level tests on every PR that touches the app or its crates; the required context `CI` stays stable. |
| N-08 | FFI safety | No panics escape the FFI; keyed open and explicit close; one owner thread or actor per database handle; network work never holds the handle; cancellation on lock, restore, and migration is defined and tested. |
| N-09 | Responsiveness | Lists render and actions complete in < 100 ms with 3,000 recipes, 3,000 photos, and 20,000 activity records on the owner's devices. |
| N-10 | Accessibility baseline | VoiceOver labels on all controls, Dynamic Type, no meaning by color alone; cook mode usable at arm's length. |
| N-11 | Distribution readiness | Privacy manifest and required-reason API declarations, export-compliance answers, and the CloudKit production schema are in place before the distribution candidate. |
| N-12 | Crypto assurance | The sync protocol ADR ([ADR-025](adr/025-sync-protocol-v1.md); envelope, key domains, nonces, enrollment, epochs, checkpoint) and test vectors are reviewed by a second model and the owner before any real library is uploaded; only reviewed AEAD and KDF primitives are used. Since [ADR-027](adr/027-shared-kafkade-vault-format.md) (2026-12-26), the keys, sealed records, recovery and backup file follow the shared kafkade vault format, which gets an outside review in kafkade-core's Phase 4; the snapshot format ([snapshot-format-v1](snapshot-format-v1.md)) won't be signed off; and no real library is uploaded or backed up before kafkade-core's Phase 4 fixes the shared format. An external review is required before any public release. |
| N-13 | Network policy | No telemetry, analytics, or third-party SDKs; the only network calls are user-initiated URL import and opt-in sync; the domain policy applies to the CLI too. |

Platform floor: iOS 26 / macOS 26. Distribution: development and TestFlight internal builds for the owner.

### Entity coverage matrix

Every authored entity has a defined sync, delete, backup, and export behavior before the gate.
Ephemeral UI state is device-local and never synced.

| Entity | Stage | Synced | Delete | Backup | Open export |
| --- | --- | --- | --- | --- | --- |
| Recipe (Cooklang bytes, revisions, conflict heads) | M1 | Yes | Tombstone | Yes | `.cook` + manifest |
| Photo | M1 | Yes (encrypted asset) | Tombstone, asset removed | Yes | Image files |
| Tag | M1 | Yes (from recipe metadata) | With recipe | Yes | In `.cook` |
| Note, rating, cook log | M1 | Yes | Tombstone | Yes | JSON overlay |
| Import provenance and source IDs | M1 | Yes | With recipe | Yes | Manifest |
| User profile (single), dietary profile (carried over, no UI) | M1 | Yes | — | Yes | JSON overlay |
| Pantry item | M1.5 | Yes | Tombstone | Yes | JSON overlay |
| Grocery list and items (incl. checked state) | M1.5 | Yes | Tombstone | Yes | JSON overlay |
| Meal plan and entries | M1.5 | Yes | Tombstone | Yes | JSON overlay |
| Import review drafts | M1.5 | No (device-local) | Discard | No | No |
| Active cook session and timers | M1 | No (device-local) | — | No | No |
| Device settings, sync checkpoint, keys | M1 | No | — | No (keys never) | No |

## Explicitly not in the alpha

- Public CLI releases, the web UI (`fond serve`), voice cook mode, community sharing, the
  self-hosted sync server (FONDENC2, `fond-server`), the hosted service.
- watchOS app and complication, widgets, Siri / App Intents, share extension, iPad-specific layouts
  beyond what the shared target provides.
- Family sharing across Apple IDs (the schema is ready; sharing is post-alpha).
- Multi-recipe coordination, substitution suggestions, "what can I cook" suggestions, scoreboard,
  and nutrition in the app (core code stays; no app UI).
- Fetching anything from NYT Cooking or ATK; bulk or scheduled scraping of any site.
- Silent push or background-refresh sync, merging two populated libraries, tombstone compaction,
  preserving unknown fields across schema versions (R-17 suspends instead).
- Languages other than English.
- Public App Store release and external security review (both required before a public release,
  not for this personal alpha).

## Release is ready when

1. R-01 – R-18 and N-01 – N-13 pass their acceptance criteria.
2. The owner has used the signed TestFlight candidate daily on both devices for 14 consecutive days with no data loss; a data-integrity fix restarts the clock.
3. A clean-device recovery (J11) and an offline backup restore (J9) have each succeeded at least once, before the 14 days start.
4. An open export of the owner's library imports into a clean vault with no differences (R-14).
5. No open `security` issue and no open bug that loses data in the milestone.

## Existing out-of-scope code (containment)

Out-of-scope code stays in the repository **dormant**: excluded from default builds, release
artifacts, and gating CI; labeled; removed later if unused. The CLI is the exception: it keeps
building as an unreleased **developer tool**.

| Area | Containment |
| --- | --- |
| `fond` CLI (incl. TUI, `fond serve`, voice cook, `fond share`) | **Developer tool** (OD-1): `publish = false`; no release artifacts; built and tested in a non-gating CI job (it compiles `fond-web` and `fond-voice` transitively without bringing them back into scope). Works only on its own file-based home; it cannot open the app's vault. |
| `fond-web`, `fond-voice` | `publish = false`; a `DORMANT.md` note per crate; out of gating CI (only through the CLI job). |
| `FondWatch`, `FondWatchWidget`, `apple/Shared` relay, `PhoneSessionRelay` | Removed from the generated project **and** from the app's startup binding; marked dormant. |
| Plaintext folder mode in the app (synced folder, sample library seeding) | Removed from the app in #180: the library is read only from the vault, and an empty vault offers sample recipes. Existing folders and the CLI home's recipes come in through the Cooklang folder import (R-02, #179). |
| `release.yml` (CLI binaries, crates.io publishing) | Moved to `.github/dormant-workflows/` (#174), so no tag or dispatch can run it; publishing of library crates is suspended with it; the unused `CARGO_REGISTRY_TOKEN` secret is removed in coordination with IaC. |
| Active crates (`fond-core`, `fond-domain`, `fond-store`, `fond-import`, `fond-scrape`, `fond-timeline`, `fond-ffi`, and any new sync crate) | Gated explicitly in CI as the active package set (not `--workspace`). |
| Required status checks | The required context **`CI`** stays stable; child jobs (including the Apple build, once stable) aggregate into it. Changing a required context must be coordinated with `kafkade/github-infra` (`repos/fond/main.tf`, `required_status_checks`) or PRs block. |
| Zero-Knowledge Sync issues (#120 – #139) | Labeled `dormant` and moved to *Post-alpha — self-hosted zero-knowledge sync (dormant)*; still valid for a future non-Apple path. #124 (durable recipe IDs) is re-scoped into the alpha (D-05). |

## Dependencies, assumptions, risks

- **Dependencies:** Apple Developer Program membership (signing, CloudKit, iCloud Keychain sync);
  bundle ID `com.kafkade.fond` and container `iCloud.com.kafkade.fond` registered; one App Store
  Connect record with iOS and macOS platforms.
- **Assumptions:** one user, one Apple ID, two devices; up to ~3,000 recipes.
- **Risks:**
  - App Store name "fond" may be taken; not confirmed until reserved.
  - SQLCipher with UniFFI on iOS and macOS needs a CommonCrypto build that does not link the system
    `libsqlite3` (kafkade/toku validated this approach; fond must re-prove it in its own spike).
  - Photo blobs in SQLCipher may cost memory or latency; measure before considering encrypted
    files outside the vault.
  - Apple Account and iCloud Keychain compromise exposes the synced library if the owner turns on iCloud Keychain for the sync key ([ADR-027](adr/027-shared-kafkade-vault-format.md)).
  - CloudKit is eventually consistent with quotas; ops are idempotent by ID.
  - Recipe-text conflicts need a usable compare-and-resolve UI or they become noise.
  - Folder import reads untrusted plaintext folders; it pins the folder and never follows links out of it. Retrying never adds a missing photo to an already-imported recipe, and two devices importing the same folder before sync converge on one recipe but keep both photo sets.
  - Captured subscription content is the owner's personal copy; fond does not clear its legal use.

## Resolved decisions

- **OD-1 (2026-12-01): the CLI is an unreleased developer tool**, as in kafkade/toku. It keeps
  building in a non-gating CI job on its own file-based home and is never pointed at the app's vault.
- **OD-2 (2026-12-01): one bundle ID, `com.kafkade.fond`, for iPhone and Mac**, with one App Store
  Connect record. Per-platform differences live in build settings and code; if one target fails
  distribution validation, separate targets share sources and keep the same ID.
- **OD-3 (2026-12-01): automatic enrollment through iCloud Keychain.** *Superseded 2026-12-26 by [ADR-027](adr/027-shared-kafkade-vault-format.md): the sync key stays out of
  iCloud Keychain unless the owner turns that on, and a new device uses the recovery code or a device QR code from a
  device already set up.* Chosen for parity with
  brega and toku and for a simpler alpha. The stronger alternative, approving each new device from
  an enrolled device or the recovery kit, was considered and deferred; it can be added later by
  wrapping the sync key.
- **OD-4 (2026-12-01): sync is opt-in**, offered prominently during onboarding.
- **OD-5 (2026-12-01): NYT Cooking and ATK are capture-only** (paste, on-device OCR, or a
  user-supplied export); fond never sends them a request.
- **OD-6 (2026-12-01): one Apple ID in the alpha**; family sharing follows on the same schema.
- **OD-7 (2026-12-01): M1 / M1.5 staging** keeps every selected feature in the alpha while proving
  sync early.
