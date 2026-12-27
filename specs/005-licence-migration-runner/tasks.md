---

description: "Tasks for 005-licence-migration-runner"
---

# Tasks: The common licence, then kafkade-core's migration runner

**Input**: Design documents from `specs/005-licence-migration-runner/`

**Prerequisites**: [plan.md](plan.md) (Accepted 2026-12-26, with its Revisions), [spec.md](spec.md) (Accepted 2026-12-26),
[research.md](research.md), [data-model.md](data-model.md), [contracts/](contracts/), [quickstart.md](quickstart.md)

**Tests**: User Story 1 adds no test code; it is verified with checks (the licence check and its negative test, the MPL-2.0
scan, the CI selection probes, searches, and the existing suites passing with the same counts). User Story 2 adds tests,
which the spec requires (FR-017, FR-018): fingerprints, carry-over, refusals and races.

**Organization**: Tasks are grouped by user story. User Story 1 (T001 to T027) was implemented and merged in #271. User
Story 2 (T028 to T052) was planned on 2026-12-26 and is its own pull request.

**Authorization**: these tasks don't authorize implementation. It starts when the maintainer says so, on a branch the
maintainer creates. Agents leave every change uncommitted.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: can run in parallel (different files, no dependency on an unfinished task)
- **[Story]**: US1 (the licence), US2 (the runner)

## Phase 1: Setup

**Purpose**: The baseline that FR-010 compares against, and the tool the check needs

