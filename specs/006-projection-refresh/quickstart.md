# Quickstart: validating the projection refresh (006)

How to check the feature works, from the repository root. The contract is in
[contracts/vault-and-ffi.md](contracts/vault-and-ffi.md); the version key in [data-model.md](data-model.md).

## 1. Rust

```sh
cargo test -p fond-store vault::projection          # status, steps, version key, never backwards
cargo test -p fond-store --test projection_golden   # fails if output changes without a version raise
source apple/scripts/sqlcipher-env.sh
cargo test -p fond-ffi --features sqlcipher --test projection_refresh   # loop, relock mid-way, edits between steps
```

Expected: a vault seeded with stale projection rows (written as an older parser would, or with the key removed) is
refreshed to exactly what `rebuild_projections` produces; every authored and device-state table is fingerprinted
unchanged; a relock between steps leaves whole recipes and the refresh due.

To see the golden test catch a change: alter one projected field in `project_recipe` (for example, trim step text
differently) and rerun `--test projection_golden`; it fails and names `PROJECTION_VERSION`. Revert.

## 2. App

```sh
cd apple && ARCHS=arm64 ./build-xcframework.sh && cd FondApp && xcodegen generate
xcodebuild test -project FondApp.xcodeproj -scheme Fond -destination 'platform=macOS' \
  -only-testing:FondTests/ProjectionRefreshTests -only-testing:FondTests/LibraryPerformanceTests
```

Expected: after attach on a stale library, lists and search update without any action; the longest single step and
every list action during the refresh stay under 100 ms on the N-09 library; a relock mid-refresh leaves a usable
library, and the next attach completes the refresh.

## 3. Owner devices

1. Install a build, unlock, and confirm nothing visible happens (an already current library).
2. Install a build with `PROJECTION_VERSION` raised (a test build), unlock a 3,000-recipe library, and use search and
   the list at once: no delay you can feel; within seconds the results reflect the new reading.
3. Lock during that window, unlock again: the library is usable, and the refresh finishes.
