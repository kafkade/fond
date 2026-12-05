# Spike #171: UniFFI XCFramework with SQLCipher (CommonCrypto), plaintext guard, photo blobs

| Field  | Value                                                                                              |
| ------ | -------------------------------------------------------------------------------------------------- |
| Issue  | [#171](https://github.com/kafkade/fond/issues/171)                                                 |
| ADR    | [024 — iPhone + Mac first](../adr/024-iphone-mac-first-product-direction.md) (D-04, D-06)          |
| Crates | `fond-store`, `fond-ffi`                                                                           |
| Status | ✅ GO — SQLCipher on CommonCrypto works on iOS, the iOS Simulator, and macOS; photo blobs in the vault confirmed with a size bound |

## Objective

Prove, before the vault (#175, #177) depends on it, that:

1. `fond-ffi` builds as an XCFramework for iOS device, iOS Simulator, and macOS with SQLCipher using
   Apple's **CommonCrypto** provider. No OpenSSL is linked, and the app never uses the system `libsqlite3`.
2. A guard refuses to open a keyed database when a plaintext SQLite is linked instead.
3. Non-Apple CI keeps building.
4. Photos of 5–10 MB can live as blobs inside the SQLCipher vault (ADR-024 D-04) without unacceptable
   memory or latency.

Signed-device work (Keychain, CloudKit, measurements on physical devices) is in #218.

## Toolchain

| Where | Toolchain |
| --- | --- |
| Local runs (results below) | Xcode 27.2 (27B52), macOS 27.2.1, Apple M4 Pro, iOS 26.5 Simulator (iPhone 17 Pro), Rust 1.100.1 |
| CI (`SQLCipher (Apple, CommonCrypto)` job) | `macos-26` runner, which ships **Xcode 26.6** by default; the job fails unless `xcodebuild -version` reports Xcode 26 |

Xcode 26 is not installed locally, so every local result here comes from Xcode 27.2. The Xcode 26 proof is the CI
job, which runs the same tests, linkage checks, and FondKit tests.

Linked engine (from `probe_engine()` / FFI `storage_engine()`):

| Field | Value |
| --- | --- |
| SQLite | 3.50.4 |
| SQLCipher | 4.10.0 community |
| Provider | `commoncrypto` (version 62460.40.78) |

`libsqlite3-sys 0.37.0` (via `rusqlite 0.39`) compiles this SQLCipher from source bundled in the crate.

## What was built

- **`fond-store` feature `sqlcipher`** (`rusqlite/bundled-sqlcipher`), passed through by `fond-ffi`. It is off
  by default, so the CLI and the Linux/Windows matrix keep plain bundled SQLite.
- **`fond-store` keyed open** (compiled in both configurations; the feature only changes which library is linked):
  - `ensure_sqlcipher(conn)` — the guard: `PRAGMA cipher_version` must return a value. Plain SQLite returns no row.
  - `FondDb::open_keyed(path, &DbKey)` steps:
    1. refuse anything but a plain file path. SQLite is built with URI filenames on, so a `file:` path could
       carry its own `key` or `cache=shared`; `:memory:` is not a vault either;
    2. run the guard on a scratch in-memory connection, so plain SQLite never creates the file;
    3. open the file with a private cache;
    4. hand the key to `sqlite3_key_v2` in SQLCipher's raw-key form `x'<64 hex>'` (no PBKDF2), so the key never
       passes through the SQL parser, then confirm a codec is attached (`PRAGMA cipher_provider` answers only
       then);
    5. set `temp_store = MEMORY`;
    6. probe `sqlite_master` (fails on a wrong key or a plaintext file);
    7. only then turn on WAL and foreign keys and run migrations.

    The raw-key buffer is zeroized after the call (SQLCipher keeps its own copy in the codec context), and the
    key never appears in error text. `DbKey` zeroizes on drop and redacts `Debug`.
  - `probe_engine()` — reports the SQLite and SQLCipher versions and, on a scratch keyed in-memory connection,
    the provider. `PRAGMA cipher_provider` answers only when a codec is attached.
- **`fond-ffi` `storage_engine()`** — exposes `probe_engine()` to Swift.
- **`apple/build-xcframework.sh`**:
  - builds with `--features sqlcipher` and sources `apple/scripts/sqlcipher-env.sh`;
  - sets matching deployment targets (iOS 17 / macOS 14 for today's app; `IOS_MIN` / `MACOS_MIN` override);
  - fails if a platform slice or architecture is missing;
  - runs `apple/scripts/check-sqlcipher-linkage.sh` on every slice.
- **FondKit**:
  - links `Security` and `CoreFoundation`; a static-library consumer does not inherit Rust's
    `rustc-link-lib=framework=…`;
  - adds a `FondKitTests` target that calls `storageEngine()` through the package.

## Findings

### 1. An OpenSSL variable silently replaces CommonCrypto

`libsqlite3-sys 0.37` `build.rs` decides the provider when it compiles SQLCipher. It links OpenSSL when any of
these is set, even on Apple:

- `OPENSSL_DIR`;
- `OPENSSL_LIB_DIR` together with `OPENSSL_INCLUDE_DIR`;
- the `<TARGET>_`-prefixed forms of those variables.

Only when none is set (and host and target are both Apple) does it compile `-DSQLCIPHER_CRYPTO_CC` and link
`Security` + `CoreFoundation`. Changing the OpenSSL variables does not trigger a rebuild. Two other variables are
tracked for rebuilds but still matter: `LIBSQLITE3_SYS_USE_PKG_CONFIG` skips the bundled build entirely, and
`LIBSQLITE3_FLAGS` changes compile flags.

Negative test: building the macOS slice with `OPENSSL_DIR=/opt/homebrew/opt/openssl@3` and without the env
script produced an archive with 22 undefined `_EVP_*` references and no `_sqlcipher_cc_setup`. The linkage check
rejected it on all five criteria.

Mitigations:

- `sqlcipher-env.sh` unsets every one of these variables (sourced by the build script, the probe, and CI).
- The linkage check verifies every slice. It tolerates exactly one class of `nm` diagnostic, on Rust
  codegen-unit members (`*.rcgu.o`): empty units, and embedded LLVM bitcode newer than Xcode's reader. Any other
  `nm` error, or an archive with no architectures, fails it.
- Tests assert `cipher_provider == "commoncrypto"` at runtime.

### 2. Rust and the C compiler must agree on the deployment target

With no deployment target exported, `rustc` linked the iOS `cdylib` for iOS 10.0 while `cc` compiled SQLCipher
for the SDK version (27.2). SQLCipher's `sqlcipher_log` needs `___chkstk_darwin`, so the link failed. Exporting
`IPHONEOS_DEPLOYMENT_TARGET` / `MACOSX_DEPLOYMENT_TARGET` fixes it; #173 raises both to 26.0 together with the app.

### 3. The app-side linkage is clean

For the FondKit test binaries on macOS and the iOS 26.5 Simulator:

- `otool -L` lists `Security` and `CoreFoundation` and no `libsqlite3`;
- `nm -m` shows `_sqlite3_open_v2` and `_sqlcipher_cc_setup` defined in the binary's own `__TEXT`, so SQLite
  calls bind to the bundled SQLCipher, not to a system copy;
- `StorageEngineTests` passes on both and reports `commoncrypto`.

The real app is re-checked when #173 builds it.

Apple frameworks (for example Core Data) may still load the system `libsqlite3` for their own use. Two-level
namespaces keep their calls separate from ours, and the `cipher_version` guard covers every fond connection.

### 4. Keyed-open behavior

Covered by `crates/fond-store/tests/sqlcipher_vault.rs`. All of these pass on macOS and on the iOS 26.5
Simulator (test binary built for `aarch64-apple-ios-sim`, run with `xcrun simctl spawn`).

| Case | Result |
| --- | --- |
| Create, write, checkpoint, reopen with the right key | Marker readable |
| File header | Not `SQLite format 3\0` |
| Known marker in the live `-wal` (auto-checkpoint off, the marker transaction must grow the WAL) and in the db after `wal_checkpoint(TRUNCATE)` | Absent; the same scans find it in a plaintext control's live WAL and database |
| `PRAGMA temp_store` after keyed open | `2` (memory) |
| Wrong key | `StoreError::Crypto`, no panic, file bytes unchanged, right key still works |
| Wrong key on a vault with a pending WAL (snapshot of an interrupted writer) | `StoreError::Crypto`; db and `-wal` bytes unchanged; right key recovers the data |
| `file:…?cache=shared` URI or `:memory:` path | `StoreError::Crypto`; nothing created |
| `FondDb::open` (no key) on an encrypted file | Error; file unchanged (no plaintext fallback) |
| `open_keyed` on an existing plaintext database | `StoreError::Crypto`, file unchanged |
| Default build (plain SQLite linked) | `open_keyed` fails with "SQLCipher is not active" and creates no file (`tests/cipher_guard.rs`) |

A rejected key also leaves a pending WAL alone: until the key is proven, `open_keyed` sets
`SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE`, so closing the rejected connection does not checkpoint the WAL into the
database. A test snapshots a vault mid-write and checks that the db and `-wal` bytes are unchanged after a
wrong-key open and that the right key still recovers the data. This covers rejection during key validation only;
once the key is accepted, a later failure (for example a migration error) closes normally. A rejected open may
still update the WAL's shared-memory index (`-shm`) or recover a hot **rollback** journal (not used by the
WAL-mode vault). SQLCipher copies those journal pages back raw, since they
are already encrypted, so recovery restores the pre-crash bytes whatever key was supplied, exactly as the next
correct open would. #175 can add a read-only pre-check if a stricter guarantee is needed.

The whole `fond-store` suite (294 tests) also passes on the SQLCipher build, including FTS5.

### 5. Non-Apple CI

Decision: **no SQLCipher on Linux or Windows runners for now.** The feature is off by default, so the existing
`Rust (ubuntu|macos|windows)` matrix is unchanged. A new gating job runs the shipped linkage on `macos-26`.
`bundled-sqlcipher` on Windows would need `OPENSSL_DIR` or vendored OpenSSL, and no product runs there. Linux
developers can still run `--features sqlcipher` against the system libcrypto. #177 revisits whether active crates
go SQLCipher-always.

The required status context stays `CI`. The aggregate job now also requires `needs.sqlcipher.result == 'success'`,
so `kafkade/github-infra` needs no change.

### 6. Known vulnerability in the bundled SQLite (tracked in #219)

CVE-2026-119375 (RUSTSEC-2026-0459 for `libsqlite3-sys` < 0.39, RUSTSEC-2026-0502 for `sqlcipher-src` 419.x)
affects both the plain SQLite 3.51.3 and the SQLCipher 3.50.4 bundled in `libsqlite3-sys 0.37`. Opening a db
together with a crafted `-wal` of a different page size can leak uninitialized memory. The upgrade is blocked:

- `refinery-core 0.9.2` caps rusqlite at 0.39, and `refinery 0.10.0` at 0.40;
- the patched SQLCipher needs rusqlite 0.42.

Before the alpha gate, #219 must land: upstream support, a replacement migration runner, or a backport. Until then,
only files fond writes itself are low risk. The folder import (R-02) reads only `.cook` and image files, never a database.

## Photo blobs in the vault (ADR-024 D-04)

### Method

`crates/fond-store/examples/photo_blob_probe.rs`, driven by `apple/scripts/photo-blob-probe.sh mac|sim`:

- **Process per measurement:** one fresh process per backend × size × mode, so peak RSS (`getrusage`) belongs
  to one measurement.
- **Backends:** `keyed` (SQLCipher vault) and `plain` (the same SQLCipher build without a key, which isolates
  the cost of encryption).
- **Payloads:** 20 incompressible photos (like JPEG/HEIC) at 1, 5, and 10 MiB.
- **Modes:**
  - `write` — fresh database, one transaction per photo, then an explicit checkpoint;
  - `baseline` — open and count only, giving the matched RSS;
  - `read-whole` — `SELECT bytes` into a `Vec`;
  - `read-stream` — incremental blob I/O in 64 KiB chunks.
- **Read latency:** first pass and three warm passes are reported separately. With 20 samples, write "max" is the
  slowest commit.

The simulator shares the Mac's CPU, memory, and SSD. Its numbers compare backends and modes; they are not iPhone
limits. Physical devices are measured in #218.

### Decision rule (stated before measuring)

Keep photos as blobs in the vault if, at the chosen size cap, on the iOS Simulator:

- a streamed read and a commit each stay under N-09's 100 ms at the median;
- peak memory for a streamed read does not grow with photo size;
- on-disk overhead stays under 5%.

### Results — macOS (M4 Pro)

| Size | Backend | Commit p50 / max (ms) | Read whole first p50 / p95 (ms) | Read stream first p50 / p95 (ms) | RSS Δ whole / stream (MiB) | File / payload |
| ---: | --- | --- | --- | --- | --- | ---: |
| 1 MiB | keyed | 3.0 / 10.9 | 1.12 / 1.33 | 1.11 / 1.22 | 4.4 / 2.4 | 1.033 |
| 1 MiB | plain | 1.4 / 6.8 | 0.15 / 0.25 | 0.14 / 0.16 | 2.0 / 1.4 | 1.013 |
| 5 MiB | keyed | 20.2 / 25.0 | 5.65 / 6.28 | 6.09 / 6.57 | 12.3 / 2.3 | 1.023 |
| 5 MiB | plain | 14.1 / 20.8 | 0.84 / 1.31 | 0.75 / 1.13 | 10.1 / 2.4 | 1.003 |
| 10 MiB | keyed | 44.6 / 60.1 | 16.63 / 76.79 | 14.54 / 27.77 | 22.5 / 2.5 | 1.022 |
| 10 MiB | plain | 35.4 / 56.8 | 1.93 / 4.51 | 1.60 / 2.45 | 20.0 / 2.3 | 1.002 |

Baseline peak RSS: 9.1 MiB. Peak RSS while writing 10 MiB photos: 42.2 MiB (keyed) and 42.5 MiB (plain).

### Results — iOS 26.5 Simulator

| Size | Backend | Commit p50 / max (ms) | Read whole first p50 / p95 (ms) | Read stream first p50 / p95 (ms) | RSS Δ whole / stream (MiB) | File / payload |
| ---: | --- | --- | --- | --- | --- | ---: |
| 1 MiB | keyed | 3.5 / 9.8 | 1.50 / 2.63 | 1.29 / 4.13 | 4.5 / 2.4 | 1.033 |
| 1 MiB | plain | 5.0 / 140.2 | 0.30 / 5.83 | 0.18 / 15.86 | 2.0 / 1.5 | 1.013 |
| 5 MiB | keyed | 30.5 / 35.8 | 6.81 / 7.10 | 6.01 / 23.93 | 12.5 / 2.4 | 1.023 |
| 5 MiB | plain | 19.2 / 36.5 | 1.39 / 1.58 | 0.75 / 0.82 | 10.0 / 2.4 | 1.003 |
| 10 MiB | keyed | 64.2 / 126.7 | 37.94 / 111.56 | 26.29 / 50.56 | 22.4 / 2.5 | 1.022 |
| 10 MiB | plain | 74.6 / 261.9 | 10.25 / 23.98 | 3.34 / 29.50 | 20.1 / 2.4 | 1.002 |

Baseline peak RSS: 32.4 MiB. Peak RSS while writing 10 MiB photos: 65.5 MiB (keyed) and 65.4 MiB (plain). Explicit checkpoints took under 1 ms in every run: SQLite's automatic checkpoint
(every ~4 MiB of WAL) already runs inside the commits, so commit times include checkpoint work.

### Reading the numbers

- **Decryption dominates reads.** SQLCipher (AES-256-CBC + HMAC-SHA512 per 4 KiB page via CommonCrypto) costs
  about 1.1–1.5 ms per MiB on the M4 Pro, 7–9× slower than an unkeyed read. Writes are dominated by fsync, so
  encryption adds only about 25–45% at 5–10 MiB (2× at 1 MiB, where both are a few milliseconds).
- **Streaming keeps read memory flat.** A streamed read adds about 2.4 MiB at every size. Reading a whole blob
  adds about twice the payload: the SQLite buffer plus the Rust `Vec`.
- **Writes cost about 3× the payload in memory.** Writing 10 MiB photos peaks about 33 MiB above the baseline
  on both platforms, with or without encryption: the caller's buffer, SQLite's copy of the bound blob, and page
  buffers. Incremental blob writes (`zeroblob` + `blob_open`) would bound this if it matters on device.
- **Storage overhead is about 2–3%:** SQLCipher's per-page IV + HMAC reserve plus overflow-page bookkeeping.
- Single slow outliers (100–260 ms) appear in both backends on the simulator; their cause was not isolated.

### Decision

**ADR-024 D-04 is confirmed:** photos stay as blobs inside the vault, with these constraints for #177 / #181:

1. **Size bound.** Downscale photos on import (long edge around 3000–4000 px, HEIC/JPEG, typically 1–4 MiB) and
   reject any stored photo blob over **10 MiB**. At 10 MiB a streamed read is 26 ms p50 and a commit 64 ms p50 on
   the simulator, within budget. Device numbers (#218) may lower the cap.
2. **Read through incremental blob I/O**, not `SELECT bytes`, whenever the consumer can take chunks (hashing,
   export, upload, incremental image decoding). Whole reads cost about twice the payload in memory.
3. **Thumbnails as separate small blobs**, so lists (N-09: 3,000 photos) never decrypt full images.
4. **Photos in their own table**, never in recipe rows, so recipe queries and FTS never page through blob overflow
   pages.
5. Consider `PRAGMA synchronous = NORMAL` with WAL for the vault (#177) to cut commit latency. WAL keeps the
   database consistent across crashes; only the most recent commits can be lost on power loss.

## Commands

```bash
# Rust tests (on a Mac, always source the env file first)
source apple/scripts/sqlcipher-env.sh
cargo test -p fond-store -p fond-ffi --features sqlcipher
cargo test -p fond-store --test cipher_guard          # default build: guard refuses plain SQLite

# XCFramework (all slices, linkage-checked) and the package consumer
apple/build-xcframework.sh
(cd apple/FondKit && xcodebuild -scheme FondKit -destination 'platform=macOS' test)
(cd apple/FondKit && xcodebuild -scheme FondKit -destination 'platform=iOS Simulator,name=iPhone 17 Pro' test)

# SQLCipher tests on the iOS Simulator
IPHONEOS_DEPLOYMENT_TARGET=17.0 cargo test -p fond-store --features sqlcipher \
  --target aarch64-apple-ios-sim --test sqlcipher_vault --no-run
xcrun simctl spawn <booted-udid> <printed test binary>

# Photo-blob measurements
apple/scripts/photo-blob-probe.sh mac
apple/scripts/photo-blob-probe.sh sim    # creates, boots, and deletes a temporary iOS 26 simulator
```

## Follow-ups

- **#175** — build FFI keyed open/close on `FondDb::open_keyed` and `DbKey`. Map wrong key and guard failures to
  distinct FFI errors (both are `StoreError::Crypto` today).
- **#177**:
  - make the vault the only keyed path;
  - decide SQLCipher-always vs. feature-gated for active crates;
  - apply the photo constraints above and the `synchronous` setting;
  - check `cipher_plaintext_header_size` only if the vault ever moves into a shared App Group container (iOS
    terminates suspended apps that hold locks on encrypted WAL databases there).
- **#173** — raise the deployment targets to 26.0 in both the app and the build script. Re-run the symbol-ownership
  check on the real app binary.
- **#218** — device photo measurements; signed Keychain and CloudKit smoke.
- **#219** — the bundled SQLite CVE (release-gating).
