# fond-ffi

UniFFI binding layer that exposes fond's **read, cook-mode, and editing**
functionality to Swift (and, in principle, other UniFFI-supported languages).

It is a thin boundary over the pure-Rust core:

```text
fond-ffi ──▶ fond-store (encrypted vault, SQLite index)
         ──▶ fond-domain (Recipe parsing/types)
         ──▶ fond-core   (scaling)
         ──▶ fond-timeline (cook-mode DAG + scheduling)
```

The crate exposes two interface objects plus a set of plain data-transfer
records. Callers never touch internal types, so the FFI ABI stays stable across
internal refactors.

- `FondVault`: the app's encrypted vault ([format v1](../../docs/vault-format-v1.md)).
- `FondClient`: today's plaintext legacy index over `.cook` files.

## Opening, closing, and threading

- `FondVault::open(data_dir, key)` opens or creates the SQLCipher vault
  `<data_dir>/vault.db` with a raw 32-byte key. Rust uses the key once and
  zeroizes it. A wrong key or a plaintext file returns `WrongKey`, an encrypted
  file that is not a vault returns `NotAVault`, a newer vault returns
  `UnsupportedVaultFormat`, a build without SQLCipher returns
  `EncryptionUnavailable`, and there is no plaintext fallback.
- `FondClient::new(data_dir)` opens today's plaintext legacy index (`fond.db`)
  and fails on an encrypted file or a vault.
- Each object owns one `fond-db` thread that opens the database, runs every
  call, and closes it. Calls from any thread are queued there. Network work
  never runs on that thread.
- `close()` relocks: it cancels in-flight and queued calls (they return
  `Cancelled` and commit nothing), interrupts a running statement, waits for
  the thread, and closes the connection. Later calls return `Closed`. Dropping
  the object closes it too.
- Panics never cross the FFI. A panic returns `Internal`, without its message,
  and poisons the object: later and already-queued calls return `Poisoned`
  until it is closed and reopened.

## Vault surface

`FondVault` takes and returns IDs as lowercase hyphenated UUID strings and
recipe text as the exact Cooklang string:

- Browse: `list_recipes(tag)`, `list_tags`, `search(query, tag)`,
  `get_recipe_detail` (text, parsed recipe, live photos), `count_recipes`.
  Only visible recipes and live photos are returned.
- Use: `scale_recipe(id, factor, rules)`, `build_timeline`, `schedule_timeline`.
- Recipes: `create_recipe`, `get_recipe` (text, displayed revision, heads,
  conflict), `save_recipe_text` (one base revision; a stale base adds a head),
  `resolve_recipe_conflict` (names the heads it supersedes), `rename_recipe`,
  `delete_recipe` (also removes its photos), `restore_recipe`,
  `import_cook_file` (exact bytes; importing them again writes nothing).
- Photos: `attach_photo` (≤ 10 MiB), `photos`, `photo_bytes`, `remove_photo`,
  `photo_thumbnail`, `set_photo_thumbnail` (dropped if the image was replaced).
- `rebuild_projections` (cancelled by `close()`), `is_populated`,
  `sync_opt_in` / `set_sync_opt_in`.

## Generating Swift bindings

See [`apple/build-xcframework.sh`](../../apple/build-xcframework.sh), which:

1. Builds the static libraries for the Apple targets with the `sqlcipher`
   feature (SQLCipher on CommonCrypto) and checks each slice's linkage.
2. Runs the in-crate `uniffi-bindgen` binary (`--features bindgen`) to emit the
   Swift bindings + C headers + module map.
3. Assembles `Fond.xcframework` consumed by the `FondKit` Swift package.

`storage_engine()` reports the linked SQLite, SQLCipher version, and crypto
provider; Apple builds must report `commoncrypto`.

## Legacy index surface (`FondClient`)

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
