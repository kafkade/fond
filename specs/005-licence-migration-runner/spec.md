# Feature Specification: The common licence, then kafkade-core's migration runner

**Feature Branch**: to be created by the maintainer (spec directory `specs/005-licence-migration-runner`)

**Created**: 2026-12-26

**Status**: Accepted

**Input**: User description: "Move fond to the common licence, then adopt kafkade-core's migration runner. This is
fond's short spec required by kafkade-core spec 003, decision D4. Scope, in this order: 1. Licence (kafkade-core
FR-022): MIT to AGPL-3.0-only plus the names policy, following 'Changing an app', merged as its own pull request before
anything else here. 2. Adoption, after kafkade-core v0.1.0 is released and toku's adoption has merged: kafkade-store from
the v0.1.0 tag, rusqlite 0.44, refinery removed, the fond-cli (10 steps) and fond-vault (3 steps) sets as explicit
lists, carrying over libraries once (D3) from both refinery_schema_history and vault_schema_history, the fingerprint
test (D2), and docs naming the runner, including what fond's own format documents say about vault migrations. Keep
this part provisional. Open decisions: how fond enforces kafkade-core FR-023 without a deny.toml, and how fond checks
dependency licences. fond is paused on everything except security fixes and this work."

This spec covers only fond's own changes. The runner, its behaviour and its decisions belong to kafkade-core, and this
spec links to them rather than repeating them:

