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
- `fond-store/` — The app's encrypted vault (`vault` module), plus SQLite persistence (rusqlite), migrations (kafkade-core's runner, `kafkade-store`), FTS5, overlay, backup, crypto for the CLI home.
- `fond-import/` — Import pipeline: Paprika, schema.org, OCR text drafts, share bundles, review queue.
- `fond-scrape/` — HTTP fetching and JSON-LD extraction for user-initiated URL import.
- `fond-sync/` — Sync protocol v1 (ADR-025): root key, recovery kit, record envelope, library header, and the enrollment state machine (sans-I/O; the app performs CloudKit and Keychain calls). ADR-027 replaces its format with the shared kafkade vault format when fond adopts the shared sync (kafkade-core's Phase 3).
- `fond-timeline/` — Cooking timeline: DAG model, backward scheduling, active/passive time.
- `fond-ffi/` — UniFFI bridge used by the SwiftUI app in `apple/`.
- `fond-web/` — Axum + HTMX web UI (`fond serve`). **Dormant.**
- `fond-voice/` — Voice cook mode. **Dormant.**

Later additions (not yet scaffolded):

- Sealing and upload of op batches, remote apply, and merge (#187, #195; ADR-024 D-07/D-08) build on `fond-sync`. The vault already writes op drafts and the outbox (`docs/vault-format-v1.md`).

### Storage Model

**App (ADR-024, authoritative for the alpha):** one SQLCipher vault per device, keyed by a random device-local key behind Face ID / Touch ID. It holds each recipe's exact Cooklang bytes and revisions, photos as bounded encrypted blobs, and all overlay data, keyed by durable UUIDv7 IDs (slugs are display/export names). Search and structured recipe rows are projections rebuilt from vault content without touching authored rows. Opt-in sync relays versioned AEAD op envelopes and encrypted assets through CloudKit, using a separate sync key held in iCloud Keychain plus a recovery kit. ADR-027 (2026-12-26) moves keys, sync records, recovery and backups to the shared [kafkade vault format](https://github.com/kafkade/kafkade-core/blob/main/docs/vault-format.md): the sync key stays on the device unless the owner turns on iCloud Keychain, new devices use a 30-character recovery code or a device QR code, and backups are age files. None of that shared code is built yet.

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

- **License**: AGPL-3.0-only, with the names policy in [`TRADEMARKS.md`](TRADEMARKS.md). Rust dependencies must pass `deny.toml`; a Swift or binary dependency, or a new MPL-2.0 crate, needs its licence checked by hand
- **PR title format**: `feat:`, `fix:`, `docs:`, `test:`, `refactor:`, `chore:`
- **Commit trailer**: Include `Co-authored-by: Copilot <223556219+Copilot@users.noreply.github.com>` when Copilot contributes
- **Error handling**: `thiserror` for library crates, `anyhow` for CLI binary. No `unwrap()` in user-facing paths.
- **CLI output**: Respect `NO_COLOR` env var. Support `--format table|json` for all list commands. Human tables by default via `comfy-table`/`tabled`.
- **Database migrations**: kafkade-core's migration runner (`kafkade-store`), with each set's steps listed explicitly (`CLI_MIGRATIONS` in `crates/fond-store/src/db.rs`, `VAULT_MIGRATIONS` in `crates/fond-store/src/vault/mod.rs`) and their fingerprints committed in `crates/fond-store/tests/migration_sets.rs`. Released steps never change: a change is a new step file, a new entry and a new fingerprint.
- **Import idempotency**: Every importer stores namespaced source IDs (e.g., normalized source URL, Paprika UID) for dedup on re-import; in the app they sync, so re-import on any device is idempotent. User edits are never overwritten.
- **Scope**: Check `docs/release-alpha.md` before adding features; dormant crates and surfaces (web, voice, Watch, sharing, self-hosted sync) are not extended.
- **Cooklang round-trip**: Any `.cook` file parsed by fond must emit back to identical content. If extensions are needed, they go in metadata or the DB overlay.
- **Projection version**: Raise `PROJECTION_VERSION` in `crates/fond-store/src/vault/projection.rs` whenever parsing or projection output changes (a parser upgrade, a new projected field), so the app refreshes existing libraries after unlock (#265). `crates/fond-store/tests/projection_golden.rs` fails until you do; regenerate its golden file with `FOND_UPDATE_PROJECTION_GOLDEN=1 cargo test -p fond-store --features sqlcipher --test projection_golden` (after `source apple/scripts/sqlcipher-env.sh` on a Mac).

## Spec-Driven Workflow

fond uses [Spec Kit](https://github.com/github/spec-kit) v1.5.0 with the kafkade preset (`presets/kafkade` in `kafkade/agentkit`). `.specify/memory/constitution.md` points back to this file; this file stays authoritative. The Claude integration's skills in `.claude/skills/` serve both Claude Code and Copilot CLI.

Choose the lightest layer that is safe:

1. **Release contract:** requirement IDs (R-xx / N-xx) and journeys (J1–J11) in `docs/release-alpha.md`. Scope changes need the maintainer's approval; IDs stay stable (add new IDs, never renumber).
2. **Issue:** the default for one PR-sized change, with scope, requirement IDs, and acceptance criteria.
3. **Spec Kit feature** in `specs/NNN-short-name/`, created with `/speckit-specify`, `/speckit-plan`, `/speckit-tasks`, and `/speckit-implement`. Required when a change touches persisted data or the vault migrations (`crates/fond-store/vault-migrations/`); the vault, snapshot, or export formats (`docs/vault-format-v1.md`, `docs/snapshot-format-v1.md`, `docs/export-format-v1.md`); encryption, keys, backup, restore, or recovery; sync ops, envelopes, enrollment, or merge (ADR-025 and `test-vectors/sync-v1/`); the `fond-ffi` UniFFI surface or the Swift code that wraps it; adds a user journey; spans several PRs; or has open decisions with real trade-offs.
4. **ADR** in `docs/adr/NNN-short-name.md` (titled `ADR-NNN`, numbered after the highest existing one) for lasting trade-offs found while planning; `Proposed` until the maintainer accepts it. Spec numbers and ADR numbers are separate sequences.

The feature and bug issue forms ask "Needs a spec?" with these triggers; any ticked box means the issue goes through layer 3. A `spec` label would need `kafkade/github-infra` (`repos/fond/main.tf`, `extra_labels`); don't create labels from the CLI.

Run one Spec Kit command per maintainer request, then stop. The maintainer accepts the spec before planning and the plan before tasks, and separately authorizes implementation. Record an approval in an artifact's Approval table only when the maintainer states it. Optional `/speckit-clarify`, `/speckit-analyze`, and `/speckit-checklist` runs do not replace approval.

Each Spec Kit feature lives on its own branch. `/speckit-specify` creates it through Spec Kit's Git extension, from the default branch, with the same `NNN-short-name` as its spec directory. Use `/speckit-kafkade-switch` to move between features: it stashes unfinished work under the branch's name, switches, fast-forwards, restores that branch's stash, and points `.specify/feature.json`, which Git ignores, at the branch's spec. The preset replaces the extension's auto-commit with `/speckit-git-commit`, which stages the work and proposes a commit without making it (see Git Policy). Do not edit generated files under `.specify/` or `.claude/skills/` by hand; change the preset in agentkit and update it with `specify preset update kafkade --dev ~/dev/kafkade/agentkit/presets/kafkade`. Spec Kit's scripts need a Python with PyYAML: if a command reports that PyYAML is required, set `SPECKIT_PYTHON_EXECUTABLE` as the preset README describes rather than installing packages into the system Python. CI's Markdown lint covers `specs/` and `.specify/`; the generated `.claude/skills/`, `.specify/extensions/`, and `.specify/presets/kafkade/.composed/`, and the preset's `*-addendum.md` wrap fragments, are excluded in `.markdownlint-cli2.jsonc`. Changes only to documentation paths, including `specs/`, `.specify/`, and `.claude/`, skip the Rust and Apple jobs (see CI / Infrastructure Dependency).

## Specs and releases

A spec is not a release. Specs and issues add user-facing entries under `## [Unreleased]` in `CHANGELOG.md` as they merge; tooling and documentation-only changes need none. The maintainer cuts a release when a coherent set is ready (a `docs/release-alpha.md` stage, or a build worth installing through TestFlight). fond has no release procedure yet: `release.yml` is dormant in `.github/dormant-workflows/`, nothing is published from tags, and alpha builds reach the owner as development and TestFlight internal builds. Cut a release only when the maintainer asks; agents never bump versions, stamp the changelog, tag, or publish as part of other work. Choose the bump from what accumulated:

- Before 1.0: features or incompatible changes bump the minor version; fixes-only releases bump the patch.
- From 1.0: Semantic Versioning, with incompatible changes as major.

Two version lines exist: `[workspace.package] version` in `Cargo.toml` and the `CHANGELOG.md` headings are at 1.0.0 from the earlier CLI releases, and the app's `MARKETING_VERSION` in `apple/FondApp/project.yml` is 0.5.0. The maintainer decides which one these rules apply to at the first app release; until then, change neither.

Release notes name the specs they include and call out persisted format changes that older builds can't read. The persisted formats keep their own versions, independent of the app version: the vault format (`FORMAT_VERSION` in `crates/fond-store/src/vault/mod.rs` and the `fond-vault` migration steps in `crates/fond-store/vault-migrations/`, `docs/vault-format-v1.md`), the snapshot format (`FONDSNP1`, `SNAPSHOT_VERSION`, `docs/snapshot-format-v1.md`), the open export format (manifest `fond-export` version 1, `docs/export-format-v1.md`), and the sync protocol and envelope (`PROTOCOL_VERSION`, `FSE1`, ADR-025).

## Git Policy

**Agents never create a commit; the maintainer makes every one.** Within that rule, agents may:

- read Git state, and `git fetch`;
- stage with `git add`;
- create and switch branches with `git switch`, `/speckit-specify`, and `/speckit-kafkade-switch`;
- `git stash push` with a message, and `git stash pop` or `git stash apply`;
- update with `git pull --ff-only`;
- push a feature branch the maintainer has committed to, with `git push -u origin <branch>` the first time.

Agents never commit or amend, merge, rebase, cherry-pick, revert, reset, restore or check out files over changes, clean, tag, drop or clear stashes, delete branches, force-push, or push the default branch. They don't create or change pull requests, issues, or milestones unless the maintainer asks.

After each change, stage it and propose a commit as `/speckit-git-commit` describes: show the staged files and a ready `git commit -m '…'` command with a message in this repository's commit style (the `feat:`/`fix:`/… prefixes under Conventions), then stop. The maintainer reviews, edits, and runs it.

## CI / Infrastructure Dependency

**Branch protection for this repo is managed via OpenTofu in `kafkade/github-infra` (`repos/fond/main.tf`).** The `required_status_checks` list must match the job names in `.github/workflows/validate.yml`. The current required check is `CI`; keep that context stable and aggregate new child jobs (such as the Apple build) into it. If you rename, add, or remove CI jobs that are used as merge gates, the corresponding IaC config must be updated or PRs will be permanently blocked. Always flag this when proposing workflow changes.

A `changes` job decides which jobs each run needs, with `.github/scripts/plan-ci.sh`: documentation-only pull requests run none of the Rust, Apple, and devtool jobs, changes to the app alone skip the Rust jobs, and a path the script doesn't know runs everything. Keep its lists to paths that the skipped jobs really don't read. The Apple job, the only one that needs a Mac, runs on pull requests, nightly, and by hand, not on pushes to `main`: the branch rules require pull requests to be up to date, so a merge has been tested already. A full run must have passed on a release commit: see [`docs/ci-jobs.md`](docs/ci-jobs.md). `CI` fails closed: a job may be skipped only when its own output of `changes` is `false`. `ci-retry.yml` (not a required check) reruns jobs that never got a Mac.

## Reference Documents

- Alpha scope (wins on scope): `docs/release-alpha.md`
- Spec Kit constitution (adopts this file): `.specify/memory/constitution.md`; feature specs: `specs/NNN-short-name/`
- Snapshot and open export formats: `docs/snapshot-format-v1.md`, `docs/export-format-v1.md`
- Alpha product direction: `docs/adr/024-iphone-mac-first-product-direction.md`
- Vault format (tables, op drafts, outbox, projection guard): `docs/vault-format-v1.md`
- Sync protocol (byte-exact; changes must update `test-vectors/sync-v1/` and pass `cargo test -p fond-store --test sync_v1_vectors`): `docs/adr/025-sync-protocol-v1.md`, partly superseded by ADR-027
- Shared kafkade vault format (keys, sealed records, recovery, backup file), adopted by `docs/adr/027-shared-kafkade-vault-format.md`: <https://github.com/kafkade/kafkade-core/blob/main/docs/vault-format.md>
- Order of work: issue [#202](https://github.com/kafkade/fond/issues/202) ("Roadmap: fond iPhone + Mac alpha"), whose numbered list and sub-issues run in the same order; session handoffs go first. `docs/release-alpha.md` still wins on scope.
- Full product roadmap and domain research: `ROADMAP.md`
- Architecture Decision Records: `docs/adr/`
- CLI command reference: see ADR-004 (`docs/adr/004-cli-design.md`)
- Brand (logo, app icon, lockups): `brand/brand-guidelines.md`. Generated upstream and copied in, with `brand/SHA256SUMS`, which CI checks; never edit them here, ask the maintainer. The app uses `brand/assets/app-icon/fond.icon` in place.
