# Agent instructions for fond

## Project Overview

fond (French: *fond de cuisine* — the browned bits in a pan that form the foundation of a sauce; English: *fondness* — warmth, affection) is a local-first, Cooklang-native personal cooking and recipe management application with a Rust core, designed for a household (family-shared). It keeps recipes as Cooklang the user owns forever, imports existing collections from Paprika, recipe sites, and captured subscription content, and helps the user actually *cook* — with realistic timelines that work backward from when they want to eat.

**Current direction (ADR-024):** the product is **iPhone + Mac first** — one SwiftUI app over the Rust core, with an encrypted on-device vault and opt-in end-to-end encrypted sync through the user's CloudKit private database. Alpha scope, requirement IDs (R-xx / N-xx), stages, and the release gate live in [`docs/release-alpha.md`](../docs/release-alpha.md); where other docs disagree on scope, that file wins.

## Non-Negotiable Constraints

Every code contribution, architecture decision, and feature design must uphold these:

1. **Local-first** — The app must work fully offline and without an account. All core features (recipe management, search, pantry, grocery lists, meal plans, cooking timelines, backup) function without an internet connection. Network access is only for user-initiated URL import and opt-in sync. No telemetry, analytics, or third-party SDKs.
2. **Data ownership** — The user owns 100% of their data. In the app, the encrypted vault is authoritative and stores each recipe's exact Cooklang bytes; search and structured rows are rebuildable projections that never modify authored data. Lossless open export (`.cook` folder, photos, JSON overlay, ID manifest) is the ownership guarantee. The CLI keeps its file-based home where `.cook` files are the source of truth and `fond reindex` rebuilds `fond.db`. No vendor lock-in.
3. **Security and privacy by default** — Every authored record (recipe text, photos, notes, ratings, cook logs, pantry, grocery lists, meal plans, provenance) is encrypted at rest (SQLCipher, device-local key, Face ID / Touch ID) and end-to-end encrypted in sync (versioned AEAD envelopes; CloudKit sees only ciphertext and opaque identifiers). Never add a plaintext fallback, plaintext temp files, or recipe content in logs or lock-screen notifications. New crypto needs a reviewed spec and test vectors before it touches real data.
4. **Family-shared from day one** — The schema includes `user_id` and a household/personal scope on every entity from the first migration. The alpha is single Apple ID; household sharing follows without a retrofit.
5. **Cooklang-native** — Recipe content is Cooklang and round-trips losslessly: parse and re-emit untouched recipes byte-for-byte. Durable recipe IDs and other extensions live in the vault, export manifest, or overlay, never by breaking the Cooklang spec or injecting into the text.
6. **iPhone + Mac first** — One multiplatform SwiftUI target (`com.kafkade.fond`, iOS 26 / macOS 26) over UniFFI. Domain logic, Cooklang, import parsing, crypto, and merge stay in Rust; Swift holds UI and platform glue. The CLI is an unreleased developer tool; web, voice, Watch, sharing, and the self-hosted sync server are dormant.
7. **Import as a superpower** — Importing from Paprika, schema.org sites, `.cook` folders, and captured text or photos must be frictionless, idempotent across devices (synced source IDs), and lossless. NYT Cooking and ATK are capture-only: fond never sends them a request (see `docs/due-diligence/nyt-atk-scraping-review.md`).

## Architecture

Cargo workspace with 11 crates:

- `fond/` — CLI binary (clap v4, TUI). Unreleased developer tool.
- `fond-core/` — Shared domain logic: quantities, scaling, substitution, ingredient classes.
- `fond-domain/` — Domain types and the Cooklang parser, emitter, and lossless edit layer.
- `fond-store/` — The app's encrypted vault (`vault` module), plus SQLite persistence (rusqlite), migrations (refinery), FTS5, overlay, backup, crypto for the CLI home.
- `fond-import/` — Import pipeline: Paprika, schema.org, OCR text drafts, share bundles, review queue.
- `fond-scrape/` — HTTP fetching and JSON-LD extraction for user-initiated URL import.
- `fond-sync/` — Sync protocol v1 (ADR-025): root key, recovery kit, record envelope, library header, and the enrollment state machine (sans-I/O; the app performs CloudKit and Keychain calls).
- `fond-timeline/` — Cooking timeline: DAG model, backward scheduling, active/passive time.
- `fond-ffi/` — UniFFI bridge used by the SwiftUI app in `apple/`.
- `fond-web/` — Axum + HTMX web UI (`fond serve`). **Dormant.**
- `fond-voice/` — Voice cook mode. **Dormant.**

Later additions (not yet scaffolded):

