# No plaintext at rest (N-02)

Status: verified on the iOS Simulator and macOS by an automated scan (#185). The scan of the signed, shipped build
on physical devices is part of the device checks in #218.

[N-02](release-alpha.md) requires that no authored content (recipe text, photos, notes, ratings, cook logs, kitchen
lists, provenance) can be read without the vault key from anything fond leaves on a device. The one exemption is
an open export written to a place the owner chose after a plaintext warning.

## Where fond writes, and what it holds

| Location (in the app's container) | What | At rest |
| --- | --- | --- |
| `Library/Application Support/Vault/vault.db`, `-wal`, `-shm` | The library | SQLCipher with a device-only key; the WAL is encrypted page by page; the shared-memory index holds no content. iOS: `NSFileProtectionComplete` on the folder. |
| `Vault/key-id` | Names the Keychain item | A random ID; not secret. |
| `Vault/staging-*`, `Vault/set-aside-*`, `Vault/restore-switch.json` | Restores in progress, replaced libraries, the switch journal | Encrypted vaults and file names only. Abandoned staging folders are removed at launch. |
| SQLite temporary tables and sorts | Query work | In memory (`temp_store = MEMORY`); never a file. |
| Thumbnails | Library rows | Stored inside the vault (`photo_thumbnails`); decoded images live only in memory. |
| `tmp/fond-backup-*/` | A backup before the owner saves it | Ciphertext only (`FONDSNP1`); moved out by the system file mover, and any left by a quit are removed at launch. |
| `Library/Preferences/com.kafkade.fond.plist` | Settings | The photo-location choice and window sizes; no content. |
| `Library/Saved Application State/` (Mac) | Window restoration | Not written: window restoration is turned off, because it can hold a window's title (a recipe's). Any left by an earlier build are removed at launch. |
| `Library/Application Support/fond/` | The unencrypted library an earlier fond kept | **Plaintext.** fond doesn't use it, and never removes it on its own: after unlock it asks once per launch to import it, and **Settings ▸ Library ▸ Delete Older Copy** removes it after saying how many of its recipes aren't in the library yet. |

Not written anywhere: logs (the app and Rust core log nothing about content, and a Rust panic's message is never
returned), image or URL caches, Spotlight or Handoff activities. A cook's timers live only in memory.

Reading never copies: a folder import, an older `fond backup` archive, and a restore read the owner's files in
place (archives are decoded in memory). Photos from the photo library, a file, or the camera arrive in memory.

## Outside the container

- **App switcher (iPhone, iPad).** Every window is covered while it isn't active, and fond relocks when it goes to
  the background, so the system's snapshot shows the cover or the lock screen, never a recipe.
- **Notifications.** A timer's notification says "Timer done" and, only if the owner typed one, its label. The lock
  screen lists timers the same way. No recipe text, title, or step.
- **Mac windows.** While unlocked, a window's title is the open recipe's (Window menu, Mission Control). It isn't
  saved (above), and relocking replaces every window's content with the lock screen.
- **Keyboard learning.** The system keyboard learns words typed into any app, fond's notes and editor included,
  into its own dictionary outside fond's container. This is outside N-02 by the owner's decision (2026-12-06); the
  Cooklang text editor already turns autocorrection off.
- **Open export.** Plaintext by design, written only after a warning into the folder the owner chose.

## Device backups

- iCloud Backup, Finder, and Time Machine copy the container, so they hold the vault as ciphertext. The vault key is
  a Keychain item that is `ThisDeviceOnly`, never synchronizable, and protected by Face ID / Touch ID (passcode
  fallback): it isn't in any backup and never leaves the device.
- `tmp/` and `Library/Caches/` aren't backed up; fond keeps nothing there but a backup's ciphertext for the moment
  before it's saved.
- A device restored from a backup, or a new device, has the vault but not its key. fond says so and never
  overwrites the vault. The owner sets it aside and starts again from an encrypted backup (**Restore from a
  Backup**, #184) or, once it ships, from sync (R-18).
- The older unencrypted copy, while it's on the device, is backed up as plaintext. Deleting it removes it from
  later backups.

## How it's checked

- `PlaintextAtRestTests` (app tests, iOS Simulator and macOS, in CI) runs the journeys on the real models with a
  unique marker in every piece of authored content: creating the library, a recipe with a photo (the marker inside
  the image), edits and a conflict, a rating, a note, a cook, browsing, search, thumbnails, cook mode with a typed
  timer label, delete and restore, a Cooklang folder import, importing and deleting the older copy, an open export
  (outside the container; the scan finds the marker there, proving it works), a backup, and a restore over the
  library. After relocking, it scans every file and name under the app's home folder (the container) for the
  marker as UTF-8 and UTF-16, and expects nothing.
- `apple/scripts/scan-container.py` runs the same scan on a container downloaded from a device or a Mac, for the
  signed build after exercising each journey by hand (#218).
