# Native Apple apps (UniFFI + SwiftUI)

> **Re-baseline (2026-12-01):** this app is now fond's primary product — see
> [ADR-024](../docs/adr/024-iphone-mac-first-product-direction.md) and the alpha scope in
> [docs/release-alpha.md](../docs/release-alpha.md). Done: one multiplatform target with bundle ID
> `com.kafkade.fond` on iOS 26 / macOS 26, with app tests in CI (#173). Planned: an encrypted
> SQLCipher vault replacing the plaintext sample and synced-folder libraries (with a guided
> migration), opt-in end-to-end encrypted CloudKit sync, and the watchOS companion and widget
> becoming dormant. This README describes the app as it is today.

This directory holds fond's Apple-platform front-ends. They are **skins over the
Rust core** — all recipe logic (parsing, search, scaling, cooking timelines)
lives in `fond-core`/`fond-domain`/`fond-store`/`fond-timeline` and is exposed
to Swift through the [`fond-ffi`](../crates/fond-ffi) crate via
[UniFFI](https://mozilla.github.io/uniffi-rs/). See
[ADR-011](../docs/adr/011-native-apple-bridge.md) for the design.

Scope today: **read, cook mode, and editing** (browse, search, view, scale,
cooking timeline; plus create/edit/delete recipes and attach photos, written
back to the canonical `.cook` files with a lossless Cooklang round-trip) with an
**iPad-optimized adaptive layout** (three-column split view + side-by-side cook
mode with live kitchen timers) and a **watchOS companion** for active cook
timers, wrist alerts, and a "Next up" complication. The app can also point at a
**user-chosen synced folder** so its edits reach the CLI and other devices — see
[Using the app with a synced folder](#using-the-app-with-a-synced-folder).

## Using the app with a synced folder

By default the app runs from a self-contained **sample library**: it seeds the
bundled `SampleData/recipes/*.cook` into its private Application Support
directory and rebuilds the index there. Nothing leaves the app sandbox.

To share one collection with the CLI and a home-lab server (issue #104), open
**Settings ▸ Recipe Storage** (the gear in the sidebar; ⌘, on macOS) and choose
a folder your devices already sync — an iCloud Drive or Syncthing-managed
directory. The app treats that folder as your
**fond home** (ADR-002), exactly like the CLI:

```text
~/fond/               ← the folder you pick (synced)
  recipes/            ← .cook files (source of truth) — read + written here
  photos/             ← content-addressed images
  fond.db             ← derived SQLite index (rebuilt automatically)
```

- **Read + write-back.** Edits, new recipes, deletes, and attached photos land
  as `.cook`/image files in that folder using the same atomic
  write-temp-then-rename the CLI uses, so a sync daemon never sees a
  half-written file. Once your sync tool propagates them, `fond reindex` (or the
  app on another device) picks them up.
- **External changes.** The app watches the `recipes/` folder and reindexes when
  files arrive from sync, and again whenever you return to it — so a recipe you
  edited on your Mac appears on the phone without a manual refresh.
- **Don't sync `fond.db`.** The index is derived and disposable; the app rebuilds
  it from the `.cook` files. Add `fond.db` (and `fond.db-*`) to your sync tool's
  ignore list to avoid churning a binary file and creating sync conflicts.
- **iOS access is remembered.** The folder is stored as a security-scoped
  bookmark, so the choice survives relaunch; the app holds the security scope
  open for as long as it's bound to that folder.
- **To switch back**, choose **Use Sample Library** in Settings — your folder's
  files are left untouched.

### Limitations

- **Concurrent edits.** Editing the *same* recipe on two offline devices relies
  on your file-sync tool's conflict handling (Syncthing keeps
  `*.sync-conflict-*` copies; iCloud may prompt). The app guards a single device
  with an optimistic hash check and reports a conflict if a file changed on disk
  since you opened it, but cross-device merge is the file-sync + overlay-merge
  story (ADR-012 / ADR-015).
- **Overlay data** (notes, ratings, cook logs) is not yet written back from the
  app — that's a follow-up that builds on `fond overlay export/import`.
- On the **unsigned local PoC** build the sandbox/user-selected-files
  entitlements are inert; a signed build enforces them (macOS can otherwise reach
  `~/fond` directly).

## watchOS companion (active timers & alerts)

The Watch app is a thin **timer/alert/control surface** — it does *not* embed the
Rust core. The phone stays the single owner of `FondClient` and the timeline;
when you start cook mode there, the app lowers the backward-scheduled
`ScheduledTimelineDto` + its live timers into a plain `Codable`
`CookSessionPayload` (in [`Shared/`](Shared/)) and relays it to the Watch over
**WatchConnectivity** (`updateApplicationContext`). See
[ADR-014](../docs/adr/014-watch-companion-relay.md).

On the wrist you get:

- A live **active-timer list** with countdowns derived from relayed absolute
  deadlines (so both sides stay in sync even if ticks coalesce).
- **Local notifications + haptics** when a step timer fires — pre-scheduled per
  running timer so the alert lands even when the app is backgrounded.
- A **"Next up" complication / Smart Stack widget** (`FondWatchWidget`) showing
  the imminent step or running timer with an OS-driven live countdown.
- **Start / pause / +1 min / cancel / advance / end** controls that send messages
  back to the phone, which mutates the authoritative session and re-broadcasts.

The App Group (`group.com.kafkade.fond`) shares the latest snapshot from the
Watch app to its widget; on unsigned local PoC builds the group container isn't
provisioned, so the widget reads whatever the app last wrote within its own
sandbox — fully wired for a signed build.

## iPad / adaptive layout

`RootView` uses a three-column `NavigationSplitView` — sidebar
(collections/tags) → recipe list → recipe detail. It adapts automatically:

- **Regular width** (iPad landscape, macOS, wide Stage Manager): all three
  columns visible; cook mode splits into steps beside a live timers + plan panel.
- **Compact width** (iPhone, Slide Over, narrow multitasking): collapses to a
  navigation stack; cook mode falls back to a single scrolling column.

Cook mode timers are real countdowns (start/pause/resume/+1 min/cancel) with a
haptic + visual alert on completion. Selection-driven lists give Magic Keyboard
arrow-key navigation and trackpad hover; ⌘R starts cook mode from a recipe.

## Layout

```text
apple/
  build-xcframework.sh   Build Swift bindings + Fond.xcframework from fond-ffi
  scripts/               SQLCipher build env, linkage check, photo-blob probe
  FondKit/               Swift package wrapping the bindings + framework (+ tests)
  FondApp/               Multiplatform SwiftUI app (iOS + macOS) — project.yml,
                         entitlements, and Tests/FondTests (hosted app tests)
  FondWatch/             watchOS companion app (active timers & alerts)
  FondWatchWidget/       watchOS "Next up" complication / Smart Stack widget
  Shared/                Plain Codable relay payload shared by app + watch + widget
  SampleData/recipes/    Sample .cook files bundled into the app
```

Generated artifacts (`FondKit/xcframework/`, `FondKit/Sources/FondKit/fond_ffi.swift`,
`FondApp/FondApp.xcodeproj`, `SampleData/fond.db`, and the `FondWatch*/Info.plist`
and `*.entitlements` files XcodeGen generates from `project.yml`) are git-ignored —
recreate them with the steps below. The app's own entitlements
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

To run the **watchOS companion**, pick the `FondWatch` scheme with a paired
iPhone + Apple Watch simulator (the watch app is embedded in the iOS `Fond`
app for the iOS destination). Start cook mode on the phone and the same timers,
"Next up" step, and wrist controls appear on the Watch; a firing timer produces
a haptic alert. The `FondWatch`/`FondWatchWidget` targets don't link the
xcframework, but the shared project still resolves the `FondKit` package, so run
`build-xcframework.sh` first regardless.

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
- The app still opens its plaintext legacy index through `FondClient`; the encrypted
  vault (`FondClient.openEncrypted`, #175) is wired into the app with #177 and #178. Results and measurements:
  [docs/spikes/005-sqlcipher-xcframework.md](../docs/spikes/005-sqlcipher-xcframework.md).

On first launch the app copies the bundled `SampleData/recipes/*.cook` into its
Application Support directory and calls `FondClient.reindex()` to (re)build the
SQLite index — reinforcing that the database is a disposable, rebuildable
derivative of the `.cook` source files.

## How the bridge works

`FondClient` is the single entry point. It opens `<dataDir>/fond.db`, runs
migrations, and serves read + cook-mode queries:

```swift
import FondKit

let client = try FondClient(dataDir: dataDir.path)
_ = try client.reindex()                              // rebuild index from files
let recipes = try client.listRecipes(filter: nil)     // [RecipeSummaryDto]
let hits    = try client.search(query: "chicken", filter: nil)
let recipe  = try client.getRecipe(slug: "chicken-adobo")
let scaled  = try client.scaleRecipe(slug: "chicken-adobo",
                                     factor: .multiplier(value: 2))
let plan    = try client.scheduleTimeline(slug: "chicken-adobo",
                                          serveAt: "2026-01-31T18:30:00")
```

Because `rusqlite::Connection` is `!Send`, `FondClient` serializes access behind
a `Mutex` (the same trade-off as the web server) — fine for single-household,
low-concurrency use.

## Regenerating after Rust changes

Any change to the `fond-ffi` public surface (new methods or DTO fields) requires
re-running `./apple/build-xcframework.sh` to refresh the generated Swift before
the app will see it.