- [x] T001 On `main`, before any change, record the baseline: `cargo test` totals, and the `Fond` scheme's test totals on macOS and on a new iOS Simulator only this work uses (delete it at the end, in T027), in this task's evidence line in `specs/005-licence-migration-runner/tasks.md` (verified 2026-12-26 on `main` (af0546e) before the recipe changes: `cargo test` 983 passed, 0 failed, 1 ignored; `Fond` scheme macOS 148 tests, 1 skipped, 0 failed; iOS Simulator "fond-005 iPhone" (iPhone 17 Pro, iOS 26.5, 17174A92-F1BF-4D63-B74D-553EA8936BD9) 148 tests, 1 skipped, 0 failed)
- [x] T002 Install cargo-deny 0.22.2 outside the repository (the prebuilt release binary, as CI's `taiki-e/install-action` does), confirm `cargo deny --version` prints 0.22.2, and note the install method in this task's evidence line in `specs/005-licence-migration-runner/tasks.md` (verified 2026-12-26: prebuilt `cargo-deny-0.22.2-aarch64-apple-darwin` from the GitHub release, in `/tmp/f005-tools`; `cargo deny --version` prints 0.22.2)

---

## Phase 2: Foundational (blocks the rest of User Story 1)

**Purpose**: fond's own packages say AGPL-3.0-only, so the licence check sees the licence it allows

- [x] T003 Replace `LICENSE` with `../kafkade-core/LICENSE` byte for byte (research R1; data-model.md "Packages", `LICENSE` row), and set `[workspace.package] license = "AGPL-3.0-only"` in `Cargo.toml` (research R2; data-model.md "Packages", `[workspace.package] license` row). Check: `cmp LICENSE ../kafkade-core/LICENSE` prints nothing, and `cargo metadata --no-deps --format-version 1 | jq -r '.packages[] | "\(.name) \(.license)"'` shows 11 × `AGPL-3.0-only` (FR-001) (verified 2026-12-26: `cmp` prints nothing; 11 × `AGPL-3.0-only`)
- [x] T004 [P] Add `TRADEMARKS.md` as [contracts/names-policy.md](contracts/names-policy.md) says, adapted from `../kafkade-core/TRADEMARKS.md`: fond (lowercase), its mark, wordmark, lockups and app icon in `brand/assets/`, the bundle identifier `com.kafkade.fond`, a link to kafkade-core's policy for the kafkade name, and kafkade-core's three sections in the same words where they apply (FR-002) (verified 2026-12-26: `TRADEMARKS.md` follows the contract; Markdown lint clean)

**Checkpoint**: the repository and every package carry the new licence

---

## Phase 3: User Story 1 - fond is under the common licence (Priority: P1) 🎯 MVP

**Goal**: One licence, a names policy, every current statement updated, material from elsewhere listed or rewritten, and a
licence check that keeps future dependencies compatible

**Independent Test**: In a checkout with only this story's change, every package reports AGPL-3.0-only, the licence check
passes on the dependencies the app ships, and no current document still says fond is MIT (quickstart §1 to §5)

### The licence check

- [x] T005 [US1] Add `deny.toml` at the repository root exactly as [contracts/licence-check.md](contracts/licence-check.md) shows (header comment, `[graph]` with the five targets, `[licenses]` with `confidence-threshold = 0.8` and the nine allowed licences, the one `sqlcipher-src` exception; no `[sources]`; data-model.md "Licence allow-list"). Check: `cargo deny --manifest-path crates/fond-ffi/Cargo.toml --locked check licenses` gives `licenses ok` with no warnings (FR-004, D1, D2) (verified 2026-12-26: `licenses ok`, no warnings, cargo-deny 0.22.2)
- [x] T006 [US1] Add the licence check to the `rust` job in `.github/workflows/validate.yml` after the tests, as the contract's CI section shows: `taiki-e/install-action@v2` with `cargo-deny@0.22.2`, then `cargo deny --manifest-path crates/fond-ffi/Cargo.toml --locked check licenses`. Add no job, and change no job name or `needs` (FR-005) (verified 2026-12-26: step added after the tests in the `rust` job; `actionlint` passes; no job added or renamed)
- [x] T007 [P] [US1] In `.github/scripts/plan-ci.sh`, make the `apple/build-xcframework.sh | apple/scripts/*` case also set `rust=true`, and update that row of the table in `docs/ci-jobs.md` ("Rust on Linux: Yes"). Check: `EVENT=pull_request .github/scripts/plan-ci.sh <<<"$p"` for `p` = `apple/build-xcframework.sh` and `apple/scripts/sqlcipher-env.sh` prints `rust=true`, `devtool=false`, `apple=true`, `apple-rust=true` (FR-005; plan Revisions round 1) (verified 2026-12-26: both paths print `rust=true devtool=false apple=true apple-rust=true`; `docs/ci-jobs.md` row updated)
- [x] T008 [P] [US1] Add a comment to the header of `apple/build-xcframework.sh` saying that `deny.toml`'s `[graph]` (crate, features, targets) must match what this script builds by default, and that a pull request changing either confirms they still do (contracts/licence-check.md rules) (verified 2026-12-26: comment added; `bash -n apple/build-xcframework.sh` passes)

### Licence statements

Each follows data-model.md "Licence statements" for its row: AGPL-3.0-only, linking `TRADEMARKS.md` (FR-006, FR-007).

- [x] T009 [P] [US1] Update `README.md`: the "Open source" bullet (AGPL-3.0-only; outside code isn't accepted until there's a rule for it, linking kafkade-core's licensing decision) and the License section (AGPL-3.0-only, the names policy, and that releases before the change stay MIT) (verified 2026-12-26: Markdown lint clean)
- [x] T010 [P] [US1] Update `CONTRIBUTING.md`: say at the top that outside code isn't accepted for now, linking kafkade-core's licensing decision; say the same in "Adding an Importer", keeping its guidance for later; and change the License section to AGPL-3.0-only with the names policy (verified 2026-12-26: Markdown lint clean)
- [x] T011 [P] [US1] Update the License line under Conventions in `AGENTS.md` to the wording in data-model.md "Licence statements" (AGPL-3.0-only with `TRADEMARKS.md`; Rust dependencies must pass `deny.toml`; a Swift or binary dependency, or a new MPL-2.0 crate, needs its licence checked by hand) (verified 2026-12-26)
- [x] T012 [P] [US1] Change the License section of `crates/fond-core/README.md`, `crates/fond-domain/README.md` and `crates/fond-store/README.md` to `[AGPL-3.0-only](https://github.com/kafkade/fond/blob/main/LICENSE)` (verified 2026-12-26: also links the names policy)
- [x] T013 [P] [US1] In the Licensing section of `brand/brand-guidelines.md`, replace the sentence about trademark rights with a link to `TRADEMARKS.md`, keeping the font line (verified 2026-12-26)
- [x] T014 [P] [US1] In `ROADMAP.md`, add to Section 11, assumption A13, decision D16 and principle 6 a dated note that kafkade-core's licensing decision replaced the MIT choice on 2026-12-25 (linking it), keeping their text; remove "MIT license" from persona 1.7's switching trigger and "MIT +" from risk F7's mitigation; leave the scaffolding deliverable "LICENSE (MIT)" as history (FR-006, FR-009) (verified 2026-12-26: Section 11 note, A13 and D16 status, principle 6 note; persona 1.7 and F7 no longer name MIT; line 892 unchanged)
- [x] T015 [P] [US1] In `docs/due-diligence/substitution-dataset.md`, change only the Compatibility statement to "released as original work under fond's licence, AGPL-3.0-only"; leave the rest of the dated review as written (FR-009) (verified 2026-12-26: one bullet changed)

### Material from elsewhere

- [x] T016 [US1] Rewrite the prose of `apple/SampleData/recipes/chocolate-chip-cookies.cook`, `sourdough-bread.cook` and `thai-green-curry.cook` in fond's own words, following research R5: keep front matter (except `source:`), every ingredient with its name, quantity, unit and note, every cookware item, every timer with its name and duration, section headings, the number and order of steps, and where comments sit; keep "Total bulk fermentation" in the sourdough comment. Set `source:` to `Inspired by Stella Parks (Bravetart)`, `Inspired by Tartine Bakery` and `Inspired by Pailin Chongchitnant (Hot Thai Kitchen)` (D4, P2). Then copy each to `crates/fond-domain/tests/fixtures/` so both copies stay byte-identical (verified 2026-12-26: token structure identical to the originals, paragraph by paragraph (front matter equal except `source:`); the two copies of each sample byte-identical; `cargo test -p fond-domain -p fond-store` 597 passed)
- [x] T017 [P] [US1] Rewrite the prose of `crates/fond-domain/tests/fixtures/cilbir.cook`, `pasta-alla-norma.cook`, `mapo-tofu.cook` and `birria-tacos.cook` by the same rule (research R5), with `source:` set to `Inspired by Ottolenghi`, `Inspired by Marcella Hazan`, `Inspired by Serious Eats / J. Kenji López-Alt` and `Inspired by Rick Martínez (NYT Cooking)` (P1, P2) (verified 2026-12-26: token structure identical to the originals; `cargo test -p fond-domain -p fond-store` 597 passed)
- [x] T018 [P] [US1] Rewrite the prose of the inline Mapo Tofu (`TOFU`) in `crates/fond-store/tests/store_test.rs` and `SAMPLE_TOFU` in `crates/fond-store/tests/sqlite_fts5_spike.rs` by the same rule, set `source: Inspired by Serious Eats`, and update the asserted source literal at `crates/fond-store/tests/store_test.rs:721` to match (data-model.md "Material from elsewhere", Mapo Tofu inline row) (verified 2026-12-26: `cargo test -p fond-domain -p fond-store` 597 passed, including `search_filtered_by_source`)
- [x] T019 [US1] Update `THIRD_PARTY.md`: the introduction says fond is AGPL-3.0-only (see `LICENSE`, `TRADEMARKS.md`); the substitution entry says "Original work, AGPL-3.0-only"; and add every other row of data-model.md "Material from elsewhere": the fonts (SIL OFL 1.1, files alongside); the rewritten recipes and their inspirations; the recipes kept as fond's own; htmx (loaded from a CDN by the dormant web UI, not bundled); Spec Kit 1.5.0 with its MIT copyright and permission notice reproduced from the `v1.5.0` tag of github/spec-kit; and the agentkit preset with its MIT copyright and permission notice reproduced from kafkade/agentkit (FR-003; after T016 to T018) (verified 2026-12-26: Spec Kit's MIT notice copied from github/spec-kit at `v1.5.0`. **Deviation**: kafkade/agentkit has no licence file (GitHub reports none, and the checkout has none); its preset only declares MIT, so `THIRD_PARTY.md` states that, with no notice to reproduce (plan Revisions))

### Changelog

- [x] T020 [US1] Add a **Changed** entry under `## [Unreleased]` in `CHANGELOG.md`: fond is now under AGPL-3.0-only with a names policy (`TRADEMARKS.md`), following kafkade-core's licensing decision of 2026-12-25, effective on the date this change merges; releases before it (the CLI's GitHub releases up to v1.0.0, and `fond` 0.3.0, `fond-core`, `fond-domain` and `fond-store` 1.0.0 on crates.io) stay available under MIT; three sample recipes were rewritten in fond's own words, so choosing **Add Sample Recipes** again in a library that has the earlier samples adds the new ones beside them (P4) (FR-008) (verified 2026-12-26: dated 2026-12-26 (the maintainer updates it if the merge falls on another day); Markdown lint clean)

