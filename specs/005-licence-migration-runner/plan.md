# Implementation Plan: The common licence, then kafkade-core's migration runner

**Branch**: to be created by the maintainer (spec directory `specs/005-licence-migration-runner`) | **Date**: 2026-12-26 |
**Spec**: [spec.md](spec.md)

**Input**: Feature specification from `specs/005-licence-migration-runner/spec.md` (Accepted 2026-12-26; D1–D5 as
recommended)

**Status**: Accepted for User Story 1 (implemented, #271). User Story 2 planned and accepted 2026-12-26

**Scope of this plan**: User Story 1, the licence, below; implemented in #271. User Story 2, the runner, is planned in
[its own section](#user-story-2-the-runner) after kafkade-core v0.1.0 was released and toku's adoption merged
(toku#351), with the spec's provisional part re-read against both. The other sections cover User Story 1 unless they
say otherwise.

## Summary

Move fond from MIT to AGPL-3.0-only with a names policy, as kafkade-core's
[Changing an app](https://github.com/kafkade/kafkade-core/blob/main/docs/licensing.md#changing-an-app) asks, in one pull
request that changes no code behaviour or stored data. It replaces the licence file and the workspace `license`, adds
`TRADEMARKS.md`, updates every current licence statement, and lists or rewrites what came from elsewhere. That includes
rewriting the methods of three sample recipes in fond's own words, four test fixtures and one inline test recipe (P1). A `deny.toml`
licence allow-list, checked by `cargo deny` in the existing Rust CI job, keeps future dependencies compatible.

## Technical Context

**Language/Version**: Rust 2024 edition (stable); Swift/SwiftUI with Xcode 26 (unchanged; only bundled sample text
changes)

**Primary Dependencies**: none added to any crate. CI adds the `cargo-deny` 0.22.2 tool, installed as a prebuilt binary
with `taiki-e/install-action@v2`, as toku does

**Storage**: unchanged; no stored data, format or migration changes in this story

**Testing**: `cargo test` (fond-domain fixture tests must pass unchanged), `cargo deny check licenses`, Markdown lint, the
`Fond` scheme tests on macOS and the iOS Simulator (the bundled samples change)

**Target Platform**: the repository and CI; the app's bundled samples on iOS 26 and macOS 26

**Project Type**: mobile and desktop app over a Rust core (Cargo workspace + XcodeGen project)

**Performance Goals**: N/A

**Constraints**: no code behaviour change (FR-010); no new job or renamed check in CI; the required `CI` context and
`kafkade/github-infra` stay as they are; records of the past stay as written (FR-009)

**Scale/Scope**: 1 licence file, 1 `Cargo.toml` line, 1 new `TRADEMARKS.md`, 1 new `deny.toml`, 1 CI step, about 12
documents, 3 sample recipes in 2 copies each, 4 test fixtures and 1 inline test recipe in 2 tests (P1), and a
`plan-ci.sh` line with its doc

Research R1 to R10 answer each technical question. The maintainer decided P1 to P4.

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

| Gate (constitution / `AGENTS.md`) | Pre-design | Post-design | How the plan meets it |
| --- | --- | --- | --- |
| I. `AGENTS.md` governs | Pass | Pass | No conflict with the Spec Kit templates. `AGENTS.md`'s License line is itself one of the changes |
| II. Product truth and scope | Pass | Pass | No R-xx or N-xx changes; serves kafkade-core FR-022. fond is paused on everything else |
| III. Approval gates | Pass | Pass | Spec accepted 2026-12-26. This plan, P1 to P3, tasks and implementation each need the maintainer |
| IV. Evidence over claims | Pass | Pass | Every FR and SC of User Story 1 has a command below; the trial licence check already ran |
| V. Git and tracker boundaries | Pass | Pass | No commits, branches, PRs or issues by agents. P3's issue is opened only if the maintainer asks |
| VI. Specs are not releases | Pass | Pass | A changelog entry under `Unreleased`; no version bump |
| Local-first, no telemetry | Pass | Pass | Nothing runs in the app; the check runs only in CI |
| Security and privacy by default | Pass | Pass | No keys, data or logs touched |
| Cooklang-native, lossless | Pass | Pass | Rewritten samples are valid Cooklang; the lossless tests run over them |
| CI required context `CI` unchanged | Pass | Pass | A step in the existing `rust` job ([contract](contracts/licence-check.md#ci)); flagged for review as a workflow change |

No violations.

## Project Structure

### Documentation (this feature)

```text
specs/005-licence-migration-runner/
├── spec.md
├── plan.md               # this file
├── research.md
├── data-model.md         # the licence's surfaces and the material from elsewhere
├── quickstart.md
├── contracts/
│   ├── licence-check.md  # deny.toml and the CI step
│   └── names-policy.md   # what TRADEMARKS.md says
├── checklists/requirements.md
└── tasks.md              # /speckit-tasks, after this plan is accepted
```

### Source Code (repository root)

```text
LICENSE                                   # AGPL-3.0 text, from kafkade-core
TRADEMARKS.md                             # NEW: names policy
deny.toml                                 # NEW: licence allow-list
Cargo.toml                                # [workspace.package] license
.github/workflows/validate.yml            # one step in the rust job
README.md, CONTRIBUTING.md, AGENTS.md, THIRD_PARTY.md, ROADMAP.md, CHANGELOG.md
crates/fond-core/README.md, crates/fond-domain/README.md, crates/fond-store/README.md
brand/brand-guidelines.md
docs/due-diligence/substitution-dataset.md
apple/SampleData/recipes/{chocolate-chip-cookies,sourdough-bread,thai-green-curry}.cook
crates/fond-domain/tests/fixtures/{chocolate-chip-cookies,sourdough-bread,thai-green-curry}.cook
crates/fond-domain/tests/fixtures/{cilbir,pasta-alla-norma,mapo-tofu,birria-tacos}.cook
crates/fond-store/tests/{store_test,sqlite_fts5_spike}.rs            # inline Mapo Tofu and the source it asserts
apple/build-xcframework.sh                # a comment pointing to deny.toml
.github/scripts/plan-ci.sh, docs/ci-jobs.md   # framework build changes also run the Rust job
```

**Structure Decision**: the existing layout. No crate source, module or Swift file changes; two Rust test files change
only test data.

**Delivery**: User Story 1 is one pull request, merged before any of User Story 2 (FR-010). User Story 2 is a later pull
request, planned in a revision.

## Planning decisions

Details and trade-offs are in [research.md](research.md#planning-decisions). Decided by the maintainer on 2026-12-26: P1 A, P2 A, P3 A with issue #270, P4 A.

| | Question | Decision |
| --- | --- | --- |
| P1 | Four test fixtures name a published source (Ottolenghi, Marcella Hazan, Serious Eats, NYT Cooking) | **A**: rewrite their prose as D4 does for the samples, keeping everything tests read |
| P2 | How a rewritten recipe credits its source | **A**: `source: Inspired by …` |
| P3 | AGPL's legal notices inside the app | **A**: not in this pull request; #270 adds an About section in Settings before fond is shared beyond the owner's devices, raised with kafkade-core for every app |
| P4 | Adding the samples again after the rewrite adds them beside the old ones | **A**: accept it, and say so in the changelog |

## User Story 2: the runner

Planned 2026-12-26 against kafkade-core `v0.1.0` (`0ae85185`), toku `151b664` (#351), and fond `main` at `fc55f17`.
Research [R11 to R18](research.md#user-story-2-the-runner-researched-2026-12-26); planning decisions P5 to P9, decided by the maintainer: A for each.

### Summary

Replace `refinery` with kafkade-core's runner for both of fond's databases, the CLI home (`fond-cli`, 10 steps) and the
app's vault (`fond-vault`, 3 steps), with the SQL files unchanged, and move to rusqlite 0.44. The runner's mark replaces
fond's own (spec D5). Files made by earlier builds are carried over once, in one transaction (removed on 2026-12-26, see
Revisions). Nothing is written before a
refusal. A trial build in a throwaway copy already passed every test except the one that checks fond's old mark
([R12](research.md#r12-a-trial-build-on-the-runner)).

### Technical Context

**Language/Version**: Rust 2024 edition (stable); kafkade-store needs Rust 1.91

**Primary Dependencies**: adds `kafkade-store` (git, tag `v0.1.0`, locked at `0ae85185`); `rusqlite` 0.43 to 0.44
(`libsqlite3-sys` 0.41, `sqlcipher-src` 421.0.0); removes `refinery` 0.10

**Storage**: the app's SQLCipher vault and the CLI home's SQLite file. Tables don't change; progress moves from the old
history tables to the file header

**Testing**: `cargo test` (plain, Linux and Mac), the SQLCipher tests in the Apple job, `cargo deny`, the `Fond` scheme

**Target Platform**: iOS 26 and macOS 26 for the vault; the CLI developer tool on macOS and Linux

**Project Type**: Cargo workspace with a SwiftUI app over UniFFI

**Performance Goals**: none new; opening a current file reads two header values instead of a table, and a carry-over
happens once per file

**Constraints**: fond is paused except for this and security fixes. No table, migration file, `FORMAT_VERSION`, snapshot,
export or sync change; FFI error kinds unchanged; CI job names unchanged; only kafkade-core from GitHub

**Scale/Scope**: 13 migration steps in 2 sets; about 20 files ([structure](#source-code-user-story-2))

No item needs clarification.

### Constitution Check

| Gate (constitution / `AGENTS.md`) | Pre-design | Post-design | How the plan meets it |
| --- | --- | --- | --- |
| I. `AGENTS.md` governs | Pass | Pass | Its migrations rule changes to name the runner (FR-019) |
| II. Product truth and scope | Pass | Pass | No R-xx or N-xx changes; keeps N-02 and N-07; serves kafkade-core FR-015 to FR-019, FR-023 |
| III. Approval gates | Pass | Pass | This section, P5 to P9, tasks and implementation each need the maintainer |
| IV. Evidence over claims | Pass | Pass | Every FR and SC has a check below; the trial build already ran |
| V. Git and tracker boundaries | Pass | Pass | Agents leave changes uncommitted |
| VI. Specs are not releases | Pass | Pass | A changelog entry under `Unreleased`; no version bump |
| Spec required for persisted data and vault migrations | Pass | Pass | This spec; `docs/vault-format-v1.md` updated (FR-019) |
| Security and privacy by default | Pass | Pass | The runner never sees a key; keyed files keep checkpoint-on-close off until accepted; errors carry no contents |
| Data ownership: never create, reset or replace | Pass | Pass | Refusals change nothing; the carry-over adds marks and drops only the old history |
| Persisted formats keep their versions | Pass | Pass | `FORMAT_VERSION` stays 1; release notes say older builds can't open a carried-over file (FR-020) |
| CI required context `CI` unchanged | Pass | Pass | Only the licence step's command and name in the `rust` job change |

No violations.

### Source Code (User Story 2)

```text
Cargo.toml                                    # kafkade-store from v0.1.0; rusqlite 0.44; refinery removed
Cargo.lock
deny.toml                                     # [sources]; header comment
.github/workflows/validate.yml                # rust job: check licenses sources
.gitignore                                    # exception for the legacy fixtures
.gitattributes                                # migration files LF; fixtures binary
crates/fond-store/Cargo.toml                  # refinery out, kafkade-store in
crates/fond-store/src/db.rs                   # CLI_MIGRATIONS; open order; carry-over for the CLI home
crates/fond-store/src/vault/mod.rs            # VAULT_MIGRATIONS; open order; carry-over for the vault; claim_format removed
crates/fond-store/src/legacy.rs               # NEW, temporary: the legacy-file predicate shared by both kinds
crates/fond-store/src/migration.rs            # NEW (implementation): the open order shared by both kinds
crates/fond-store/src/migration/tests.rs      # NEW (implementation): carry-over, refusals, races on plain files
crates/fond-store/src/error.rs                # mapping from kafkade_store::StoreError
crates/fond-store/src/lib.rs                  # export the sets
crates/fond-store/src/vault/tests.rs          # format-guard tests rewritten for the runner's marks
crates/fond-store/tests/migration_sets.rs     # NEW: fingerprints, carry-over and refusals, races, both kinds
crates/fond-store/tests/fixtures/legacy/      # NEW: refinery-made databases and their README
AGENTS.md, ROADMAP.md, CHANGELOG.md
docs/vault-format-v1.md                       # "Opening": marks, history, older builds
docs/book/src/data-model.md
crates/fond-store/README.md
```

No Swift, FFI interface or migration file changes. The CLI and `fond-web` need no change: they call `FondDb::open`.

### Order of work

1. Before removing `refinery`: write the legacy fixtures with a temporary, ignored generator (P8), commit them in the
   working tree with their README, and delete the generator.
2. Dependencies and sets: `kafkade-store`, rusqlite 0.44, `refinery` out; list both sets; the fingerprint test.
3. Open order, carry-over and error mapping, then the new tests, then the rewritten format-guard tests.
4. `deny.toml` `[sources]` and the CI step; documents; changelog.
5. Checks: quickstart §6, then the app on a vault made by the build before the change.

### Planning decisions

Details in [research.md](research.md#p5-user-story-2-how-strictly-a-legacy-file-is-recognised-r15). Decided by the maintainer
on 2026-12-26: A for each.

| | Question | Decision |
| --- | --- | --- |
| P5 | How strictly a legacy file is recognised | Decided **A**: toku's predicate: own table, not the other set's, a history of steps 1 to k with matching names |
| P6 | An old mark on an empty file | Decided **A**: clear it and migrate if it's this kind's; refuse the other kind's |
| P7 | A file from a newer build | Decided **A**: vault `UnsupportedVaultFormat` ("Update fond"), CLI a migration error; keep the `vault_meta` check |
| P8 | Which legacy fixtures | Decided **A**: CLI homes at steps 10 and 7, plain vaults at 3 and 1, a SQLCipher vault at 3, made by the current build |
| P9 | The empty history an older build leaves | Decided **A**: ignore it |

### Data, security, and recovery design (User Story 2)

- **Migrations and compatibility**: tables, steps and `FORMAT_VERSION` don't change. A new file is marked by the runner
  in its first step's transaction. A file from an earlier build is carried over once at the step its old history
  reached, in one transaction that also clears fond's old mark and drops the old history. A newer file, another set's
  file, or an unrecognised one is refused and left as it was. An older build opening a carried-over file fails at step 1
  and leaves only an empty history table, which the new build ignores ([R15](research.md#r15-telling-a-legacy-file-apart-kafkade-core-d3)).
  Snapshots and exports hold rows, not the file, so backups move between builds both ways.
- **Failure and interruption handling**: each runner step and its progress commit together; the carry-over and clearing
  an old empty mark are each one transaction, rolled back explicitly on any error. A crash leaves the file either as it
  was, carried over again on the next open, or fully carried over.
- **Security boundaries**: the vault is unlocked before the runner or the carry-over sees it; neither handles keys.
  Checkpoint-on-close stays off until a keyed file is accepted, so a refused file's WAL is never checkpointed into it.
  The SQLCipher build stays on CommonCrypto (the Apple job's linkage checks). `[sources]` keeps any other GitHub source
  out of the shipped graph. Errors carry names and numbers only.
- **Unchanged guarantees**: the vault and CLI separation, the race guarantee on a new file, opening a vault writes no
  ops, the FFI error kinds and the app's screens, snapshot and export bytes, the sync protocol, and the required `CI`
  check.

## Complexity Tracking

None.

## Architecture decisions

- None. The licence is decided in kafkade-core's licensing decision, and the roadmap's Section 11 is marked as replaced
  rather than superseded by a fond ADR.

## Data, security, and recovery design *(mandatory)*

- **Migrations and compatibility**: Unchanged; User Story 1 touches no stored data or format. Rewritten sample recipes
  change only what is imported from the samples: opening an existing library changes nothing, a fresh library gets
  the new text, and choosing Add Sample Recipes again in a library with the old samples adds three new recipes beside
  them (the import key is the file's bytes), as P4 decides.
- **Failure and interruption handling**: Unchanged. A refused licence fails one CI step and blocks the merge; nothing
  runs on devices.
- **Security boundaries**: Unchanged. The check reads `Cargo.lock` metadata only. `cargo-deny` is a prebuilt binary,
  pinned to 0.22.2, as in toku.
- **Unchanged guarantees**: app and CLI behaviour, the vault, snapshot and export formats, the sync protocol, test
  counts, the required `CI` check, and every record of the past (FR-009). Earlier releases stay available under MIT.

## Verification *(mandatory)*

| Criterion | Command or procedure | Result | Evidence |
| --- | --- | --- | --- |
| FR-001 | `cargo metadata --no-deps` shows 11 × `AGPL-3.0-only`; `cmp LICENSE ../kafkade-core/LICENSE` | Pass | `cargo metadata --no-deps`: 11 × `AGPL-3.0-only`; `cmp LICENSE ../kafkade-core/LICENSE` equal (T003, T021) |
| FR-002 | Review `TRADEMARKS.md` against [contracts/names-policy.md](contracts/names-policy.md); the brand guidelines link it | Pass | `TRADEMARKS.md` follows the contract; brand guidelines link it (T004, T013) |
| FR-003 | Review `THIRD_PARTY.md` against [data-model.md](data-model.md#material-from-elsewhere); quickstart §4 | Pass | `THIRD_PARTY.md` lists every row of the data model; agentkit has no licence file to reproduce (Revisions); quickstart §4 (T019, T021) |
| FR-004 | `cargo deny --manifest-path crates/fond-ffi/Cargo.toml --locked check licenses` passes with no warnings; the MPL-2.0 scan in quickstart §2 prints `MPL-2.0 crates checked: 11` and exits 0 | Pass | `licenses ok`, no warnings; MPL-2.0 scan 11 crates, exit 0 (T005, T022) |
| FR-005 | `EVENT=pull_request .github/scripts/plan-ci.sh <<<"$p"` for `p` = `apple/build-xcframework.sh` and `apple/scripts/sqlcipher-env.sh` prints `rust=true`, `devtool=false`, `apple=true`, `apple-rust=true` (today `rust=false`); the pull request description confirms `[graph]` matches the build script; the `rust` job runs the check on the pull request; removing the `sqlcipher-src` exception locally makes it fail naming the crate, then restore (quickstart §2) | Pass | plan-ci probes print `rust=true devtool=false apple=true apple-rust=true` for both paths; step in the `rust` job, `actionlint` clean; negative test fails naming `sqlcipher-src` (T006, T007, T022). On the pull request: pending |
| FR-006 | Quickstart §3 search; review each row of [data-model.md](data-model.md#licence-statements) | Pass | quickstart §3 finds only the expected matches; each data-model row edited (T009–T015, T021) |
| FR-007 | Review `README.md` and `CONTRIBUTING.md` | Pass | README and CONTRIBUTING say outside code isn't accepted for now (T009, T010) |
| FR-008 | Review `CHANGELOG.md` `Unreleased`: the entry is dated with the merge date and says earlier releases stay MIT | Pass | **Changed** entry dated 2026-12-26 (the maintainer updates it if the merge falls later); earlier releases stay MIT (T020) |
| FR-009 | `git diff --stat main` lists no ADR, spike, review, earlier spec or released changelog entry | Pass | no ADR, spike, review, earlier spec or released changelog entry changed (`git diff --stat`) |
| FR-010 | `cargo test` and the `Fond` scheme tests pass with the same counts as `main`; no file under `crates/*/src` or `apple/FondApp/Sources` changes | Pass | `cargo test` 983 and `Fond` 148/148 (1 skipped each) = baseline; no `crates/*/src` or `apple/FondApp/Sources` change; nine rewritten recipes build identical timelines (T001, T024) |
| FR-010 (P4) | An existing library is unchanged on opening, and Add Sample Recipes again adds three recipes, checked once on the macOS app with a library made by `main`; the changelog says so | Pass | 5 → 5 on reopen → 8 after Add Sample Recipes (T023) |
| FR-011 | `grep -n kafkade-store Cargo.toml` shows the `v0.1.0` tag; `Cargo.lock` locks `0ae85185`; `cargo deny --manifest-path crates/fond-ffi/Cargo.toml --locked check licenses sources` passes | Pass | `kafkade-store` from `tag = "v0.1.0"`; `Cargo.lock` `?tag=v0.1.0#0ae851856b5d…`; cargo-deny 0.22.2 `check licenses sources`: `licenses ok, sources ok`, exit 0 (T031, T045). On the pull request: pending |
| FR-012 | `cargo tree --workspace --all-features -i refinery` finds nothing; `-i rusqlite` shows 0.44 only; the Apple job's linkage checks pass (CommonCrypto, no system `libsqlite3`); `AppStorageEngineTests` pass | Pass | `-i refinery`: no such package; `-i rusqlite`: v0.44.0 only; `AppStorageEngineTests` (CommonCrypto, engine version) pass on macOS and iOS Simulator (T048, T049). The Apple job's linkage checks: on the pull request |
| FR-013 | `git diff --stat main -- crates/fond-store/migrations crates/fond-store/vault-migrations` is empty; review both sets against the files; the fingerprint test passes | Pass | `git diff --stat main` of both folders empty; `CLI_STEPS` 1–10 and `VAULT_STEPS` 1–3 named as refinery named them; fingerprint test passes (T032–T034, T044) |
| FR-014 | `cargo test -p fond-store --test migration_sets`: each fixture carried over once with its rows and without its old history, at its own step; a CLI home with mark 0; a failed carry-over leaves the file as it was; a second open changes nothing | Pass | `src/migration/tests.rs` (plain files; a plain vault needs the private `vault::init`, Revisions) and `tests/migration_sets.rs` (keyed, also in WAL mode with a pending write): every fixture carried over once at its step with its rows, without its old history; mark 0 home; failure after the drop leaves identical bytes; second open unchanged; an older build's unfinished start is started again (P6 widened) (T041, T043) |
| FR-015 | Tests: each kind refuses the other's file, marked or legacy, unchanged; a vault opener and a CLI opener racing on one new file, one wins and the other gets `NotAVault` | Pass | refusals leave identical bytes and no `-wal`, `-shm` or `-journal`, keyed WAL refusal keeps main file and `-wal` bytes; vault and CLI openers racing on a new file, 20 rounds, one wins each time; a losing opener writes nothing (T040, T042, T043) |
| FR-016 | Tests for each row of the [errors table](contracts/open-and-migrate.md#errors); no message contains a row value; FFI kinds unchanged (`fond-ffi` tests) | Pass | `StoreError::from_runner` per the errors table: `NotAVault`, `UnsupportedVaultFormat { found: "step 4" }`, `Migration` for the CLI's newer file and failed steps; `StepFailed` uses the runner's message without its cause; FFI unchanged and `fond-ffi` tests pass (T036, T042, T043) |
| FR-017 | Same tests as FR-014 and FR-015, plain and with `--features fond-store/sqlcipher,fond-ffi/sqlcipher`; the rewritten format-guard tests in `vault/tests.rs` | Pass | plain `cargo test -p fond-store` lib 324 and `migration_sets` 2; SQLCipher `fond-store` + `fond-ffi` 555 passed; rewritten format-guard tests pass (T040–T043, T048) |
| FR-018 | The fingerprint test passes; a one-space edit to each set's V001 fails it naming the set and step; edits undone | Pass | one-space edits fail with "fond-cli step 1: its SQL changed…" and "fond-vault step 1: …"; undone, `git diff --stat` empty (T044) |
| FR-019 | Quickstart §6.6: `git grep` finds `refinery` only in history; `docs/vault-format-v1.md` "Opening" describes the runner's marks and older builds | Pass | `git grep -nIi refinery` over the listed documents finds only history; `docs/vault-format-v1.md` "Opening" describes the marks, `user_version`, carried-over vaults and older builds (T046, T048) |
| FR-020 | `FORMAT_VERSION` is 1; snapshot and export tests pass unchanged; `CHANGELOG.md` says older builds can't open a carried-over file | Pass | `FORMAT_VERSION` is 1; snapshot (`snapshot_v1_vectors`) and export tests pass unchanged; `CHANGELOG.md` **Changed** entry says earlier builds can't open a carried-over file (T047) |
| FR-021 | The pull request's `CI` check passes, including the Apple job's SQLCipher tests and app tests on macOS and the iOS Simulator | Pass | #272 at `6b5daf7`: `CI` passed, with Apple app (iOS + macOS, SQLCipher), Rust (ubuntu-latest), CLI and dormant crates, Classify changes and Validate passing; merged 2026-12-27 as `eaba8f6`. The first run failed on the WAL switch and was fixed (Revisions) |
| SC-001 | FR-001 and FR-006 checks | Pass | as FR-001 and FR-006 |
| SC-002 | FR-004 check: 0 exceptions beyond `sqlcipher-src` | Pass | only exception: `sqlcipher-src` |
| SC-003 | Quickstart §4; every `.cook` file naming a published source follows D4 and P1 | Pass | quickstart §4; every recipe naming a published source rewritten and credited "Inspired by …" |
| SC-004 | Quickstart §6.3: all 8 acceptance scenarios of User Story 2, plain and SQLCipher; §6.5 on a vault from the build before the change | Pass | plain and SQLCipher scenarios pass (FR-014, FR-015, FR-017); the app tests pass on macOS and the iOS Simulator, 148, 1 skipped; §6.5 waived by the maintainer on 2026-12-26 (no real-world data to migrate; Approval) (T049) |
| SC-005 | Same as FR-012 | Pass | as FR-012 |
| SC-006 | After merging: kafkade-core's version check reads fond on `v0.1.0` and reports nothing unknown (run in kafkade-core by the maintainer) | Pending | |

## Revisions

- 2026-12-26 (planning, correction of a fact in the accepted spec): the crate the licence check refuses is
  `sqlcipher-src` 420.0.0, a build dependency of `libsqlite3-sys` 0.40.0, not `libsqlite3-sys` itself. The spec's D1,
  edge case and evidence row now name it. The decision is unchanged: an exception for that one crate. Accepted with the plan.

- 2026-12-26 (comparison with toku's plan, [research R10](research.md#r10-lessons-from-tokus-plan-compared-on-2026-12-26);
  accepted 2026-12-26): the licence check was re-run with fond's crates set to `AGPL-3.0-only` (`licenses
  ok`, no warnings); the negative test removes the `sqlcipher-src` exception instead of adding a crate;
  `confidence-threshold` is written out; `.specify`'s preset keeps agentkit's MIT. Lessons for User Story 2 are recorded
  for when it is planned.

- 2026-12-26 (independent review by `gpt-6.2-sol`, round 1; accepted 2026-12-26). Each finding was checked
  against the code first:
  1. **Adding the samples again duplicates them** (was blocking): the vault keys a `.cook` import by its bytes, so after
     the rewrite, Add Sample Recipes in a library with the old samples adds three new recipes. New planning decision
     [P4](research.md#p4-adding-the-samples-again-after-the-rewrite-found-in-review).
  2. **The check could be skipped** (was blocking): a change only to `apple/build-xcframework.sh` or `apple/scripts/`
     ran only the Apple jobs, so it could change the shipped graph unchecked. Those paths also set `rust=true` in
     `.github/scripts/plan-ci.sh`, and `docs/ci-jobs.md` says so. The required `CI` check and `kafkade/github-infra` don't
     change. An automatic parity check between the script and `deny.toml` was not added: it would parse shell
     variables; comments in both files point to each other instead.
  3. **Intel slices**: the default framework build also makes `x86_64-apple-darwin` and `x86_64-apple-ios`; the graph now
     covers them. Re-checked with cargo-deny 0.22.2: `licenses ok`.
  4. **More material from elsewhere**: an inline Mapo Tofu credited to Serious Eats in two store tests (rewritten as P1,
     its asserted source updated); htmx loaded from a CDN by the dormant web UI (noted, not bundled); the FONDENC2
     vectors (fond's own review); the agentkit preset (its own MIT terms).
  5. **More statements**: roadmap D16 and risk F7, and the contribution guide's importer section, which invites code.
  6. **MPL-2.0 has a check**: a scripted search for the "Incompatible With Secondary Licenses" notice (quickstart §2),
     recorded with a new or upgraded MPL-2.0 crate; Swift or binary dependencies need a check by hand (`AGENTS.md`).
  7. **Quickstart scoped** to the files it means, the changelog checked by diff, and "up to four" fixtures made exact.

- 2026-12-26 (independent review by `gpt-6.2-sol`, round 2; accepted 2026-12-26):
  1. **P4 is a gate** (blocking until decided): the plan no longer says no unknowns remain, and the compatibility text
     says what Add Sample Recipes does over old samples.
  2. **The MPL-2.0 scan uses the shipped graph**: it reads the MPL-2.0 crates from `cargo deny list` with `deny.toml`
     (11 crates, all five targets), exits 0 when clean, 1 on a notice and 2 on a missing source. Run on 2026-12-26: 11
     checked, exit 0.
  3. **The CI routing check sets `EVENT`** and asserts all four outputs for both framework paths; graph parity is a line
     in the pull request description.
  4. **Spec Kit's own files** (github/spec-kit, MIT) are listed, with its notice reproduced in `THIRD_PARTY.md`.
  5. **Principle 6 gets the dated note** FR-006 asks for, and the quickstart lists every expected remaining `MIT`.

- 2026-12-26 (independent review by `gpt-6.2-sol`, round 3; accepted 2026-12-26):
  1. **The MPL-2.0 scan can't pass falsely** (was blocking): it now skips only a file that is the MPL-2.0 text (it
     contains Exhibit A), so a standalone notice file is caught; a read error or missing source exits 2. Tested with
     made-up crates for all four cases, and on the shipped graph: 11 checked, exit 0.
  2. **Wording aligned**: the plan no longer says no unknowns remain; research R7 keeps principle 6 with a dated note,
     as the data model and FR-006 say; the agentkit preset is listed in `THIRD_PARTY.md` and expected in the search.

- 2026-12-26 (independent review by `gpt-6.2-sol`, round 4; accepted 2026-12-26):
  1. **A licence file with a notice appended is caught** (was blocking): the scan skips a file only if it is the MPL-2.0
     text and names the notice on no more than the stock text's 4 lines. Re-tested: stock 0, standalone notice 1,
     appended notice 1, missing source 2, unreadable file 2; shipped graph 11 checked, exit 0.
  2. **agentkit's notice is kept**: `THIRD_PARTY.md` reproduces its MIT copyright and permission notice, as for Spec Kit.

- 2026-12-26 (independent review by `gpt-6.2-sol`, round 5; accepted 2026-12-26): **rewrapping can't hide an
  appended notice** (was blocking). The scan collapses whitespace before counting, and skips a licence file only if it
  names the notice no more than the stock MPL-2.0 text's 6 times. Tested with made-up crates: stock 0, stock rewrapped 0,
  standalone notice 1, appended 1, rewrapped and appended 1, missing source 2, unreadable 2; shipped graph 11 checked,
  exit 0. Not sent for a sixth round: these reviews stop after about five rounds; the fix is covered by the tests above.

- 2026-12-26 (implementation, T019): kafkade/agentkit has no licence file, so there is no copyright and permission notice
  to reproduce. `THIRD_PARTY.md` states the MIT licence its preset declares and its author. Adding a `LICENSE` to agentkit
  belongs to that repository.

- 2026-12-26 (implementation, independent review by `gpt-6.2-sol`, five rounds; for the maintainer's review):
  1. **Rewording changed cook mode's timeline** (was blocking): the timeline classifies a step by keywords in its text
     (`crates/fond-timeline/src/classify.rs`, `infer.rs`). Six of the nine rewritten recipes changed a step's type,
     resource or hands-on flag, for example the cookies' last five minutes from rest to hands-on. The keywords were put back
     in fond's own phrasing ("cool", "set aside", "simmer", "poached", "browned", "griddle", "wok"), and a temporary test
     confirmed all nine build the same timeline as before, every node except its label. Research R5's rule is extended:
     keep the words the timeline reads.
  2. **The MPL-2.0 scan** (quickstart §2) became a short Python check after four rounds of gaps: each text file is read as
     words only, one copy of the official MPL-2.0 text is removed, and any remaining notice fails; missing or unreadable
     sources fail too. 13 made-up cases and the real graph (11 crates, exit 0) pass.
  3. **Nits**: the brand guide names the licence; the substitution note, `AGENTS.md` and `THIRD_PARTY.md` link the
     names policy; htmx's 0BSD terms are noted. The final round reported no blocking issues.

- 2026-12-26 (User Story 2 planned; accepted with the plan). Where the plan departs from, or narrows, the
  accepted spec:
  1. **The carry-over is one transaction**: clearing fond's old mark, `adopt` and dropping the old history commit
     together, because the released runner's `adopt` works inside the caller's transaction
     ([R11](research.md#r11-what-the-released-runner-does)). The spec's D5 described two steps, "safely repeated if it
     stops between the two"; kafkade-core's adoption contract (section 4, "fond's own mark") says the same. The outcome
     D5 decided is unchanged; this is safer.
  2. **An old mark on an empty file** (claimed, never migrated) is cleared and migrated if it is this kind's (P6). The
     spec's FR-014 didn't cover it.
  3. **Recognising a legacy file** follows toku's predicate (P5), narrowing FR-014's "anything else is refused".
  4. **One shared module** (`crates/fond-store/src/legacy.rs`) holds the legacy predicate for both kinds;
     kafkade-core's T038 and T039 name only `db.rs` and `vault/mod.rs`.
- 2026-12-26 (User Story 2 implemented; accepted by the maintainer, see Approval):
  1. **P6 widened** after the code review: a file an older build left before its first step committed (this kind's
     old mark or none, and only this kind's old history table, empty) is started again instead of refused
     ([research P6](research.md#p6-user-story-2-an-old-mark-on-an-empty-file-r14)). Without it, such a file would be
     refused as "not a fond library" for good.
  2. **The shared open order** lives in a second new module, `crates/fond-store/src/migration.rs`, used by `db.rs` and
     `vault/mod.rs`; `legacy.rs` keeps only what is removed later.
  3. **The plain-file tests** (T041 to T043) are in `crates/fond-store/src/migration/tests.rs`, because opening a plain
     vault needs the crate-private `vault::init`; `tests/migration_sets.rs` keeps the fingerprints and the keyed vault,
     including a WAL-mode copy with a pending write.
  4. **The switch to WAL waits for another opener's write lock** (found by the pull request's CI): SQLite fails
     `PRAGMA journal_mode = WAL` at once, busy timeout or not, while another connection holds the write lock, because
     the switch upgrades a read lock. `migration::set_wal` retries it for the connection's lock wait; a regression test
     holds the lock for 200 ms.
- 2026-12-26 (carry-over removed, ordered by the maintainer: "remove the refinery carry-over in fond and toku"): no
  kafkade app has real-world data, so no file from a build that migrated with `refinery` needs carrying over. This
  reverses, for fond, kafkade-core spec 003's D3 and the carry-over part of this spec's FR-014, FR-017 and D5, and
  planning decisions P5, P6 (with its widening) and P8; P9 no longer arises:
  1. **Removed**: `crates/fond-store/src/legacy.rs`, the carry-over and old-mark clearing in
     `crates/fond-store/src/migration.rs`, their tests, and the fixtures in `crates/fond-store/tests/fixtures/legacy/`
     (and their `.gitattributes` and `.gitignore` lines). `vault_schema_history` was only ever read by the carry-over.
  2. **Now**: such a file (refinery's history table, an old mark, or both) is refused by the runner's own checks as
     `NotAVault`, never written, reset or replaced. New tests show it for a plain vault and CLI home, with an old mark or
     none, for an older build's unfinished start, and for a keyed vault.
  3. **Kept**: both migration sets, the fingerprint test (D2), the shared open order, the WAL switch's wait, and the
     separation and race tests. The Verification rows above record what passed at #272.

## Approval

| Date | Gate | Decision |
| --- | --- | --- |
| 2026-12-26 | Plan | Accepted by the maintainer, for User Story 1, with P1: A ("as is"), P2: A ("as is"), P3: A with the issue opened (#270), and the `sqlcipher-src` correction in Revisions. User Story 2 is planned in a later revision. Tasks and implementation aren't authorized by this |
| 2026-12-26 | Revisions | Accepted by the maintainer ("accept the revisions with the recommendations"): the comparison with toku's plan and review rounds 1 to 5, with P4: A. Tasks and implementation aren't authorized by this |
| 2026-12-26 | Plan (User Story 2) | Accepted by the maintainer ("accept plan with the recommendations"), with P5 to P9: A, and the departures from the spec in Revisions. Tasks and implementation aren't authorized by this |
| 2026-12-26 | Revisions (User Story 2 implementation) | Accepted by the maintainer ("Accept the revision for P6"): P6 widened to an older build's unfinished start. The maintainer also waived quickstart §6.5, the app opening a library from the build before the change, because no real-world data needs migrating yet ("I don't mind any current migrations since there is no real world data to migrate, so we can skip that check") |
