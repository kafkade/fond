# Quickstart: validating the SQLite and SQLCipher upgrade

Run from the repository root on a Mac with Xcode 26. Expected results are the spec's success criteria.

## 1. Guard refactor (PR 1, on the current bindings)

```sh
cargo test -p fond-store vault::tests::the_rebuild_guard
cargo test -p fond-store vault::
source apple/scripts/sqlcipher-env.sh
cargo test -p fond-store -p fond-ffi --features sqlcipher
```

Expected: every guard case in [research.md](research.md) R5 passes; authored fingerprints are unchanged.

## 2. Upgrade (PR 2)

```sh
grep -A1 -E '^name = "(rusqlite|libsqlite3-sys|refinery-core|sqlcipher-src)"$' Cargo.lock
cargo fmt --all --check
cargo clippy -p fond-core -p fond-domain -p fond-import -p fond-scrape -p fond-store -p fond-sync -p fond-timeline -p fond-ffi -- -D warnings
cargo test  -p fond-core -p fond-domain -p fond-import -p fond-scrape -p fond-store -p fond-sync -p fond-timeline -p fond-ffi
source apple/scripts/sqlcipher-env.sh
cargo clippy -p fond-store -p fond-ffi --features sqlcipher --all-targets -- -D warnings
cargo test  -p fond-store -p fond-ffi --features sqlcipher
cargo test -p fond-store --test sync_v1_vectors
cargo audit
ARCHS=arm64 apple/build-xcframework.sh
```

Expected: `rusqlite 0.42.x`, `libsqlite3-sys 0.40.x`, `refinery-core 0.10.2+`, `sqlcipher-src 420.x`; all checks
pass; the engine tests report SQLite 3.54.x and SQLCipher 4.20.x on `commoncrypto`; `cargo audit` lists neither
RUSTSEC-2026-0459 nor RUSTSEC-2026-0502; the xcframework build prints
"SQLCipher on CommonCrypto, no OpenSSL" for ios, ios-sim, and macos.

## 3. App on the upgraded engine

```sh
cd apple/FondApp && xcodegen generate
xcodebuild -project FondApp.xcodeproj -scheme Fond -destination 'platform=macOS' test \
  CODE_SIGN_IDENTITY=- CODE_SIGN_STYLE=Manual DEVELOPMENT_TEAM= FOND_MACOS_ENTITLEMENTS=Fond-macOS-AdHoc.entitlements
xcodebuild -project FondApp.xcodeproj -scheme Fond \
  -destination 'platform=iOS Simulator,name=<a simulator no other project is using>' test CODE_SIGNING_ALLOWED=NO
```

Expected: all tests pass, including `AppStorageEngineTests`, `PlaintextAtRestTests`, and
`LibraryPerformanceTests` (warm medians under 100 ms and within 20% of the numbers recorded before the
upgrade on the same Mac).

## 4. Existing data (SC-004, FR-008)

1. With the current `main` build, create a vault with recipes, photos, notes, and pantry items, and write a
   snapshot.
2. With the upgraded build, open that vault with the same key and restore the snapshot into a fresh vault.
3. Expected: both open; every authored row matches (`vault::tests` fingerprint helpers); no migration beyond
   the existing ones runs.

## 5. Owner devices

Install the upgraded build on the iPhone and the Mac, unlock the existing library, browse, search, cook, and
back up. Expected: nothing visibly changes. Record the device engine report from Settings if exposed, or from
`AppStorageEngineTests` on a device run.