### Verification

- [x] T021 [US1] Run [quickstart](quickstart.md) §1 (packages), §3 (the scoped `MIT` search, whose only results must be the ones it lists) and §4 (sample and fixture copies identical; `source:` lines; `cargo test -p fond-domain -p fond-store`), and record each result as evidence on this task's line in `specs/005-licence-migration-runner/tasks.md` (FR-001, FR-003, FR-006, FR-009, SC-001, SC-003) (verified 2026-12-26: §1 11 × `AGPL-3.0-only`, `cmp` equal; §3 only the matches it lists (README's earlier-releases note; roadmap Section 11, A13, D16, principle 6 with notes, and the scaffolding line; `THIRD_PARTY.md`'s Spec Kit and agentkit entries); §4 the five sample/fixture pairs byte-identical, `source:` lines as P2, Adobo unchanged; `cargo test -p fond-domain -p fond-store` 597 passed)
- [x] T022 [US1] Run quickstart §2: the licence check passes with no warnings; with the `sqlcipher-src` exception removed from `deny.toml` it fails naming `sqlcipher-src`, `blessing` and `WTFPL`, then restore it (`git diff deny.toml` empty afterwards); the MPL-2.0 scan prints `MPL-2.0 crates checked: 11` and exits 0. Record the outputs on this task's line (FR-004, FR-005, SC-002) (verified 2026-12-26 with cargo-deny 0.22.2: `licenses ok`, no warnings; without the exception `licenses FAILED` naming `sqlcipher-src` 420.0.0 (`blessing`, `WTFPL`), restored byte-identical; MPL-2.0 scan (final version after review) `MPL-2.0 crates checked: 11`, exit 0)
- [x] T023 [US1] Check P4 once on the macOS app: in a temporary XCTest that is not committed, import the five samples from `main` (`git show main:apple/SampleData/recipes/<file>`) into a throwaway vault, then run Add Sample Recipes with the new bundle; expect five recipes after the first import and eight after the second, and no change when only reopening. Record the counts on this task's line and delete the temporary test (FR-010; plan Verification row FR-010 (P4)) (verified 2026-12-26 on macOS with a temporary, deleted XCTest: 5 recipes from `main`'s samples, still 5 after reopening, 8 after Add Sample Recipes)
- [x] T024 [US1] Run the full checks: `cargo fmt --all --check`, `cargo clippy -- -D warnings`, `cargo test`, `npx markdownlint-cli2 "**/*.md"`, and the `Fond` scheme tests on macOS and on the simulator from T001 (rebuild the XCFramework with `apple/build-xcframework.sh` first, and run `xcodegen generate`). Compare totals with T001's baseline: the same counts, and no file under `crates/*/src` or `apple/FondApp/Sources` changed (`git diff --stat`). Record the results on this task's line (FR-010) (verified 2026-12-26 after the review fixes: `cargo fmt --all --check` and `cargo clippy -- -D warnings` clean; `cargo test` 983 passed, 0 failed, 1 ignored (= T001); Markdown lint 0 issues; XCFramework rebuilt, `xcodegen generate`; `Fond` scheme macOS 148 tests, 1 skipped, 0 failed and iOS Simulator 148, 1 skipped, 0 failed (= T001); `git diff --stat` shows no file under `crates/*/src` or `apple/FondApp/Sources`. Also, from the review: all nine rewritten recipes build the same `fond-timeline` timeline as before (every node except its label), checked with a temporary, deleted test)

**Checkpoint**: User Story 1 is ready for the maintainer to review, commit and open as its own pull request

---

## Phase 4: User Story 2 - fond migrates with the shared runner (Priority: P1)

**Goal**: The CLI home and the app's vault migrate with kafkade-core's runner instead of `refinery`, with the SQL files
unchanged, rusqlite 0.44, and files from earlier builds carried over once