- [kafkade-core spec 003](https://github.com/kafkade/kafkade-core/blob/main/specs/003-store-migration-runner/spec.md)
  (the runner, FR-001 to FR-023, decisions D1 to D4), and its
  [data model](https://github.com/kafkade/kafkade-core/blob/main/specs/003-store-migration-runner/data-model.md) (how
  the runner marks a database)
- [its plan](https://github.com/kafkade/kafkade-core/blob/main/specs/003-store-migration-runner/plan.md) and
  [tasks T035 to T043](https://github.com/kafkade/kafkade-core/blob/main/specs/003-store-migration-runner/tasks.md)
  (fond's part)
- [what fond and toku change](https://github.com/kafkade/kafkade-core/blob/main/specs/003-store-migration-runner/contracts/app-adoption.md)
  (the adoption contract, cited below as "the contract")
- [Changing an app](https://github.com/kafkade/kafkade-core/blob/main/docs/licensing.md#changing-an-app) in
  kafkade-core's licensing decision, and its [names policy](https://github.com/kafkade/kafkade-core/blob/main/TRADEMARKS.md)
- toku's sibling spec, `toku/specs/003-licence-migration-runner/spec.md`, which makes the same changes in toku first

Nothing here is built. A requirement that rests on an open decision names it, such as (D1).

**User Story 2 is provisional.** toku adopts the runner first. What toku learns may change this part before it is
planned, so it is re-read against toku's merged change before `/speckit-plan` covers it.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - fond is under the common licence (Priority: P1)

Anyone who reads fond's repository, or receives a build, sees one licence, AGPL-3.0-only, and a names policy that keeps
"fond" and its icon for kafkade's own builds. Data, fonts and recipes that came from elsewhere keep their own terms or
are replaced, and every dependency the iPhone and Mac app ships allows the new licence.

**Why this priority**: kafkade-core requires it before fond installs any shared package (kafkade-core FR-022), so User
Story 2 can't merge without it. It merges as its own pull request, first.

**Independent Test**: In a checkout with only this story's change, every package reports AGPL-3.0-only, the licence
check passes on the dependencies the app ships, and no current document still says fond is MIT.

**Acceptance Scenarios**:

1. **Given** the workspace, **When** each package's licence is read, **Then** every one says AGPL-3.0-only, and the
   repository's licence file is the AGPL-3.0 text.
2. **Given** the dependencies the iPhone and Mac app ships, **When** the licence check runs, **Then** it passes, and any
   licence it had to allow beyond the usual permissive ones is allowed as D1 decides.
3. **Given** the README, contribution guide, agent instructions, crate READMEs, brand guidelines, third-party list and
   roadmap, **When** someone reads what licence fond uses, **Then** each says AGPL-3.0-only and points to the names
   policy, and none still says MIT.
4. **Given** the sample recipes bundled with the app, **When** someone reads where each came from, **Then** the
   third-party list names its origin and terms, and none follows a published source's wording unless D4 allows it.
5. **Given** the changelog, **When** someone reads `Unreleased`, **Then** it notes the change of licence and its date,
   and that versions released before it stay available under MIT.
6. **Given** a pull request that adds a dependency whose licence isn't allowed, **When** its required checks run,
   **Then** they fail and name the dependency and its licence (D2).

---

### User Story 2 - fond migrates with the shared runner (Priority: P1, provisional)

The CLI's database and the app's vault bring themselves up to date with kafkade-core's runner instead of `refinery`.
Their 10 and 3 migration steps don't change. Databases made by earlier builds, including the owner's vault and CLI
homes from the released CLI, open as before, and the SQLite library moves to the version every other app uses.

**Why this priority**: It's what kafkade-core spec 003 asks of fond, and fond is paused on everything else until it's
done.

**Independent Test**: With kafkade-core v0.1.0 released, toku's adoption merged and User Story 1 merged, fond's required
checks pass, including the Apple job's SQLCipher app build and tests, `refinery` no longer appears in fond's
dependencies, and the SQLite library is version 0.44 only.

**Acceptance Scenarios**:

1. **Given** an empty vault file, **When** the app opens it, **Then** all 3 steps run and the vault is marked as a
   `fond-vault` file at step 3. The same holds for an empty CLI database, with `fond-cli` and 10 steps.
2. **Given** a vault made by an earlier build, with `vault_schema_history` at step 3 and fond's own file mark, **When**
   the new build opens it, **Then** it is carried over once: its tables and rows are unchanged, it is marked at step 3,
   and the old history is gone. Opening it again changes nothing.
3. **Given** a CLI database made by an earlier build, with `refinery_schema_history` at step 10, **When** the new build
   opens it, **Then** it is carried over the same way. This holds whether or not the file has fond's own file mark,
   because CLI homes made before the vault existed have none.
4. **Given** a database carried over at a lower step, **When** the new build opens it, **Then** only the later steps run.
5. **Given** a database whose old history is past the last step, or that belongs to the other set, **When** the new
   build opens it, **Then** it is refused and left exactly as it was. A vault is never migrated as a CLI database, and a
   CLI database never as a vault.
6. **Given** a vault opener and a CLI opener racing on the same new, empty file, **When** both open it, **Then** one
   migrates it and the other is refused, as today.
7. **Given** a released migration file edited by one character, **When** the tests run, **Then** the fingerprint test
   fails and names the step (kafkade-core D2).
8. **Given** the agent instructions, the vault format document and the other current docs, **When** a contributor reads
   how migrations work, **Then** they name the runner, and nothing current still says `refinery`.

### Edge Cases

- **A dependency's licence isn't on the allow-list.** The current finding is `sqlcipher-src`, the SQLite build inside
  the app, which declares `MIT AND BSD-3-Clause AND blessing AND WTFPL`, the same crate toku has. Both extra
  terms are public-domain style and compatible with the AGPL. It is allowed as D1 decides, never by turning the check
  off.
- **MPL-2.0 in the shipped app.** `uniffi`, which builds the Swift bridge, is MPL-2.0. MPL-2.0 may be combined with the
  AGPL unless a file says "Incompatible With Secondary Licenses"; none of the MPL-2.0 crates fond uses says so.
- **Licences only the CLI or dormant crates use,** such as `terminfo` (WTFPL) and `webpki-root-certs`
  (CDLA-Permissive-2.0). Outside the shipped graph, they matter only if D2 extends the check to the whole workspace.
- **A sample recipe close to a published one.** Four of the five bundled samples name a source, three of them published
  authors. Ingredient lists are facts; a method in the author's own words is not. Handled as D4 decides.
- **fond's file mark and the runner's mark use the same header field.** Today fond writes its own mark ("fond" for a
  vault, "fcli" for a CLI home) before migrating. The runner refuses any marked file that isn't its own set, and
  carries over only unmarked files. Handled as D5 decides.
- **A database carried over and then opened by an older build.** Neither set's first step can run twice, because both
  create tables without "if not exists", so an older build fails at step 1. Planning confirms that it leaves the file
  as it was, or with at most an empty history table, and never resets or deletes it.
- **The app stops during the carry-over.** On the next start the database is either still in its old state, and is
  carried over again, or fully carried over.
- **An encrypted vault or CLI home.** The app unlocks it before the carry-over or the runner sees it, as today.
- **A snapshot restore or an open-export import.** Both build a fresh vault through the migrations and copy rows in.
  They don't read either history table, so they work the same on the new build.

## Requirements *(mandatory)*

### Functional Requirements

#### Licence (User Story 1, its own pull request)

- **FR-001**: Every fond package MUST declare `AGPL-3.0-only`, and the repository's licence file MUST be the AGPL-3.0
  text (kafkade-core FR-022).
- **FR-002**: fond MUST add a names policy as `TRADEMARKS.md`, adapted from kafkade-core's, covering "fond", its mark,
  wordmark, lockups and app icon. The brand guidelines' licensing section MUST link it.
- **FR-003**: The list of material from elsewhere (see Current behavior) MUST be checked in planning, and each item MUST
  keep its own terms, be shown to be fond's own work, or be replaced (D4). `THIRD_PARTY.md` MUST say fond is
  AGPL-3.0-only and list every item with its terms.
- **FR-004**: The licence check MUST allow `AGPL-3.0-only` and every licence the shipped dependencies use, and MUST
  pass. A licence outside the usual permissive set MUST be allowed as D1 decides.
- **FR-005**: The licence check MUST run as D2 decides, so that a later dependency with a disallowed licence fails a
  required check.
- **FR-006**: The README, `CONTRIBUTING.md`, the License line in `AGENTS.md`, the READMEs of `fond-core`, `fond-domain`
  and `fond-store`, the brand guidelines, `THIRD_PARTY.md`, the substitution dataset's licence note, and the licence
  decision in `ROADMAP.md` MUST say AGPL-3.0-only and link the names policy. The roadmap's MIT decision (Section 11,
  assumption A13 and principle 6) MUST be marked as replaced on 2026-12-25, linking kafkade-core's licensing decision.
- **FR-007**: The contribution guide and README MUST say that outside code isn't accepted until there's a rule for it,
  as kafkade-core's licensing decision says, instead of "Contributions welcome".
- **FR-008**: The changelog MUST note the change and its date under `Unreleased`, and that versions released before it
  stay available under MIT: the CLI's GitHub releases up to v1.0.0, and the crates on crates.io (`fond` 0.3.0,
  `fond-core`, `fond-domain` and `fond-store` 1.0.0).
- **FR-009**: Records of the past MUST stay as written: ADRs, spikes, due-diligence reviews, earlier specs and released
  changelog entries.
- **FR-010**: This story MUST change no code behaviour and no stored data, and MUST merge before any part of User Story 2.

#### Adoption (User Story 2, provisional, after kafkade-core v0.1.0 and toku's adoption)

- **FR-011**: fond MUST install `kafkade-store` from the `v0.1.0` tag, as kafkade-core's
  [conventions](https://github.com/kafkade/kafkade-core/blob/main/docs/conventions.md#using-a-release-in-an-app) show,
  and allow only kafkade-core as a source from GitHub, enforced as D3 decides (kafkade-core FR-023).
- **FR-012**: fond MUST move the SQLite library to 0.44 and no longer depend on `refinery` (kafkade-core FR-016). The app
  MUST keep its SQLCipher build: Apple's CommonCrypto, no OpenSSL, and SQLite defined in the app with no system
  `libsqlite3` loaded, as CI checks today.
- **FR-013**: The migration sets MUST be explicit lists named `fond-cli` (10 steps, `crates/fond-store/migrations`) and
  `fond-vault` (3 steps, `crates/fond-store/vault-migrations`), keeping `refinery`'s step numbers. The migration files
  MUST NOT change (kafkade-core FR-015). The names never change once released.
- **FR-014**: Both sets MUST carry over a database made by an earlier build once, as section 4 of the contract and
  kafkade-core D3 say: a CLI database with `refinery_schema_history`, or a vault with `vault_schema_history`, with or
  without fond's own file mark, recorded at its highest step with the old history removed, then migrated. fond's own
  mark is handled as D5 decides. An interrupted carry-over MUST be repeatable on the next open. Anything else is
  refused, never reset or replaced. The code MUST be marked as temporary. **Withdrawn on 2026-12-26** by the maintainer
  ("remove the refinery carry-over in fond and toku"): no kafkade app has real-world data, so nothing needs carrying
  over. A file from an earlier build is now refused like anything else, never written, reset or replaced
  ([plan Revisions](plan.md#revisions)).
- **FR-015**: A vault MUST never be migrated as a CLI database, nor the reverse, and two openers racing on one new file
  MUST NOT both migrate it, as `docs/vault-format-v1.md` promises today (D5).
- **FR-016**: The runner's failures MUST map to fond's existing storage errors (a CLI database or another set's file as
  "not a vault", a newer vault as "unsupported format", a failed step as a migration error) without exposing contents.
  The errors the app sees over the FFI MUST keep their kinds.
- **FR-017**: Tests MUST show, for both sets, that a database made as `refinery` did is carried over with its tables and
  rows and ends without the old history, including a CLI home without fond's mark; that one past the last step is
  refused unchanged; and that the existing vault and CLI separation tests pass with the runner. **Amended on
  2026-12-26** with FR-014: the tests now show that a database made as `refinery` did is refused unchanged.
- **FR-018**: A fingerprint test MUST cover both sets' released steps, as kafkade-core D2 decides, and MUST fail when a
  released migration file changes.
- **FR-019**: Every current description of `refinery` MUST name the runner instead: `AGENTS.md` (architecture,
  conventions and the persisted-formats paragraph), the `fond-store` README, the data model page of the docs book,
  `ROADMAP.md`'s current rows, and the changelog under `Unreleased`. `docs/vault-format-v1.md` MUST describe how the
  vault records its migrations and its file mark after the change, and that a carried-over vault can't be opened by an
  older build. ADRs and spikes stay as history.
- **FR-020**: The vault's `format_version` MUST stay 1: no table, field, op, snapshot or export changes. Release notes
  MUST call out that older builds can't open a carried-over vault or CLI home. (Since 2026-12-26 nothing is carried
  over: release notes say instead that a library or home from an earlier build isn't opened.)
- **FR-021**: fond's required checks MUST pass, including the Apple job's SQLCipher build and the app's tests on macOS and
  the iOS Simulator (kafkade-core FR-019).

### Key Entities

- **Migration set**: `fond-cli` (the CLI developer tool's database, 10 steps) or `fond-vault` (the app's vault, 3
  steps). Each is a name and its ordered steps.
- **Progress**: the set a database belongs to and the last step it reached, kept in the database by the runner.
- **Old history**: `refinery_schema_history` (CLI) or `vault_schema_history` (vault), as earlier builds recorded it.
  Read once by the carry-over, then removed. (Since 2026-12-26, FR-014: a file with one is refused.)
- **File mark**: today, fond's own value in the database header that says whether a file is a vault or a CLI home. The
  runner's set mark uses the same field (D5).
- **Licence allow-list**: the licences fond's dependencies may use, and any exception for one dependency.
- **Fingerprint list**: one committed fingerprint per released step, for each set.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: All 11 packages report AGPL-3.0-only, and a search of current documents finds no statement that fond is
  MIT outside the history FR-009 keeps.
- **SC-002**: The licence check passes on the shipped dependencies, with 0 licences allowed beyond what D1 records.
- **SC-003**: Every bundled item that came from elsewhere appears in the third-party list with its terms, and 0 sample
  recipes follow a published source's wording unless D4 allows it.
- **SC-004**: All 8 acceptance scenarios of User Story 2 pass, on encrypted and plain databases.
- **SC-005**: `refinery` appears 0 times in fond's dependency tree, and the SQLite library appears at one version, 0.44.
- **SC-006**: kafkade-core's version check reads fond on `v0.1.0` and reports nothing unknown about it
  (kafkade-core SC-005).

## Assumptions

- The maintainer holds the copyright to all of fond's code. Git history shows only the maintainer (99 commits) and
  dependabot's version bumps (24), including commits made with Copilot, so no one else's consent is needed.
- The repository is public, so the source the AGPL asks for is already offered to anyone who gets a build.
- People other than the owner may hold CLI homes: the CLI was released on GitHub up to v1.0.0 and on crates.io. So the
  carry-over protects real CLI data, not only test files. App vaults exist only on the owner's development and
  TestFlight devices.
- kafkade-core v0.1.0 doesn't exist yet (its tags are v0.0.1 and v0.0.2), and toku's adoption hasn't merged. User Story
  2 can't start until both have; User Story 1 doesn't wait.
- The links to kafkade-core spec 003 resolve once that spec merges on kafkade-core's `main`; it is written but not yet
  committed there.
- The licence check covers the graph the app ships (`fond-ffi` with SQLCipher, Apple targets, no dev-only
  dependencies), as toku's does, unless D2 says otherwise.
- The app has no Swift packages from outside the repository, so the Rust dependencies are all the app ships from
  elsewhere.
- fond stays paused on everything except security fixes and this work, as kafkade-core spec 003 says, until its SC-006
  holds for fond.

## Traceability *(mandatory)*

- **Release requirements**: None of R-01 to R-18 or N-01 to N-13 change. The work keeps N-07 (CI, with the shipped
  SQLCipher linkage) and N-02 (no plaintext at rest: the runner never sees a key) passing, and serves kafkade-core
  FR-015 to FR-019, FR-022 and FR-023.
- **Issue**: None yet.
- **Related ADRs**: [ADR-001](../../docs/adr/001-core-language-rust.md) and the roadmap (D4) chose `refinery`, matching toku;
  the roadmap's Section 11 chose MIT. Both stay as history. No new ADR: the licence and the runner are decided in kafkade-core.

## Current behavior and evidence *(mandatory)*

Checked on 2026-12-26 against fond's `main`.

| Surface | Current behavior | Source |
| --- | --- | --- |
| Licence | MIT, in the licence file and the workspace `license`, which all 11 packages inherit. Four crates are on crates.io under MIT: `fond` 0.3.0, `fond-core`, `fond-domain` and `fond-store` 1.0.0. GitHub releases v0.2.0 to v1.0.0 | `LICENSE`, `Cargo.toml:35`, `crates/*/Cargo.toml:7`, crates.io API, `gh release list` |
| Licence statements | MIT in the README (twice), `CONTRIBUTING.md`, `AGENTS.md` (License line), three crate READMEs, `THIRD_PARTY.md` (twice), the substitution dataset's note, and the roadmap's licence decision. The brand guidelines say the code licence grants no trademark rights | `README.md:88,150`, `CONTRIBUTING.md:80`, `AGENTS.md:72`, `crates/fond-{core,domain,store}/README.md`, `THIRD_PARTY.md:4,29`, `docs/due-diligence/substitution-dataset.md:41`, `ROADMAP.md:74,92,713`, `brand/brand-guidelines.md:138` |
| Names policy | None | no `TRADEMARKS.md` |
| Licence check | None. There is no `deny.toml`, and CI runs no `cargo deny` or `cargo audit` | `.github/workflows/validate.yml` |
| Shipped dependencies | With a trial allow-list (AGPL-3.0-only, MPL-2.0 and 15 permissive licences; the final list is in the plan's licence-check contract), the check refuses only `sqlcipher-src` 420.0.0, a build-time dependency of `libsqlite3-sys` 0.40.0 (`blessing`, `WTFPL`). MPL-2.0 is used by 11 packages, `uniffi` and its parts among them; none has an "incompatible with secondary licenses" notice | `cargo deny check licenses` on `crates/fond-ffi/Cargo.toml`, SQLCipher, Apple targets, temporary config, 2026-12-26 |
| Whole workspace | The same refusal, plus `sqlite-wasm-rs` 0.6.3 (same terms), a WebAssembly build dependency of `libsqlite3-sys` | same, `--workspace --all-features` |
| Dependency sources | All 514 outside packages come from crates.io; none from GitHub | `cargo metadata --locked` |
| From elsewhere | USDA nutrition data (public domain); IBM Plex and Space Grotesk fonts (SIL OFL 1.1, licence files alongside); the substitution dataset (fond's own work, citing sources for ratios); five sample recipes bundled in the app, four naming a source: "Traditional Filipino Recipe", Bravetart (Stella Parks), Tartine Bakery, and Pailin Chongchitnant (Hot Thai Kitchen). Test vectors are generated by fond's own scripts. Planning confirms each | `THIRD_PARTY.md`, `brand/fonts/`, `data/`, `apple/SampleData/recipes/`, `test-vectors/*/generate.py` |
| Migrations | `refinery` 0.10 runs 10 CLI steps and 3 vault steps, with SQLite library 0.43. The vault's history table is `vault_schema_history`; the CLI's is `refinery_schema_history` | `Cargo.toml:51,61`, `crates/fond-store/src/db.rs:7,73`, `crates/fond-store/src/vault/mod.rs:84,88,418` |
| File mark | Before migrating, fond claims an empty file by writing its own `application_id` ("fond" or "fcli") under a write lock, so a vault opener and a CLI opener can't both migrate it. A file counts as a vault if it has that mark, `vault_schema_history` or `vault_meta`. CLI homes made before the mark was added have none | `crates/fond-store/src/vault/mod.rs:269-405`, `docs/vault-format-v1.md:17-21` |
| The runner's mark | The runner keeps a set's mark in the same `application_id`, refuses a file marked for another set, and carries over only files with no mark | kafkade-core [data model](https://github.com/kafkade/kafkade-core/blob/main/specs/003-store-migration-runner/data-model.md), [runner contract](https://github.com/kafkade/kafkade-core/blob/main/specs/003-store-migration-runner/contracts/runner.md) |
| Older builds | Step 1 of both sets creates tables without "if not exists", so an older build can't run it over a carried-over file | `crates/fond-store/migrations/V001__initial_schema.sql`, `crates/fond-store/vault-migrations/V001__vault_format_v1.sql` |
| Tests that name `refinery` | One vault test builds a `refinery_schema_history` table to check that a CLI database is refused as a vault | `crates/fond-store/src/vault/tests.rs:1915` |
| Docs that name `refinery` | `AGENTS.md` (architecture, conventions, persisted formats), the `fond-store` README, the docs book's data model, the roadmap, and a released changelog entry | `AGENTS.md:28,77,108`, `crates/fond-store/README.md:16`, `docs/book/src/data-model.md:76`, `ROADMAP.md:563,736,764,875,1101`, `CHANGELOG.md:202` |
| Snapshot and export formats | Say nothing about migrations or history tables | `docs/snapshot-format-v1.md`, `docs/export-format-v1.md` |

## Data, security, and recovery *(mandatory)*

- **Persisted data and migrations**: Changed by User Story 2 only. Vaults and CLI databases stop keeping the old history
  tables and record progress in the database header instead, and the file mark changes as D5 decides. Tables, steps,
  `format_version`, the snapshot and export formats and the sync protocol don't change. Databases made by earlier builds
  are carried over once (FR-014); older builds can't open them afterwards (FR-020). User Story 1 changes no data.
- **Encryption, keys, and secrets**: Unchanged. The app unlocks the vault, and the CLI its home, before the runner sees
  it. The SQLCipher build keeps CommonCrypto (FR-012).
- **Interruption and recovery**: Each step, and the carry-over, is all or nothing, or safely repeated. After a stop, the
  next open finds the database as it was before the unfinished change and continues.
- **Privacy**: Failures name a set and a step, never contents. The licence change has no privacy effect.

## Out of scope

- The runner itself, and anything else in `kafkade-store`.
- Changing any table, migration step, or the vault, snapshot or export format version.
- toku's licence and adoption, and the other apps.
- Publishing fond's crates again, and re-licensing the versions already released.
- Removing the carry-over code; it goes once no database from before the change can exist.
- An advisory (security) check of dependencies. fond has none; a `deny.toml` from D2 would make it a small later change.
- kafkade-core's Swift package, which fond doesn't use yet.
- Any other fond work, while fond is paused.

## Decisions

### D1: How the SQLite build's extra licence terms are allowed

`sqlcipher-src`, which `libsqlite3-sys` uses to build SQLCipher into the app, declares `MIT AND BSD-3-Clause AND blessing AND
WTFPL`. `blessing` is SQLite's public-domain dedication, and `WTFPL` is a permissive licence the FSF lists as
GPL-compatible, so both allow the AGPL. The licence check still refuses them until they're allowed. toku has the same
finding for its SQLCipher crate.

- **Options**:
  - **A: an exception for `sqlcipher-src` only.** Any other dependency using either term is refused until someone looks
    at it.
  - **B: allow both terms everywhere.** Simpler, but a new dependency could bring them in unnoticed.
- **Recommendation**: **A**, as toku recommends. It keeps the allow-list to licences fond has reviewed. Planning confirms
  the version that comes with SQLite library 0.44 declares the same terms, so the exception carries over to User Story 2.
- **Status**: Decided by the maintainer on 2026-12-26: **A. An exception for `sqlcipher-src` only** (the crate was misnamed `libsqlite3-sys` when decided; corrected in planning, see the plan's Revisions)

### D2: How fond checks dependency licences

fond has no `deny.toml` and runs no dependency check in CI. `Changing an app` asks for `AGPL-3.0-only` in the app's
allowed licences, so the allow-list needs a home.

- **Options**:
  - **A: add a `deny.toml` with a licence allow-list, checked in CI on the graph the app ships** (`fond-ffi` with
    SQLCipher, Apple targets, no dev-only dependencies), as a step in the existing Linux Rust job. That job already runs
    whenever a Cargo file changes. No job is added or renamed, so the required `CI` check and branch protection in
    `kafkade/github-infra` don't change.
  - **B: A, and also check the whole workspace,** including the CLI and dormant crates. It needs more licences allowed
    (WTFPL for `terminfo`, CDLA-Permissive-2.0 for `webpki-root-certs`, and planning may find others).
  - **C: by hand,** when dependencies change, with the result recorded in the pull request.
- **Recommendation**: **A**. It protects what fond ships, matches toku, and fails a required check on a bad licence
  instead of relying on memory. The CLI isn't released and the dormant crates aren't built for the app; their licences
  were checked here and are checked again if they're revived.
- **Status**: Decided by the maintainer on 2026-12-26: **A. A `deny.toml` licence allow-list, checked in CI on the shipped graph**

### D3: How fond allows only kafkade-core as a GitHub source

kafkade-core FR-023 says fond may take packages from GitHub only from kafkade-core. Today fond takes none from GitHub.

- **Options**:
  - **A: a sources section in the same `deny.toml`,** refusing any GitHub source except `kafkade/kafkade-core` and any
    registry except crates.io, checked by the same CI step as D2.
  - **B: a short script in CI** that reads `Cargo.lock` and fails on any other GitHub source. No new tool, but one more
    thing to maintain, and it doesn't share D2's config.
  - **C: by review only.**
- **Recommendation**: **A**, added with User Story 2, when the first GitHub source arrives. It needs D2's `deny.toml`
  (option A or B); if D2 is C, choose B here.
- **Status**: Decided by the maintainer on 2026-12-26: **A. A sources section in the same `deny.toml`, added with User Story 2**

### D4: The sample recipes that name a published source

The app bundles five sample recipes for first use, design captures and tests. Three name a published author or book.
Ingredients and amounts are facts, but a method written in the author's words belongs to the author, whatever fond's
licence.

- **Options**:
  - **A: keep them as they are** and list them in `THIRD_PARTY.md` as adaptations, if planning finds every method is
    already in fond's own words.
  - **B: rewrite the method of each of the three in fond's own words,** keeping each title, slug, ingredient list, step
    count and timer, so tests and design captures don't change, and credit the source as an inspiration.
  - **C: replace them with new recipes written for fond.** Removes every question, but changes the tests and captures
    that use them.
- **Recommendation**: **B** for Chocolate Chip Cookies, Sourdough Bread and Thai Green Curry, and **A** for Classic
  Chicken Adobo ("Traditional Filipino Recipe") and Simple Eggs. Rewriting three short methods costs less than proving
  they differ from three books, and it keeps everything that depends on them.
- **Status**: Decided by the maintainer on 2026-12-26: **B for Chocolate Chip Cookies, Sourdough Bread and Thai Green Curry; A for Classic Chicken Adobo and Simple Eggs**

### D5 (User Story 2): fond's file mark and the runner's set mark

Both live in the database header's `application_id`. fond writes "fond" or "fcli" before migrating, and every existing
vault, and every CLI home made since the mark was added, has one. The runner refuses a file marked for anything but its own set, and
its carry-over accepts only unmarked files. So the carry-over can't work unless one of them changes.

- **Options**:
  - **A: the runner's set mark replaces fond's.** `fond-vault` and `fond-cli` become how fond tells a vault from a CLI
    home. The runner marks a new file under its own write lock, which keeps the race in scenario 6 safe, and refuses the
    other set's file, which fond reports as "not a vault". The carry-over clears fond's old mark and then hands the file
    to the runner, safely repeated if it stops between the two. `docs/vault-format-v1.md` records the new mark. No
    change to kafkade-core.
  - **B: kafkade-core's carry-over accepts a known older mark,** which the app names. One step, but it changes the
    shared runner's contract before v0.1.0, for a case only fond has.
  - **C: kafkade-core lets each set choose its own mark,** so fond keeps "fond" and "fcli". kafkade-core's plan already
    weighed this (its P1, option B) and chose a mark derived from the set's name.
- **Recommendation**: **A**. It keeps the runner as kafkade-core decided and the change inside fond. B or C would have
  to reach kafkade-core before v0.1.0 is released, and would hold up toku as well.
- **Status**: Decided by the maintainer on 2026-12-26: **A. The runner's set mark replaces fond's**. Amended on
  2026-12-26: the carry-over, and clearing fond's old mark with it, were removed (FR-014); the runner's set mark still
  replaces fond's, and a file with fond's old mark is refused.

## Approval

| Date | Gate | Decision |
| --- | --- | --- |
| 2026-12-26 | Spec | Accepted by the maintainer ("accept spec with your recommendations"), with D1: A, D2: A, D3: A, D4: B for the three named sources and A for the other two, D5: A. Planning and implementation aren't authorized by this |
