# Native Apple apps (UniFFI + SwiftUI)

> **Re-baseline (2026-12-01):** this app is now fond's primary product — see
> [ADR-024](../docs/adr/024-iphone-mac-first-product-direction.md) and the alpha scope in
> [docs/release-alpha.md](../docs/release-alpha.md). Done: one multiplatform target with bundle ID
> `com.kafkade.fond` on iOS 26 / macOS 26, with app tests in CI (#173); onboarding, an encrypted
> vault, and Face ID / Touch ID unlock and relock (#178, see [Vault and unlock](#vault-and-unlock));
> browse, search, tags, the recipe view, and scaling on the vault (#180, see [Library](#library));
> Cooklang folder import (#179, see [Library](#library)); creating, editing, and deleting recipes and
> photos (#181, see [Editing](#editing)). Planned: opt-in end-to-end encrypted CloudKit sync. The watchOS companion and widget are
> dormant (#174). This README describes the app as it is today.

This directory holds fond's Apple-platform front-ends. They are **skins over the
Rust core** — all recipe logic (parsing, search, scaling, cooking timelines)
lives in `fond-core`/`fond-domain`/`fond-store`/`fond-timeline` and is exposed
to Swift through the [`fond-ffi`](../crates/fond-ffi) crate via
[UniFFI](https://mozilla.github.io/uniffi-rs/). See
[ADR-011](../docs/adr/011-native-apple-bridge.md) for the design.

Scope today: browse, search, tag filter, the recipe view, scaling, cook mode, and creating, editing,
and deleting recipes and photos, all on the encrypted vault, with an adaptive layout (three columns on
Mac and iPad, the recipe list first on iPhone). The watchOS companion is dormant (see below).

## Vault and unlock

The whole app sits behind an encrypted vault (R-01). Nothing opens until it is unlocked, and
relocking closes everything.

- **First launch** shows onboarding. "Create My Library" generates a random 32-byte key, stores it
  in the Keychain, and creates `Application Support/Vault/vault.db` (SQLCipher) with it. No Apple
  Account or network is involved. The next screen asks about iCloud sync. The choice is recorded
  on this device only, in the vault, and sync starts only after a later update adds it (#186).
- **The key** is a Keychain item that is not synchronizable, `WhenUnlockedThisDeviceOnly`, and
  protected by `.userPresence` (Face ID / Touch ID with passcode fallback), in the data-protection
  keychain on macOS too. Each vault has its own item, named by the random, non-secret
  `Vault/key-id` file, so creating a new vault never touches an older vault's key. Rust zeroizes
  its copy after opening and Swift wipes its buffer.
- **Unlock** asks for Face ID / Touch ID at launch and when the app returns from the background.
  A cancelled or failed prompt leaves the app locked; there is no plaintext fallback.
- **Relock**: on iPhone, whenever the app goes to the background; on Mac, when the screen locks,
  the display or the Mac sleeps, or the user switches away; anywhere with **Lock fond** (⌘L) or
  Settings. Relock ends the library session, closes the vault (cancelling its work), and drops
  every loaded recipe and image. Kitchen timers keep running, and the lock screen lists them with
  no recipe text (the label you typed, or "Timer 2"). A cook in progress comes straight back after
  Face ID. On iPhone and iPad a privacy cover hides each window whenever it isn't active, so the
  app switcher never shows a recipe.
- **A vault this device can't open** (its key is missing, for example after restoring a device
  from a backup, since the key is device-only, or the key doesn't match) is never overwritten. The
  app explains this and offers **Set Aside and Start a New Library**, which moves the vault into
  `Vault/set-aside-<timestamp>/` and never deletes it or its key. Onboarding also offers **Restore
  from a Backup**, since a new device recovers a library from an encrypted backup (or sync).
- The app no longer opens the old plaintext library (the bundled sample folder or a chosen synced
  folder); the app forgets the old folder bookmark at launch. Recipes from a folder come in through
  **Import Cooklang Folder** (#179). The unencrypted copy an earlier build kept inside the app
  (`Application Support/fond/`) is offered once per launch for import, and **Settings ▸ Library ▸
  Delete Older Copy** removes it (`OlderCopy.swift`, #185).

**Development builds.** The key needs the Keychain group entitlement. Unsigned simulator builds
(`CODE_SIGNING_ALLOWED=NO`) and ad-hoc Mac builds don't carry it, so creating a library there fails
with a clear message (`-34018`) and nothing falls back. Run from Xcode with your team selected, and
on the Simulator enroll Face ID (Features ▸ Face ID ▸ Enrolled) or set a passcode. The app's unit
tests use an in-memory key store and never touch the Keychain. Checks on physical devices are
tracked in #218.

## watchOS companion (dormant)

The watchOS companion (`FondWatch`), its "Next up" widget (`FondWatchWidget`), and the phone ⇄ watch
relay (`Shared/`) are **dormant** for the alpha (ADR-024 D-01, #174): they are not in the generated
project, not embedded in the app, and not built in CI, and the app no longer binds the relay at
startup. The code stays in the repository as described in [`FondWatch/DORMANT.md`](FondWatch/DORMANT.md)
and [`Shared/DORMANT.md`](Shared/DORMANT.md); the design is in
[ADR-014](../docs/adr/014-watch-companion-relay.md).

## Library

`LibraryView` is a three-column `NavigationSplitView` at regular width (Mac, iPad): tags | recipes |
recipe. At compact width (iPhone) it is a tab bar: Recipes, Pantry, Groceries, and Search, each
keeping its place. Tags become a filter menu in the Recipes toolbar, and Settings sits in its More
menu. The recipe tabs are two-column splits. (A three-column split that starts on its content column
drops that column's title on iPhone.) `LibraryNavigation` holds where a window is and carries it
between tabs and columns when a large iPhone rotates. fond locks whenever it leaves the screen, so
the tab's name (nothing else) is kept in `SceneStorage` and comes back after unlocking. The app's `AccentColor` asset matches `FondTheme.olive`, so system accents (the Mac sidebar,
controls) match the in-app tint.

- **Recipes** list by display slug. Each row shows the cover photo (a stored thumbnail, made once
  in memory from the first live photo) or an olive monogram tile, the title, the time and source,
  and up to two tags. Search covers title, ingredients, steps, and tags, best match first, and
  narrows to the selected tag. Every keystroke supersedes the previous search.
- **The recipe** opens as a kitchen card (fiche): a photo band, the title and a meta line, the
  description clamped to two lines (More expands it), then the ingredients beside the method on
  wide screens and stacked on narrow ones or at accessibility text sizes. The servings stepper (or
  a ×½…×3 menu when servings aren't a number) scales in place; changed quantities show in olive
  and flash once (not with Reduce Motion). **Smart scaling** applies the rule-based engine; a
  rule-adjusted quantity carries an ember dot, a button that explains the rule. **Start Cooking**
  (⌘R) opens cook mode (see [Cook mode](#cook-mode)).
- **An empty library** offers **Import Cooklang Folder** and **Add Sample Recipes**, which
  imports the bundled `SampleData/recipes/*.cook` files byte for byte. Importing them again adds
  nothing; both actions also stay in the list's ••• menu.
- **Import Cooklang Folder** (••• menu, the empty library, Settings ▸ Library, and File ▸ Import
  Cooklang Folder… ⇧⌘I on Mac; `FolderImportModel`, `FolderImportView`) reads a picked folder: a fond
  home (`recipes/` plus `photos/`) or any folder of `.cook` files, subfolders included. Rust's
  `CookFolder` pins the folder and reaches everything below it with no-follow, non-blocking opens,
  so links never lead out of it; it never writes to it. A preview groups the files (New, Same Name,
  Already in Your Library, Can't Import) with reasons; same-name copies are off by default. Each
  recipe and its photos (`image:` paths and same-name images beside it, cover first; remote images
  are never fetched) are one vault change keyed by the file's bytes, so stopping or relocking keeps
  what finished and importing again adds only the rest. Photos over 10 MB are downsized in memory.
- Brand colours come from one token (`Theme.swift`): deep olive tint (light olive in dark) and
  the ember dot. #204 replaces the tint with an asset-catalog accent colour.
- All vault work runs off the main thread on the vault's owner thread; results from a session
  that a relock ended are dropped, and images are decoded and thumbnails encoded in memory only.

Selection-driven lists give Magic Keyboard arrow-key navigation and trackpad hover.

## Cook mode

**Start Cooking** (⌘R) begins a cook of one recipe at a time, scaled as its card is
(`CookSessionModel`, `CookModeView`). It covers the library on iPhone and iPad and opens its own
**Cooking** window on the Mac (Window ▸ Return to Cooking, ⇧⌘R). Rust plans it in one call
(`FondVault.cook_plan`): the timeline is scheduled on an absolute time axis, either **as soon as
possible** (starting now) or backward from a chosen serve time; steps without a known length stay
untimed and are never given a time; each step lists its own ingredients, scaled. Then one step at a
time: the step in large type, its ingredients, a button per timer it names (or an estimated one),
Back and Next (swipe, or ← → on Mac), and a timeline sidebar on wide screens. Finishing stops the
timers and offers **Log This Cook** (see [Notes, ratings, and cook log](#notes-ratings-and-cook-log)).

- **Timers** (`KitchenTimerModel`) count down from wall-clock deadlines, so they stay right after
  fond was suspended; free timers take up to 24 hours and an optional label. Each timer keeps one local
  notification in step (`TimerAlerts`): "Timer done" plus only the label you typed, never a recipe
  title, step, or ingredient (R-06). Notifications are Time Sensitive (the capability is added to
  the App ID with #218); when they're off or can't sound, fond rings itself while it's in front.
  Timers live in memory: if iOS ends fond, the notifications already scheduled still fire.
- **Relock** keeps the cook (recipe ID, revision, step, scale) and its timers but drops the plan;
  after Face ID the cook screen comes back at the same step. A recipe edited while cooking asks to
  start over; a deleted one offers to end.
- On iPhone the screen stays awake while cook mode is open. Leaving cook mode with timers running
  keeps them, and a **Return to Cooking** bar under the library shows the next one.
- To check on a signed device (#218): a timer rings in the background and in front, with Time
  Sensitive on and off in Settings ▸ Notifications.

## Notes, ratings, and cook log

Each recipe card has a five-star rating under its meta line (tap the current score to clear it) and, after the
method, **Notes** and **Cooked** (`JournalViews.swift`). Notes are many, newest first; **Log a Cook** records a date
and an optional note; finishing cook mode offers **Log This Cook**, filled in with when the cook started and
finished and how many steps it reached. Rows edit and delete from their context menu (and VoiceOver actions), with
a short Undo. Library rows show the rating and the last cook. Everything is the owner's (`user_id`), stored in the
vault as one change each with its outbox row (`FondVault.recipe_journal`, `add_note`, `set_rating`, `log_cook`, …);
a cook is logged under an ID chosen once, so saving it again never logs it twice.

## Backup and export

Settings ▸ **Backup and Export** (`BackupViews.swift`, R-14):

- **Back Up Library** encrypts the whole library, history included, with a passphrase (at least 12 characters,
  typed twice; fond can't recover it) into a `.fondbackup` file ([format](../docs/snapshot-format-v1.md)). Rust
  writes the ciphertext into the app's temporary folder; the system file mover saves it where the owner chooses, and
  the temporary copy is removed.
- **Restore from Backup** and **Import fond Export** build a new library in `Vault/staging-<time>/` with its own
  Keychain item (its `key-id` is written and synced before the item exists), restore or import into it, and show
  what it holds. Nothing changes until **Replace Library**. The switch then closes everything, waits for every
  handle to finish closing, and runs a crash-safe journal (`Vault/restore-switch.json`, `begin_vault_switch` in
  `fond-ffi`) that moves the current library and its key ID into `Vault/set-aside-<time>/` and the staged one into
  place. A crash at any point is finished at the next launch (`recover_vault_switch`) before anything opens; if it
  can't be finished safely, nothing is deleted and the app says so. A staging folder left without a journal is
  removed with its key at launch. A restored library starts with sync off and skips the sync choice. A restore needs
  free space of about 2.5 × the backup's size.
- **Export Library** warns that the export isn't encrypted, then writes `fond-export-<time>/` into the chosen folder
  ([format](../docs/export-format-v1.md)): each recipe's exact bytes, other unresolved versions as separate files,
  photos, `overlay.json`, and `manifest.json`.
- **Import Older Backup** reads a `fond backup` archive (`FONDBKP1`) made by the command-line tool, plain or
  passphrase-encrypted (up to 128 MiB), and adds its recipes and photos like a folder import: recipes already in the
  library are left as they are, and notes or ratings from the tool aren't imported. Archives sealed with the tool's
  keychain key can't be opened in the app.
- Relock never waits on this work: it cancels it, refuses new calls on every handle at once
  (`FondVault.invalidate`), and lets the handles finish closing in the background. A restore stopped by a relock
  removes its staging folder and key.

## iCloud sync enrollment

Turning on **Sync with iCloud** (onboarding or Settings ▸ iCloud Sync) starts enrollment (#186, ADR-025 §7). The
Rust engine (`fond-sync`, driven by `SyncController.swift` through `FondVault.sync_step`) decides every step and
commits it in the vault before asking the app for one action: check the iCloud account, read the library header `h`
and the sync key, show the recovery kit, create `h` (create-only), add the key to iCloud Keychain (add-only), or ask
for the kit. Replies are bound to the unlock, the engine's epoch, and the action, so a late result changes nothing.

- **Sync key** (`SyncKey.swift`): one synchronizable Keychain item (`com.kafkade.fond.sync-key`, `library`,
  `AfterFirstUnlock`, data-protection keychain) holding the 52-byte payload. It is separate from the device-only,
  Face ID–protected database key and never derives it.
- **Recovery kit**: shown once when this device creates the library (Print, no Copy), confirmed with **I Saved It**
  before anything reaches iCloud; **Show Recovery Kit…** shows it again after Face ID, Touch ID, or the passcode.
  **Enter Recovery Kit…** checks a typed kit against `h` before storing it.
- **States**: a new library uploads its seed, makes `h` ready, and becomes active; later changes upload on each
  sync session (#187). A device joining stops after the key is verified (replay is #195). Missing, changed, or foreign libraries pause and never
  create a new one; **Forget This Library** and **Stop Creating / Abandon Library Creation** are the explicit ways
  out.
- **CloudKit** sits behind `SyncCloud.swift`: account, `h` fetch/create, create-only `save` of opaque records,
  conditional `replace` (for `h` and stream heads), the zone's change feed (`fetchChanges`), and asset records by
  name (`fetchAssets`). Swift only ever handles a record's type, opaque name, and ciphertext. `CloudKitCloud.swift`
  is the real adapter: zone `fond` in the private database, record types `H`/`E`/`D`/`A`, one field `p`, the
  account checked at every operation, create-only saves that report an existing record instead of replacing it, and
  `CKAsset` upload files (ciphertext, prefix `fond-sync-asset-`, swept at launch). It is compiled and unit-tested in
  every build, but the app uses it only with `SWIFT_ACTIVE_COMPILATION_CONDITIONS` containing `FOND_CLOUDKIT`
  (#218, with the iCloud entitlement); otherwise `UnavailableCloud`, and turning sync on says it isn't available
  yet. Account changes come from a `SyncAccountEvents` source (`CKAccountChanged`; fakeable).
- **Sync runs** when the library unlocks and each time fond comes back to the front. A new device joins by
  downloading, checking, and applying the library (vault-format-v1 "Joining"). Settings shows the state, **Sync
  Now**, and **Resume** after signing back in; signing out pauses without deleting or uploading anything.
- **Tests** run devices over `MemoryCloud` (`SyncControllerTests.swift`), an in-memory zone with CloudKit's
  semantics: create-only saves, conditional replaces, a paged change feed with tokens, lag (eventual consistency),
  duplicate deliveries, expired tokens, failed fetches, and failed or over-quota saves.
- **How Sync Protects Your Library** (Settings and onboarding) states the threat model;
  [docs/sync-threat-model.md](../docs/sync-threat-model.md).

## No plaintext at rest

Nothing fond writes in its container holds readable authored content (N-02); the inventory, device backups,
and what's outside the container are in [docs/plaintext-at-rest.md](../docs/plaintext-at-rest.md).
`PlaintextAtRestTests` runs every journey with a unique marker and scans the container for it, on the
Simulator and on macOS. On a device or a signed Mac build, exercise the journeys with a marker of your own,
download the container (Xcode ▸ Devices and Simulators ▸ fond ▸ Download Container…, or
`~/Library/Containers/com.kafkade.fond` on a Mac), and run
`apple/scripts/scan-container.py <folder> --marker <marker>`. Window restoration is off on the Mac, so no
window title (a recipe's) is saved.

## Editing

New Recipe (+ in the recipe list, ⌘N on Mac, the empty library) and Edit (recipe toolbar, a row's context
menu) open `RecipeEditorView`, a sheet with a native form (Photos, Details, Tags, Method, a live Ingredients
preview) and a **Form | Cooklang** switch for the exact text. The Cooklang lives in Rust
(`cook_edit_fields`, `apply_cook_edits`): an edit rewrites only what changed, so other bytes, comments, unknown
metadata, and line endings stay exactly as they were. Values the form can't hold as one line (YAML block
values, flow lists, `>>` metadata) are read-only there and editable as Cooklang. Nothing is written until
Save, which stores the text and the staged photo changes as one vault change; Cancel (and every dismissal)
asks before discarding. A save over a version edited elsewhere keeps both versions, and **Compare Versions**
(also on the recipe card) shows them side by side, with changed lines marked, to keep one (or, with two
versions, both). Each window has its own editor and compare sheets; ⌘N acts on the focused window.

- **Photos** are managed in the editor's strip: add from Photos, Files, or the camera (iPhone), replace,
  remove, reorder (context menu or accessibility actions); the first is the cover. Images over 10 MB are
  downsized in memory; nothing touches a file.
- **Location.** A photo that says where it was taken (GPS, or IPTC/XMP place names) prompts once: Remove
  Location or Keep Location; the answer is saved and changeable in Settings ▸ Photos, which explains what the
  change means for photos already added. Removal is lossless when the format allows and verified; otherwise
  the pixels are re-encoded without metadata; if neither is clean, the photo isn't added. Photos that keep a
  location show a marker on the card and in the strip, with Remove Location.
- **Delete** (editor, row context menu or swipe, both confirmed by name) moves a recipe and its photos to
  **Recently Deleted** (sidebar on Mac and iPad, the tag menu on iPhone, Settings ▸ Library), where Restore
  brings it back with the photos still on the device (a recipe too large to restore with its photos at once
  can be restored in two steps). Removed photos' bytes are cleared at least 30 days after removal, once sync
  no longer needs them: nothing is cleared until sync has uploaded it (see vault-format-v1).

## Layout

```text
apple/
  build-xcframework.sh   Build Swift bindings + Fond.xcframework from fond-ffi
  scripts/               SQLCipher build env, linkage check, photo-blob probe
  FondKit/               Swift package wrapping the bindings + framework (+ tests)
  FondApp/               Multiplatform SwiftUI app (iOS + macOS) — project.yml,
                         entitlements, and Tests/FondTests (hosted app tests)
  FondWatch/             watchOS companion app — dormant, not in the project
  FondWatchWidget/       watchOS "Next up" widget — dormant, not in the project
  Shared/                Phone ⇄ watch relay payload and phone side — dormant
  SampleData/recipes/    Sample .cook files bundled into the app (Add Sample Recipes)
```

Generated artifacts (`FondKit/xcframework/`, `FondKit/Sources/FondKit/fond_ffi.swift`,
`FondApp/FondApp.xcodeproj`) are git-ignored — recreate them
with the steps below. The app's own entitlements
(`FondApp/Fond-iOS.entitlements`, `Fond-macOS.entitlements`,
`Fond-macOS-AdHoc.entitlements`) are committed.

## Prerequisites

- Rust toolchain (`rustup`)
- Xcode 26+ (`xcodebuild`, `lipo`, `nm`)
- [XcodeGen](https://github.com/yonaskolb/XcodeGen) (`brew install xcodegen`)

## Build & run

```bash
# 1. Build the Rust core into a Swift-ready xcframework + bindings.
#    (Adds the Apple Rust targets and builds release libs for each.)
./apple/build-xcframework.sh

# Optional: prove the package links SQLCipher on CommonCrypto.
(cd apple/FondKit && xcodebuild -scheme FondKit -destination 'platform=macOS' test)

# 2. Generate the Xcode project for the app.
cd apple/FondApp
xcodegen generate

# 3. Build / run.
open FondApp.xcodeproj          # then ⌘R, choosing the My Mac or a Simulator

# 4. Test (app tests + FondKit tests), as CI does. iOS runs unsigned; macOS is
#    ad-hoc signed with the sandbox-only entitlements.
xcodebuild -project FondApp.xcodeproj -scheme Fond \
  -destination 'platform=iOS Simulator,name=iPhone 17 Pro' test CODE_SIGNING_ALLOWED=NO
xcodebuild -project FondApp.xcodeproj -scheme Fond -destination 'platform=macOS' test \
  CODE_SIGN_IDENTITY=- CODE_SIGN_STYLE=Manual DEVELOPMENT_TEAM= \
  FOND_MACOS_ENTITLEMENTS=Fond-macOS-AdHoc.entitlements
```

**Target and signing.** One `Fond` target builds for iPhone and Mac: bundle ID
`com.kafkade.fond`, display name "fond", iOS 26 / macOS 26. The macOS build is
sandboxed with user-selected file access, and both platforms carry a Keychain
group (`$(AppIdentifierPrefix)com.kafkade.fond`) for the vault key. To run on a
device or a signed Mac build, pick your team in Xcode (no team ID is committed).
Without a team, build macOS with the ad-hoc override above. The iCloud container
and CloudKit entitlements arrive with #218.

### SQLCipher

`build-xcframework.sh` builds the Rust core with the `sqlcipher` feature: a bundled
SQLCipher whose crypto provider is Apple's **CommonCrypto**, so no OpenSSL is built
or linked and the app never uses the system `libsqlite3`. Consumers link the
`Security` and `CoreFoundation` frameworks (FondKit's `Package.swift` does).

- The script sources `scripts/sqlcipher-env.sh`. libsqlite3-sys links OpenSSL
  instead of CommonCrypto when `OPENSSL_DIR` is set, or both `OPENSSL_LIB_DIR` and
  `OPENSSL_INCLUDE_DIR` are (also in target-prefixed form), and changing those does
  not trigger a rebuild. `LIBSQLITE3_SYS_USE_PKG_CONFIG` would skip the bundled
  build and `LIBSQLITE3_FLAGS` changes compile flags. The file unsets all of them.
  Source it before any `--features sqlcipher` cargo command on a Mac, and run
  `cargo clean -p libsqlite3-sys` if a cached build picked up OpenSSL.
- Every slice is checked by `scripts/check-sqlcipher-linkage.sh` (SQLite and the
  CommonCrypto provider defined in the archive, no OpenSSL symbols).
- `FondKit`'s test and the app's `FondTests` call `storageEngine()` and expect
  provider `commoncrypto`. CI also checks that the app binaries define SQLite
  themselves and load no `libsqlite3`.
- The libraries target iOS 26 / macOS 26 like the app; override with
  `IOS_MIN` / `MACOS_MIN`.
- The app opens the encrypted vault (`FondVault.open`, #177; format in
  [docs/vault-format-v1.md](../docs/vault-format-v1.md)) on unlock (#178) and reads everything
  from it (#180). Results and measurements:
  [docs/spikes/005-sqlcipher-xcframework.md](../docs/spikes/005-sqlcipher-xcframework.md).

**Performance (N-09).** `LibraryPerformanceTests` seeds a keyed vault with 3,000 recipes and
3,000 photos through the FFI and checks that list, tag list, tag filter, search, recipe detail,
scaling with rules, and a cover decode each stay under 100 ms (warm median; cold timings are
printed). On an M4 Pro Mac "list all" measures about 36 ms and every other call under 20 ms.
Hosted CI runners vary a lot in speed (#245), so CI sets `TEST_RUNNER_FOND_PERF_NORMALIZE=1`:
the test times a Swift-only reference workload in the same run and scales the budget by how
much slower the runner is than the reference Mac (`referenceMacMs`, never below 100 ms).
Locally and on devices the budget stays exactly 100 ms; re-measure `referenceMacMs` from the
printed "reference workload" line when the reference Mac or Xcode changes. Measuring on the
owner's devices with the full fixture is #199 / #218.

**Design snapshots.** Development only; both are skipped unless asked for and never touch the
owner's vault or the Keychain. The capture library is the samples plus a description on Adobo
(`DesignFixture` in `Sources/DesignCapture.swift`, Debug builds only).

- iPhone and iPad: `DesignSnapshotTests` renders the library and recipe screens (light, dark,
  accessibility text size, scaled, a rule explanation), the folder import sheet (preview and
  result), the editor (form, Cooklang, photo strip), Recently Deleted, Compare Versions, cook mode
  (plan, step with timers, finish, the lock screen with timers), the meal plan (the week, the
  recipe picker, the week's grocery review, moving, and Add to Plan), and the empty library when
  `FOND_SNAPSHOT_DIR` is set, for example
  `TEST_RUNNER_FOND_SNAPSHOT_DIR=/tmp/fond-shots xcodebuild … test -only-testing:FondTests/DesignSnapshotTests`.
  With `TEST_RUNNER_FOND_SNAPSHOT_EXTERNAL=1` it instead keeps each window on screen and writes
  `<name>.ready`, so a host loop can grab real frames with `xcrun simctl io <udid> screenshot`.
- Mac: the `FondDesignCapture` scheme (not part of `Fond` or CI) runs `FondDesignUITests`, which
  launches the Debug app with `FOND_DESIGN_CAPTURE=<split|scaled|rule|empty|importPreview|importResult|editor|deleted|versions|pantry|coverage|groceries|plan>` (a throwaway vault in a
  temp folder) and grabs the real window, sidebar material, toolbar, and popovers included. Run it
  with `TEST_RUNNER_FOND_DESIGN_OUT=1` and optionally
  `TEST_RUNNER_FOND_DESIGN_PHOTOS="<slug>:<base64 JPEG>;…"`; PNGs land in the runner's sandbox temp
  folder, printed as `FOND DESIGN CAPTURES:`.

## How the bridge works

The app talks to `FondVault`, which opens `<dataDir>/vault.db` with the device key and runs every
call on its own owner thread (so calls are safe from any thread and are serialized there):

```swift
import FondKit

let vault   = try FondVault.open(dataDir: dir.path, key: key)    // key from the Keychain
let recipes = try vault.listRecipes(tag: nil)                     // [VaultRecipeSummaryDto]
let hits    = try vault.search(query: "chicken", tag: "dinner")
let detail  = try vault.getRecipeDetail(id: recipes[0].id)       // text, parsed recipe, photos
let scaled  = try vault.scaleRecipe(id: recipes[0].id, factor: .toServings(servings: 6), rules: true)
let plan    = try vault.scheduleTimeline(id: recipes[0].id, serveAt: "2026-01-31T18:30:00")
vault.close()                                                     // relock
```

`FondClient` is the older plaintext index over a folder of `.cook` files. The app no longer uses
it; it remains for the CLI-shaped data directory. The app reads folders for import with
`CookFolder` instead.

## Regenerating after Rust changes

Any change to the `fond-ffi` public surface (new methods or DTO fields) requires
re-running `./apple/build-xcframework.sh` to refresh the generated Swift before
the app will see it.
