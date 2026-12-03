# fond-ffi

UniFFI binding layer that exposes fond's **read, cook-mode, and editing**
functionality to Swift (and, in principle, other UniFFI-supported languages).

It is a thin boundary over the pure-Rust core:

```text
fond-ffi ──▶ fond-store (SQLite index)
         ──▶ fond-domain (Recipe parsing/types)
         ──▶ fond-core   (scaling)
         ──▶ fond-timeline (cook-mode DAG + scheduling)
```

The crate exposes a single interface object, [`FondClient`], plus a set of
plain data-transfer records. Callers never touch internal types, so the FFI
ABI stays stable across internal refactors.

## Opening, closing, and threading

- `FondClient::open_encrypted(data_dir, key)` opens or creates the
  SQLCipher database `<data_dir>/vault.db` with a raw 32-byte key. Rust uses
  the key once and zeroizes it. A wrong key or a plaintext file returns
  `WrongKey`, a build without SQLCipher returns `EncryptionUnavailable`, and
  there is no plaintext fallback. `FondClient::new(data_dir)` opens today's
  plaintext legacy index (`fond.db`) and fails on an encrypted file.
- Each client owns one `fond-db` thread that opens the database, runs every
  call, and closes it. Calls from any thread are queued there. Network work
  never runs on that thread.
- `close()` relocks: it cancels in-flight and queued calls (they return
  `Cancelled` and commit nothing), interrupts a running statement, waits for
  the thread, and closes the connection. Later calls return `Closed`. Dropping
  the client closes it too.
- Panics never cross the FFI. A panic returns `Internal`, without its message,
  and poisons the client: later calls return `Poisoned` until it is closed and
  reopened.

## Generating Swift bindings

See [`apple/build-xcframework.sh`](../../apple/build-xcframework.sh), which:

1. Builds the static libraries for the Apple targets with the `sqlcipher`
   feature (SQLCipher on CommonCrypto) and checks each slice's linkage.
2. Runs the in-crate `uniffi-bindgen` binary (`--features bindgen`) to emit the
   Swift bindings + C headers + module map.
3. Assembles `Fond.xcframework` consumed by the `FondKit` Swift package.

`storage_engine()` reports the linked SQLite, SQLCipher version, and crypto
provider; Apple builds must report `commoncrypto`.

## Scope

Read, cook mode, and **editing**. Alongside the read/cook methods, `FondClient`
exposes a write surface that persists changes back to the canonical `.cook`
files with a lossless Cooklang round-trip and keeps the derived SQLite index in
sync:

- `get_recipe_for_edit` / `preview_ingredients` — load raw, editable body blocks
  (inline Cooklang preserved) and parse a live ingredient preview.
- `create_recipe` / `save_recipe` / `save_recipe_source` — create or update a
  recipe from structured fields or raw source; handles title→slug file renames.
- `attach_photo` — store an image content-addressed under `photos/` (ADR-002)
  and link it via an `image:` frontmatter key.
- `delete_recipe` — remove the `.cook` file and its index row.

Saves carry the loaded `content_hash` as a lightweight optimistic-concurrency
guard, returning `FondError::Conflict` if the file changed on disk since load.
Multi-device sync remains out of scope (Phase 7).
