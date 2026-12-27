# Sync threat model (OD-3, ADR-025 §10)

**Describes protocol v1 as built.** [ADR-027](adr/027-shared-kafkade-vault-format.md) (2026-12-26) changes it when
fond adopts the shared kafkade sync (kafkade-core's Phase 3): by default the root key stays out of iCloud Keychain, so
taking over the Apple Account alone no longer reads synced data; a new device uses a 30-character recovery code or a
device QR code from a device already set up; and the key can change, which shuts a removed device out of new data.
This file and the app's statements change with that work.

What fond's iCloud sync protects, and what it can't. The app shows the same statements in **Settings ▸ iCloud Sync
▸ How Sync Protects Your Library** and summarizes them on the onboarding sync step (#186).

## The design in one paragraph

Before anything leaves a device, fond encrypts it (XChaCha20-Poly1305) under keys derived from one random 256-bit
library root key. The root key travels between the owner's devices only through **iCloud Keychain** (one
synchronizable item, readable after the device's first unlock) and, on paper, in the **recovery kit**. CloudKit
stores only ciphertext under opaque record names. Each device's library is encrypted on disk with a separate,
device-only database key behind Face ID, Touch ID, or the passcode; it is never derived from the root key and never
leaves the device.

## Who can do what

| Adversary | Can | Cannot |
| --- | --- | --- |
| Apple / CloudKit, or anyone with write access to the owner's CloudKit data but not the key | See that a fond library exists, record counts, coarse sizes, timing, and deletions; delete, withhold, replay, or reorder records; make sync unavailable | Read or forge recipes, photos, notes, or history; substitute one record for another; make a device accept older state it has already seen |
| A network attacker | See that the device talks to iCloud | Anything more |
| **Someone who takes over the owner's Apple Account and can recover its iCloud Keychain or add a trusted device (OD-3)** | **Get the root key, decrypt the whole synced library including its history, and write valid changes** | Unlock the library stored on any of the owner's devices (device-only database key) |
| Someone with the recovery kit and access to the owner's iCloud account | The same as the row above | — |
| A thief of a locked device | Nothing without the passcode | — |
| Malware or a person using the unlocked device | Read what fond shows, and the sync key from memory or the Keychain item once fond has read it | — (out of scope) |
| A device that was once part of the library | Keep what it already decrypted | Be revoked in v1: the response is a new library and removing the device from the Apple Account |

## What the owner should know

- Turning on sync trusts the Apple Account's iCloud Keychain with the library key. Protect the Apple Account with a
  strong password and two-factor authentication.
- Keep the recovery kit offline. fond shows it once, never puts it on the clipboard, and shows it again only after
  Face ID, Touch ID, or the device passcode.
- fond's encryption doesn't depend on Advanced Data Protection. Turning ADP on adds protection to the Apple
  Account's other iCloud data and narrows Apple's account-recovery options, which narrows the takeover row above.
- iCloud can withhold the newest changes it has never shown a device; fond detects missing history it already
  knew about and pauses instead of losing data.
- Deleting records from iCloud isn't cryptographic erasure: CloudKit may keep backups.

## Enrollment safeguards (R-18)

- Nothing is uploaded and no library is created until the owner turns sync on **on that device**, even if a key
  arrives through iCloud Keychain.
- A library is created only when iCloud has none and there's no key, after the owner saved the kit, with a
  create-only save that a second device can't duplicate.
- A missing key, a missing or replaced library, a different key, or a different iCloud account never creates or
  overwrites anything: the device waits, asks for the kit, or pauses.
- A typed kit is checked against the library before it is stored.