**Independent Test**: With User Story 1 merged, fond's required checks pass, including the Apple job's SQLCipher tests and
app tests; `refinery` is gone from the dependency tree; rusqlite is 0.44 only; a vault made by the build before the
change opens in the app with its recipes ([quickstart §6](quickstart.md#6-user-story-2-the-runner-after-user-story-1-merged))

**Design**: [plan, User Story 2](plan.md#user-story-2-the-runner), [contracts/open-and-migrate.md](contracts/open-and-migrate.md),
[data-model.md](data-model.md#migration-sets-user-story-2), research R11 to R18, decisions P5 to P9 (A for each)

### Baseline and legacy fixtures (before `refinery` goes)

- [x] T028 [US2] On `main` with User Story 1 merged, before any change, record the baseline in this task's evidence line: `cargo test` totals; `source apple/scripts/sqlcipher-env.sh && cargo test -p fond-store -p fond-ffi --features fond-store/sqlcipher,fond-ffi/sqlcipher` totals; and the `Fond` scheme's totals on macOS and on a new iOS Simulator only this work uses (deleted in T049) (verified 2026-12-26 on `main` fc55f17: `cargo test` 983 passed, 1 ignored; SQLCipher `fond-store` + `fond-ffi` 534 passed, 2 ignored; `Fond` scheme 148 tests, 1 skipped, 0 failures on macOS and on the new simulator "fond-005b iPhone" A961C4C3-C5E7-4FFF-AED1-CF8EF6CFBA4D (iOS 26.5); the iOS `Fond.app` built from `main` kept in /tmp for T049)
- [x] T029 [US2] Write temporary, `#[ignore]`d generator tests, one in a test module of `crates/fond-store/src/db.rs` (it can reach the private `migrations` runner) for the CLI files and one in `crates/fond-store/src/vault/tests.rs` for the vault files, that, with today's `refinery` code, write the legacy fixtures P8 chose into `crates/fond-store/tests/fixtures/legacy/`: `cli-v10.db` (through `FondDb::open`) and `cli-v7.db` (claimed as a CLI file, then `migrations::runner().set_target(Target::Version(7))`), `vault-plain-v3.db` and `vault-plain-v1.db` (a plain connection through the in-crate `init`, the second stopped at step 1), and, behind the `sqlcipher` feature, `vault-keyed-v3.db` (through `Vault::open_keyed` with the fixed test key `[0x5a; 32]`). Each holds a few made-up rows (a recipe, a note, a pantry item where the schema has them); every file is checkpointed to a single file with no `-wal`. Run it plain and with `--features sqlcipher` (after `source apple/scripts/sqlcipher-env.sh`), then check each file's old mark and history with `sqlite3` or a test (data-model.md "Old marks and old history"; P8) (verified 2026-12-26: generators `legacy_fixture_generator` in `db.rs` and `vault/tests.rs` run with `cargo test -p fond-store --lib legacy_fixture_generator -- --ignored --test-threads 1` and, after `source apple/scripts/sqlcipher-env.sh`, `cargo test -p fond-store --features sqlcipher --lib generate_keyed_vault_fixture -- --ignored` (3 passed); `sqlite3` shows `cli-v10.db` and `cli-v7.db` mark 1717791849 (`0x66636c69`), `user_version` 0, `refinery_schema_history` steps 1–10 and 1–7 with refinery's names; `vault-plain-v3.db` and `vault-plain-v1.db` mark 1718578788 (`0x666f6e64`), `vault_schema_history` 1–3 and 1; each one recipe, one note, one pantry item, `journal_mode` delete, no sidecars; the step-1 vault has no `sync_*` tables (V002's held in TEMP while writing, see the README); `vault-keyed-v3.db` is ciphertext from byte 0)
- [x] T030 [US2] Add `crates/fond-store/tests/fixtures/legacy/README.md` naming each file, its step, its old mark, the key of the keyed one, the commit it was made from, and the command; say the generator was removed with `refinery`, so the files can't be made again and mustn't be edited. Add `!crates/fond-store/tests/fixtures/legacy/*.db` to `.gitignore` after `*.db`, and to `.gitattributes` the fixtures as `binary` and `crates/fond-store/migrations/*.sql` and `crates/fond-store/vault-migrations/*.sql` as `text eol=lf` (research R13, R17). Then delete both generators (verified 2026-12-26: README written; `.gitignore` exception after `*.db` and `git status` lists the folder; `git check-attr` shows the fixtures `binary` and the migration files `text eol=lf` with no file shown modified; both generators deleted (`git diff` of `db.rs` and `vault/tests.rs` was empty before T032))

### Dependencies and sets

- [x] T031 [US2] In `Cargo.toml`, add `kafkade-store = { git = "https://github.com/kafkade/kafkade-core", tag = "v0.1.0", version = "0.1.0" }` under `[workspace.dependencies]` with a comment naming this spec, move `rusqlite` to `0.44` with the same features, and remove `refinery`; in `crates/fond-store/Cargo.toml` replace `refinery.workspace = true` with `kafkade-store.workspace = true`; run `cargo update -p rusqlite` and confirm `Cargo.lock` locks kafkade-core at `0ae85185`, `rusqlite` 0.44.0, `libsqlite3-sys` 0.41.0, `sqlcipher-src` 421.0.0, and no `refinery` (FR-011, FR-012; research R12) (verified 2026-12-26: `cargo update -p rusqlite` added kafkade-store v0.1.0 `?tag=v0.1.0#0ae85185`, rusqlite 0.43.0 → 0.44.0, libsqlite3-sys 0.40.0 → 0.41.0, sqlcipher-src 420 → 421.0.0 (and 422.0.0 only through `sqlite-wasm-rs` 0.7.1), and removed refinery, refinery-core and refinery-macros)
- [x] T032 [P] [US2] In `crates/fond-store/src/db.rs`, replace `embed_migrations!` with `pub static CLI_MIGRATIONS: kafkade_store::MigrationSet`, named `fond-cli`, listing the 10 files of `crates/fond-store/migrations/` in order with `include_str!`, each `Migration.step` its `V` number and `Migration.name` the part after `__` (data-model.md "Migration sets", `Migration set.Name`, `Migration.Step`, `Migration.Name`; FR-013) (verified 2026-12-26: `CLI_STEPS` and `CLI_MIGRATIONS` (`fond-cli`) in `db.rs`, steps 1–10 with refinery's names)
- [x] T033 [P] [US2] In `crates/fond-store/src/vault/mod.rs`, replace the `migrations` module and `MIGRATION_TABLE` with `pub static VAULT_MIGRATIONS: kafkade_store::MigrationSet`, named `fond-vault`, listing the 3 files of `crates/fond-store/vault-migrations/` the same way (data-model.md "Migration sets"; FR-013); export both sets from `crates/fond-store/src/lib.rs` (verified 2026-12-26: `VAULT_STEPS` and `VAULT_MIGRATIONS` (`fond-vault`) in `vault/mod.rs`; `lib.rs` exports both sets (`CLI_MIGRATIONS` through `pub use db::*`))
- [x] T034 [US2] Write `crates/fond-store/tests/migration_sets.rs` with the fingerprint test: one committed constant per set with the values in research R13, compared with `fingerprints()`; a missing, extra or different entry fails naming the set and step (data-model.md "Fingerprint list"; FR-018) (verified 2026-12-26: `released_steps_never_change` and `both_sets_are_valid` pass; values are research R13's)

### Opening, carrying over and errors

- [x] T035 [US2] Add the temporary module `crates/fond-store/src/legacy.rs` (marked for removal once no file from before the change can exist): the old marks, old history tables and each set's own first table from data-model.md "Old marks and old history", and one read-only predicate that, given a connection, a set's steps and its kind, returns whether the file is a legacy file for that set, in range at k or ahead, reading in the caller's snapshot (data-model.md "Old marks and old history", the predicate; P5) (verified 2026-12-26: `crates/fond-store/src/legacy.rs` (`is_old_empty`, `step`), marked temporary; the shared open order is in the new `crates/fond-store/src/migration.rs` (`open_and_migrate`), used by both kinds)
- [x] T036 [US2] Map `kafkade_store::StoreError` to fond's `StoreError` in `crates/fond-store/src/error.rs` per the [errors table](contracts/open-and-migrate.md#errors), with the vault's `Ahead` as `UnsupportedVaultFormat { found: "step N" }` and the CLI's as `Migration` (P7); messages name the set, step and step name only (FR-016) (verified 2026-12-26: `StoreError::from_runner(kind, error)` in `error.rs`; `StepFailed` uses the runner's message (set, step, name) without its cause)
- [x] T037 [US2] Rewrite `FondDb`'s open path in `crates/fond-store/src/db.rs` to the [order on open](contracts/open-and-migrate.md#order-on-open) for the CLI kind: foreign keys on; one read snapshot of the runner's `progress`, the old mark and the legacy predicate; refuse with `NotAVault` (unchanged file) per data-model.md "Opening"; for a keyed file turn checkpoint-on-close back on only once accepted; with a 5-second lock wait restored afterwards, clear this kind's old mark on an empty file in one `BEGIN IMMEDIATE` transaction (P6), or carry a legacy file over in one `BEGIN IMMEDIATE` transaction (read again; if already carried over, commit and go on; clear the old mark, `adopt` at k, drop `refinery_schema_history`, commit; roll back on any error); then `CLI_MIGRATIONS.migrate`; only then `journal_mode = WAL` (FR-014, FR-015; research R14, R16) (verified 2026-12-26: `FondDb::init` calls `migration::open_and_migrate(Kind::Cli)` then sets WAL; `open_keyed` no longer turns checkpoint-on-close off before the check)
- [x] T038 [US2] Rewrite `Vault`'s open path in `crates/fond-store/src/vault/mod.rs` the same way for the vault kind: `vault_meta` checked in the snapshot as today (unknown format `NotAVault`, newer `format_version` `UnsupportedVaultFormat`), `vault_schema_history` dropped on carry-over, then `VAULT_MIGRATIONS.migrate`, then WAL, `synchronous = NORMAL`, and the projection authorizer; the in-crate test vault uses the same path. Remove `claim_format`, `Format`, `is_vault`, `decide`, `snapshot` and the old mark constants, except where `crates/fond-store/src/legacy.rs` reads the old marks (FR-014, FR-015; spec D5; research R14) (verified 2026-12-26: `vault::init` calls `open_and_migrate(Kind::Vault)` then WAL and `synchronous = NORMAL`; `check_meta` keeps the `vault_meta` checks; `claim_format`, `Format`, `is_vault`, `decide`, `snapshot`, `check_format`, `in_txn` and the old mark constants removed (the old marks now live in `legacy.rs`))
- [x] T039 [US2] Build and run `cargo test -p fond-store` and the SQLCipher tests; expect only the tests that check the old claim to fail (research R12), and list them in this task's evidence line (verified 2026-12-26: only the four format-guard tests in `vault/tests.rs` failed, by not compiling (they call the removed `check_format`, `claim_format`, `is_vault`, `Format`): `cli_and_vault_schemas_refuse_each_other`, `an_empty_file_is_claimed_by_the_first_opener`, `a_claim_waits_for_a_concurrent_migration_instead_of_racing_it`, `reopening_writes_no_ops`; with them compiled out, `cargo test -p fond-store` all passed (lib 305) and SQLCipher 530 passed, 0 failed (534 less those four))

### Tests

- [x] T040 [US2] Rewrite the format-guard tests in `crates/fond-store/src/vault/tests.rs` (`cli_and_vault_schemas_refuse_each_other`, `an_empty_file_is_claimed_by_the_first_opener`, `a_claim_waits_for_a_concurrent_migration_instead_of_racing_it`) for the runner's marks: each kind refuses the other's file unchanged; a new file is marked `fond-vault` or `fond-cli`; an unknown mark is refused; an opener that loses the race on a new file gets `NotAVault` and nothing is written; `reopening_writes_no_ops` still passes (FR-015, FR-017) (verified 2026-12-26: rewritten as `cli_and_vault_schemas_refuse_each_other`, `an_empty_file_is_marked_by_the_first_opener`, `an_opener_that_loses_the_race_for_a_new_file_writes_nothing` and `reopening_writes_no_ops`; 61 vault tests pass)
- [x] T041 [US2] Add carry-over tests to `crates/fond-store/tests/migration_sets.rs`, each on a private copy of a fixture: `cli-v10.db`, `cli-v7.db`, `vault-plain-v3.db` and `vault-plain-v1.db` are carried over once at their own step, keep their rows, end at the set's last step with the runner's mark and without the old history, and a second open changes nothing; `cli-v10.db` with its mark cleared to 0 (a home from before #227) is carried over too; behind the `sqlcipher` feature, `vault-keyed-v3.db` opens through `Vault::open_keyed` with its key and keeps its recipe (FR-014, FR-017; SC-004 scenarios 2 and 3) (verified 2026-12-26: the plain-file tests are in the new in-crate `crates/fond-store/src/migration/tests.rs`, because opening a plain vault needs the private `vault::init`; the keyed vault test (`a_keyed_vault_from_an_earlier_build_opens_with_its_recipe`, opened twice) is in `tests/migration_sets.rs`; all pass)
- [x] T042 [US2] Add refusal tests to `crates/fond-store/tests/migration_sets.rs`, each asserting the schema, rows and header values unchanged and, for rollback-journal copies, identical bytes and no `-wal` or `-shm`: each kind's fixture opened as the other kind; a history past the last step (`UnsupportedVaultFormat` for the vault, a migration error for the CLI, P7); a gapped history; a history with another set's names; an unmarked file with tables and no history; the other kind's old mark on an empty file (FR-015, FR-016; SC-004 scenario 5) (verified 2026-12-26: in `src/migration/tests.rs` (`each_kind_refuses_the_other_kinds_files_unchanged`, `a_history_past_the_last_step_is_refused_unchanged`, `files_that_are_not_legacy_files_are_refused_unchanged`, `an_empty_file_with_the_other_kinds_old_mark_is_refused_unchanged`), checking identical bytes and no `-wal`, `-shm` or `-journal`; the keyed vault opened as a CLI home in `tests/migration_sets.rs`, also as a WAL-mode copy with a pending write, whose main file and `-wal` bytes stay identical (checked to fail if checkpoint-on-close is turned back on before the check); all pass)
- [x] T043 [US2] Add the remaining tests to `crates/fond-store/tests/migration_sets.rs` and, where they need private functions, `crates/fond-store/src/vault/tests.rs`: an empty file with this kind's old mark is cleared and migrated (P6); a vault opener and a CLI opener racing on one new file, one wins (scenario 6); four openers on one copy of `cli-v10.db` all succeed and it is carried over once; a carry-over made to fail after dropping the history leaves the file exactly as it was; an empty `vault_schema_history` or `refinery_schema_history` added to a carried-over file is ignored (P9); a vault marked for this set but past step 3 is `UnsupportedVaultFormat` (FR-014, FR-015, FR-017) (verified 2026-12-26: in `src/migration/tests.rs` (the failure after the drop is injected with a test-only flag in `migration.rs`); the 13 tests in that module passed 10 runs out of 10; after the code review, two more for an older build's unfinished start (P6 widened, plan Revisions), checked to fail under the old rule)
- [x] T044 [US2] Check the fingerprint guard (FR-018): add one space to `crates/fond-store/migrations/V001__initial_schema.sql`, run `cargo test -p fond-store --test migration_sets`, expect a failure naming step 1 of `fond-cli`, undo; the same for `crates/fond-store/vault-migrations/V001__vault_format_v1.sql` and `fond-vault`; `git diff --stat -- crates/fond-store/migrations crates/fond-store/vault-migrations` is empty afterwards (verified 2026-12-26: `cargo test -p fond-store --test migration_sets` failed with "fond-cli step 1: its SQL changed; released steps never change, add a new step", then "fond-vault step 1: …"; both undone; `git diff --stat` of both folders empty)

### Sources, documents and changelog

- [x] T045 [P] [US2] Add the `[sources]` section to `deny.toml` exactly as [contracts/licence-check.md](contracts/licence-check.md) shows (with `required-git-spec = "tag"`) and update its header comment; in `.github/workflows/validate.yml` change the `rust` job's licence step to `check licenses sources` and its name to "Licences and sources of shipped dependencies", with no job added or renamed; check `actionlint` and `cargo deny --manifest-path crates/fond-ffi/Cargo.toml --locked check licenses sources` (FR-011; D3) (verified 2026-12-26: `actionlint .github/workflows/validate.yml` clean; cargo-deny 0.22.2 `cargo deny --manifest-path crates/fond-ffi/Cargo.toml --locked check licenses sources` printed `licenses ok, sources ok`, exit 0; no job added or renamed)
- [x] T046 [P] [US2] Update every current description of `refinery` to the runner (research R18): in `AGENTS.md` the `fond-store` line, the Database migrations rule (kafkade-core's runner, with an explicit list of steps and fingerprints; released steps never change) and the persisted-formats paragraph; `docs/vault-format-v1.md` "Opening" (the runner's marks `fond-vault` and `fond-cli` in `application_id`, `user_version` as the step, no history table, carried-over vaults, and that older builds can't open a carried-over vault); `crates/fond-store/README.md`; `docs/book/src/data-model.md`; and in `ROADMAP.md` the `Migration` entity row, the Migrations technology row, and D4 as history with a dated note (FR-019, FR-020) (verified 2026-12-26: all listed files updated; `docs/vault-format-v1.md` "Opening" describes the marks, `user_version`, no history table, carried-over vaults and that earlier builds can't open them)
- [x] T047 [P] [US2] Add a **Changed** entry under `## [Unreleased]` in `CHANGELOG.md`: fond's CLI home and the app's library now migrate with kafkade-core's shared runner, and SQLite comes from rusqlite 0.44 (SQLCipher 4.21); databases made by earlier builds are carried over once on first open, and afterwards earlier builds can't open them; backups and exports move between builds both ways (FR-020) (verified 2026-12-26: one **Changed** entry added under `## [Unreleased]`)

### Verification

- [x] T048 [US2] Run [quickstart §6](quickstart.md#6-user-story-2-the-runner-after-user-story-1-merged) 1 to 4 and 6, and record each result on this task's line: `cargo tree` (no `refinery`, rusqlite 0.44 only, `sqlcipher-src` 421 in the shipped graph), `cargo deny … check licenses sources`, the unchanged migration files, plain and SQLCipher tests compared with T028 (the same counts plus the new tests), fmt, both clippy runs, Markdown lint, and the `refinery` search (FR-011 to FR-020, SC-004, SC-005) (verified 2026-12-26: (1) `cargo tree --workspace --all-features -i refinery` reports no such package; `-i rusqlite` shows v0.44.0 only; `fond-ffi --features sqlcipher` depends on sqlcipher-src 421.0.0, and 422 isn't in its graph; `cargo deny … check licenses sources` ok; (2) no change to either migrations folder against `main`, fingerprint test passes; (3) after the review's fixes, `cargo test -p fond-store` lib 324 passed (305 + 4 rewritten + 15 new) and `migration_sets` 2 (6 with `sqlcipher`); SQLCipher `fond-store` + `fond-ffi` 555 passed, 2 ignored (534 + 15 + 6); (4) `cargo fmt --all --check` ok, `cargo clippy -- -D warnings` ok, SQLCipher clippy `--all-targets` ok, `cargo test` 1000 passed, 1 ignored (983 + 17), devtool `cargo clippy`/`cargo test -p fond -p fond-web -p fond-voice` ok, 219 passed; `npx markdownlint-cli2 "**/*.md"` 0 issues in 148 files; (6) `git grep -nIi refinery` over the listed documents finds only the roadmap's history and the carry-over description)
- [x] T049 [US2] Rebuild the XCFramework (`apple/build-xcframework.sh`) and `xcodegen generate`; run the `Fond` scheme's tests on macOS and on the simulator from T028 and compare with T028; then, on that simulator, install the app built from the commit before this change, create a library with a recipe, install this build over it, and check the library opens with its recipe (quickstart §6.5); delete the simulator afterwards and record the results (FR-021, SC-004) (verified 2026-12-26: `apple/build-xcframework.sh` and `xcodegen generate` ok; `Fond` scheme 148 tests, 1 skipped, 0 failures on macOS and on simulator A961C4C3-C5E7-4FFF-AED1-CF8EF6CFBA4D, the same as T028, `AppStorageEngineTests` passing; the simulator is deleted. Installing `main`'s app, creating a library and installing this build over it wasn't done. The vault key needs the Keychain entitlement (unsigned simulator builds get `-34018`) and user presence, and this work has no way to tap through onboarding on a simulator. The maintainer waived this check on 2026-12-26: there is no real-world data to migrate (plan Approval). The same path is covered in Rust by `vault-keyed-v3.db`, made by `main`'s `Vault::open_keyed`, including a WAL-mode copy)

**Checkpoint**: User Story 2 is ready for the maintainer to review, commit and open as its own pull request

---

## Phase 5: Polish & Cross-Cutting Concerns

- [x] T025 Fill the Verification table in `specs/005-licence-migration-runner/plan.md` for FR-001 to FR-010 and SC-001 to SC-003 with each command, result and evidence from T021 to T024; leave the User Story 2 rows Deferred (verified 2026-12-26: User Story 1 rows filled; User Story 2 rows Deferred)
- [x] T026 Draft the pull request description for the maintainer (not opened by an agent), using `.github/pull_request_template.md`: the licence change, the `deny.toml` check, the workflow change (one step in the `rust` job and the `plan-ci.sh` line; the required `CI` check and `kafkade/github-infra` unchanged), that `deny.toml`'s graph matches `apple/build-xcframework.sh`, the rewritten recipes and P4, and the independent review (`gpt-6.2-sol`, five rounds) (verified 2026-12-26: drafted from `.github/pull_request_template.md`, given to the maintainer; not opened by an agent)
- [x] T027 Delete the iOS Simulator created in T001 and any temporary files outside the repository; confirm `git status` shows only this story's files (verified 2026-12-26: simulator 17174A92-F1BF-4D63-B74D-553EA8936BD9 deleted; temporary files under /tmp removed; `git status` shows 29 changed files, `TRADEMARKS.md`, `deny.toml` and this spec only)
- [x] T050 Fill the User Story 2 rows of the Verification table in `specs/005-licence-migration-runner/plan.md` (FR-011 to FR-021, SC-004, SC-005; SC-006 stays pending until the maintainer runs kafkade-core's version check after merging) with each command, result and evidence from T039 to T049 (verified 2026-12-26: FR-011 to FR-020 and SC-005 Pass, SC-004 Pass (§6.5 waived by the maintainer, T049), FR-021 and SC-006 Pending)
- [x] T051 Draft the User Story 2 pull request description for the maintainer (not opened by an agent), using `.github/pull_request_template.md`: the runner and rusqlite 0.44, the two sets, the carry-over and refusals, the persisted change (older builds can't open a carried-over file), the `[sources]` section and the renamed licence step (the required `CI` check and `kafkade/github-infra` unchanged), and kafkade-core spec 003's tasks T037 to T042 (verified 2026-12-26: drafted from `.github/pull_request_template.md` in the session folder and given to the maintainer; not opened by an agent)
- [x] T052 Delete temporary files outside the repository; confirm `git status` shows only User Story 2's files, and no fixture generator left in `crates/fond-store/src/db.rs` or `crates/fond-store/src/vault/tests.rs` (verified 2026-12-26: `/tmp/f005b-*` (derived data, logs, the saved `main` app, cargo-deny binary) removed, simulator deleted in T049; `git status` shows only this story's files (24 modified, 6 new paths); no fixture generator or temporary gate left in `db.rs` or `vault/tests.rs`)

---

## Dependencies & Execution Order

```text
T001, T002 → T003 → T005 → T006 ─┐
            T004 ────────────────┤
T007, T008 ──────────────────────┤
T009–T015 ───────────────────────┼→ T020 → T021, T022, T023 → T024 → T025 → T026 → T027
T016 ─┐                          │
T017 ─┼→ T019 ───────────────────┘
T018 ─┘
```

- **T003** comes before **T005**: with fond's crates still MIT, the check warns that `AGPL-3.0-only` isn't used.
- **T019** follows the recipe rewrites, since it lists their new credits.
- **T024** comes after every file change, because rewritten samples change what the app bundles.
- **User Story 2** depends on User Story 1 having merged (spec FR-010). Its order:

```text
T028 → T029 → T030 → T031 → T032, T033 → T034 ─┐
                             T035, T036 → T037, T038 → T039 → T040 → T041, T042, T043 → T044 ─┼→ T048 → T049 → T050 → T051 → T052
                             T045, T046, T047 ────────────────────────────────────────────────┘
```

- **T029** runs before **T031**: the fixtures must be written by `refinery`, before it is removed.
- **T037** and **T038** touch different files but share `legacy.rs` (T035) and the error mapping (T036).
- **T041** to **T043** all add to `migration_sets.rs`, so they run in order.

## Parallel Opportunities

```text
After T003:   T004 | T007 | T008 | T009 | T010 | T011 | T012 | T013 | T014 | T015 | T016 | T017 | T018
After T020:   T021 | T022 | T023
After T031:   T032 | T033 | T045 | T046 | T047
```

## Implementation Strategy

1. **Setup and foundation** (T001 to T004): baseline, tool, licence file, packages, names policy.
2. **The check** (T005 to T008), then **statements** (T009 to T015), **material from elsewhere** (T016 to T019) and the
   **changelog** (T020).
3. **Verify** (T021 to T024), then **polish** (T025 to T027). The maintainer reviews, commits and opens the pull request.
4. **User Story 2** (T028 to T052): baseline and legacy fixtures while `refinery` is still there; dependencies and sets;
   opening, carry-over and errors; tests; sources, documents and changelog; verification including the app on a vault from
   the build before; then polish. The maintainer reviews, commits and opens it as its own pull request.

## Completion rules

- Tick a task only after its check passes, and note the evidence on the task line.
- If the implementation contradicts the plan, stop and propose a revision for the plan's Revisions section instead of
  changing the design silently.
- Follow the repository's Git policy: agents leave every change uncommitted.

## Phase 6: Verification and documentation

- [x] TV01 Fill the Verification table with each command, result, and evidence in `specs/005-licence-migration-runner/plan.md` (done by T025) (verified 2026-12-26: by T025)
- [x] TV02 Update directly related documentation and the changelog's Unreleased section in `CHANGELOG.md` (done by T009 to T015 and T020) (verified 2026-12-26: by T009 to T015 and T020)
- [x] TV03 Update the release contract or issue checklists only as far as the evidence supports, and only with maintainer authorization: kafkade-core's tasks T035 and T036 belong to kafkade-core and are ticked there by its maintainer (verified 2026-12-26: nothing updated; kafkade-core's T035 and T036 are ticked there by its maintainer, and no fond issue or release-contract line depends on this story)
- [x] TV04 Fill the plan's Verification table for User Story 2 (done by T050) (verified 2026-12-26: by T050)
- [x] TV05 Update directly related documentation and the changelog's Unreleased section for User Story 2 (done by T046, T047) (verified 2026-12-26: by T046 and T047)
- [x] TV06 Update the release contract or issue checklists only as far as the evidence supports, and only with maintainer authorization: kafkade-core's tasks T037 to T042 belong to kafkade-core (verified 2026-12-26: nothing updated; kafkade-core's T037 to T042 are ticked there by its maintainer, and no fond issue or release-contract line depends on this story)
