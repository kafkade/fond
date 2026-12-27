# fond-store

SQLite persistence, migrations, and FTS5 search for [fond](https://github.com/kafkade/fond) — a local-first personal cooking & recipe manager.

Two storage models live here:

- **The app's encrypted vault** (`vault` module, ADR-024) is authoritative. One SQLCipher database per device holds each recipe's exact Cooklang bytes under a durable UUID, its revisions and conflict heads, photos as bounded blobs, and every other authored entity with its scope and owner. Every mutation writes its sync ops and an outbox row in the same transaction. Search and structured recipe rows are projections that `Vault::rebuild_projections` recreates without touching authored rows. Format: [docs/vault-format-v1.md](../../docs/vault-format-v1.md).
- **The CLI developer tool's home** (`FondDb`, ADR-002) is a **derived index**: `.cook` recipe files on disk are the source of truth, and `fond reindex` rebuilds the DB from those files. The CLI never opens a vault, and a vault never opens a CLI database.

## Features

- **Vault** (`sqlcipher` feature for keyed open) — `Vault::open_keyed(path, &DbKey)`; typed recipe (create, import with synced source IDs, save, resolve, rename, delete, restore), photo (attach, replace, remove, thumbnails), and field-level `put` APIs; op drafts and outbox for sync (#187); authorizer-guarded projection rebuild; browse reads that see only visible recipes and live photos (list and search with tag filter and cover photo, tag counts, parsed recipe documents, thumbnails).

- **FTS5 full-text search** across recipe titles, ingredients, steps, and tags with relevance ranking.
- **Filtered queries** — combine tag, cuisine, max cook time, and source filters with text search.
- **Schema migrations** with kafkade-core's runner ([`kafkade-store`](https://github.com/kafkade/kafkade-core)) — two explicit sets of embedded SQL steps, `fond-cli` (`CLI_MIGRATIONS`) and `fond-vault` (`VAULT_MIGRATIONS`), whose released steps are fingerprinted in `tests/migration_sets.rs`. Files made by builds that used `refinery` are carried over once on first open.
- **Tag management** — list tags with counts, query tags per recipe, add/remove tags (writes back to `.cook` files).
- **Reindex** — rebuild the entire database from `.cook` files on disk. Content-hash based skip for unchanged files.
- **Single-recipe writes** — `write_recipe_file`, `read_recipe_file`, `delete_recipe`, and `remove_old_file_after_rename` persist an individual recipe: the `.cook` file is written first (source of truth), then just that recipe's rows are upserted in the derived index. Includes `content_hash`/`bytes_hash` helpers for optimistic-concurrency guards and content-addressed photos. Powers native app editing via `fond-ffi`.
- **SQLCipher keyed open** (`sqlcipher` feature) — `FondDb::open_keyed(path, &DbKey)` opens or creates an encrypted database with a raw 256-bit key, refuses to run unless SQLCipher is the linked SQLite (`ensure_sqlcipher`), keeps temp storage in memory, and fails cleanly on a wrong key or a plaintext file. `probe_engine()` reports the SQLite/SQLCipher versions and crypto provider. Without the feature the same API is compiled and the guard refuses every keyed open. See [the SQLCipher spike](../../docs/spikes/005-sqlcipher-xcframework.md).
- **Authored-overlay sync** (`overlay` module) — export the authored overlay (notes, ratings, cook logs, pantry, meal plans, dietary profiles) to per-user JSONL sidecar files and merge them back with last-writer-wins (point data) / union (append-only logs), reporting every conflict. Carries ADR-012 Tier 2 over the file-sync channel; see [ADR-015](../../docs/adr/015-overlay-sidecar-codec.md).

## Storage Model

```text
~/fond/
  recipes/            ← .cook files (SOURCE OF TRUTH)
    chicken-adobo.cook
  fond.db             ← SQLite index (DERIVED, rebuildable)
```

## Usage

```rust
use fond_store::{FondPaths, FondDb, Repo};

let paths = FondPaths::resolve(None)?;
let db = FondDb::open(&paths.db_path)?;
let repo = Repo::new(&db);

let results = repo.search("chicken")?;
for r in &results {
    println!("{} ({})", r.title, r.slug);
}
```

## License

[AGPL-3.0-only](https://github.com/kafkade/fond/blob/main/LICENSE). Names and logos: [names policy](https://github.com/kafkade/fond/blob/main/TRADEMARKS.md).

Part of the [fond](https://github.com/kafkade/fond) workspace.