- Sealing and upload of op batches, remote apply, and merge (#187, #195; ADR-024 D-07/D-08) build on `fond-sync`. The vault already writes op drafts and the outbox (`docs/vault-format-v1.md`).

### Storage Model

**App (ADR-024, authoritative for the alpha):** one SQLCipher vault per device, keyed by a random device-local key behind Face ID / Touch ID. It holds each recipe's exact Cooklang bytes and revisions, photos as bounded encrypted blobs, and all overlay data, keyed by durable UUIDv7 IDs (slugs are display/export names). Search and structured recipe rows are projections rebuilt from vault content without touching authored rows. Opt-in sync relays versioned AEAD op envelopes and encrypted assets through CloudKit, using a separate sync key held in iCloud Keychain plus a recovery kit.

**CLI developer tool (ADR-002):** a separate file-based home; the CLI never opens the app's vault.

```text
~/fond/
  recipes/            ← .cook files (SOURCE OF TRUTH)
    chicken-adobo.cook
    sourdough.cook
  photos/             ← content-addressed images
    a1/b2c3....jpg
  fond.db             ← SQLite index/overlay (DERIVED, rebuildable)
  config.toml
```

- In the CLI home, `.cook` files own recipe content (principles #2, #5).
- SQLite owns derived search index (FTS5), relational overlays (ratings, pantry, plans, cook logs), and reference datasets (ingredients, nutrition).
- `fond reindex` rebuilds the CLI's `fond.db` from files + bundled reference data. Overlay rows (notes, ratings, cook logs, pantry, plans) live only in that DB unless exported as sidecars, so treat it as disposable only for derived tables.

### Key Data Model Decisions

- **Entities**: Recipe, Ingredient (canonical), RecipeIngredient, Step, Cookware, Tag, Photo, User, Note, Rating, CookLog, PantryItem, MealPlan, MealPlanEntry, GroceryList, GroceryItem, NutritionFact.
- **IDs**: UUID v7 (time-ordered, sortable).
- **Family-shared vs per-user**: Recipes, ingredients, tags, photos, meal plans, grocery lists are shared. Notes, ratings, cook logs, dietary profiles are scoped by `user_id`.
- **Pantry**: Presence-first (bool), opt-in quantity. Coverage % works from presence alone. Consumption deduction requires explicit user confirmation — never silent.
- **Timeline**: Steps modeled as a DAG with `{duration, task_type, depends_on}`. Backward scheduling from target eat-time. Untimed steps stay untimed (never fabricated).

## Conventions

- **License**: MIT — all contributions must be compatible
- **PR title format**: `feat:`, `fix:`, `docs:`, `test:`, `refactor:`, `chore:`
- **Commit trailer**: Include `Co-authored-by: Copilot <223556219+Copilot@users.noreply.github.com>` when Copilot contributes
- **Error handling**: `thiserror` for library crates, `anyhow` for CLI binary. No `unwrap()` in user-facing paths.
- **CLI output**: Respect `NO_COLOR` env var. Support `--format table|json` for all list commands. Human tables by default via `comfy-table`/`tabled`.
- **Database migrations**: Use `refinery` with embedded SQL migrations. Migrations are idempotent.
- **Import idempotency**: Every importer stores namespaced source IDs (e.g., normalized source URL, Paprika UID) for dedup on re-import; in the app they sync, so re-import on any device is idempotent. User edits are never overwritten.
- **Scope**: Check `docs/release-alpha.md` before adding features; dormant crates and surfaces (web, voice, Watch, sharing, self-hosted sync) are not extended.
- **Cooklang round-trip**: Any `.cook` file parsed by fond must emit back to identical content. If extensions are needed, they go in metadata or the DB overlay.

## Git Policy

**Never execute Git commands that modify history or submit code.** This includes `git commit`, `git push`, `git rebase`, `git merge`, `git reset`, `git cherry-pick`, `git revert`, and `git tag`. Read-only commands like `git status`, `git diff`, `git log`, and `git branch` are fine. The maintainer must always review and commit changes themselves.

## CI / Infrastructure Dependency

**Branch protection for this repo is managed via OpenTofu in `kafkade/github-infra` (`repos/fond/main.tf`).** The `required_status_checks` list must match the job names in `.github/workflows/validate.yml`. The current required check is `CI`; keep that context stable and aggregate new child jobs (such as the Apple build) into it. If you rename, add, or remove CI jobs that are used as merge gates, the corresponding IaC config must be updated or PRs will be permanently blocked. Always flag this when proposing workflow changes.

## Reference Documents

- Alpha scope (wins on scope): `docs/release-alpha.md`
- Alpha product direction: `docs/adr/024-iphone-mac-first-product-direction.md`
- Vault format (tables, op drafts, outbox, projection guard): `docs/vault-format-v1.md`
- Sync protocol (byte-exact; changes must update `test-vectors/sync-v1/` and pass `cargo test -p fond-store --test sync_v1_vectors`): `docs/adr/025-sync-protocol-v1.md`
- Full product roadmap and domain research: `ROADMAP.md`
- Architecture Decision Records: `docs/adr/`
- CLI command reference: see ADR-004 (`docs/adr/004-cli-design.md`)
- Brand (logo, app-icon sources, lockups): `brand/brand-guidelines.md`. SVGs and `brand/preview.html` are generated by `brand/build.py`; edit it, not the outputs.
